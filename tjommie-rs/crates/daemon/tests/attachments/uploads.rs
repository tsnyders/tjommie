//! Uploads from a paired device or this PC (`attachments.upload*`): the order, size, name, disk and ownership checks,
//! revocation part-way through, the claim a message makes, and the sweep that leaves nothing behind.

use super::*;
use daemon::attachments::{UploadLimits, upload_name};
use protocol::attachments::{
    AttachmentUploadBegin, AttachmentUploadCancel, AttachmentUploadCommit, AttachmentUploadOpen,
    AttachmentUploadWrite, MAX_UPLOAD_FILES_PER_MESSAGE, UPLOAD_CHUNK_BYTES,
};

const UPLOAD_CHUNK: usize = UPLOAD_CHUNK_BYTES as usize;

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn no_limits() -> UploadLimits {
    UploadLimits {
        free_space_headroom: 0,
        ..UploadLimits::default()
    }
}

impl Fixture {
    fn uploads_dir(&self) -> PathBuf {
        self.root.join("shared-files").join("attachments")
    }

    /// The `.upload.part` files on disk.
    fn parts(&self) -> Vec<String> {
        fs::read_dir(self.uploads_dir())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".upload.part"))
            .collect()
    }

    fn records(&self) -> i64 {
        self.db
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM attachments", [], |row| row.get(0))
            .unwrap()
    }

    fn begin(
        &self,
        name: &str,
        size: u64,
        context: &RequestContext,
    ) -> Result<AttachmentUploadOpen, RpcError> {
        let input = AttachmentUploadBegin {
            name: name.into(),
            byte_length: size,
            sha256: None,
        };
        self.service.upload_begin(&input, Some(context))
    }

    fn write(
        &self,
        upload: &str,
        offset: u64,
        bytes: &[u8],
        context: &RequestContext,
    ) -> Result<u64, RpcError> {
        let input = AttachmentUploadWrite {
            upload_id: upload.into(),
            offset,
            bytes: STANDARD.encode(bytes),
        };
        self.service
            .upload_write(&input, Some(context))
            .map(|ack| ack.received_bytes)
    }

    fn commit(
        &self,
        upload: &str,
        sha256: &str,
        context: &RequestContext,
    ) -> Result<AttachmentInfo, RpcError> {
        let input = AttachmentUploadCommit {
            upload_id: upload.into(),
            sha256: sha256.into(),
        };
        self.service
            .upload_commit(&input, Some(context))
            .map(|committed| committed.attachment)
    }

    fn cancel(&self, upload: &str, context: &RequestContext) -> Result<(), RpcError> {
        let input = AttachmentUploadCancel {
            upload_id: upload.into(),
        };
        self.service.upload_cancel(&input, Some(context))
    }

    /// Begins, writes in chunks of the size the PC chose, and commits.
    fn upload(&self, name: &str, bytes: &[u8], context: &RequestContext) -> AttachmentInfo {
        let open = self.begin(name, bytes.len() as u64, context).unwrap();
        let mut at = 0;
        for chunk in bytes.chunks(open.chunk_bytes as usize) {
            let received = self.write(&open.upload_id, at, chunk, context).unwrap();
            at += chunk.len() as u64;
            assert_eq!(received, at);
        }
        self.commit(&open.upload_id, &sha(bytes), context).unwrap()
    }

    fn claim(&self, ids: &[String], context: &RequestContext) -> Result<(), RpcError> {
        let db = self.db.lock().unwrap();
        self.service
            .claim_uploads_in(&db, ids, Some(context))
            .map(drop)
    }

    /// Claims `ids` for a new message of the fixture's bot and links them, as `chat.send` does.
    fn send(&self, ids: &[String], context: &RequestContext) -> Result<String, RpcError> {
        let message = add_message(&self.db, &self.bot.id, "text", &json!({ "files": [] }));
        let db = self.db.lock().unwrap();
        let claim = self.service.claim_uploads_in(&db, ids, Some(context))?;
        for (index, file) in claim.files.iter().enumerate() {
            self.service
                .link_in(&db, &message, index as u64, &file.id)
                .unwrap();
        }
        claim.finish();
        Ok(message)
    }
}

fn reference(message: &str, index: u64) -> AttachmentRef {
    AttachmentRef {
        message_id: message.into(),
        attachment_index: index,
        attachment_id: None,
    }
}

fn paired(f: &Fixture, connection: &str) -> RequestContext {
    let phone = add_device(
        &f.db.lock().unwrap(),
        &URL_SAFE_NO_PAD.encode(daemon::ids::new_id().as_bytes().get(..32).unwrap()),
        "Synthetic device",
    )
    .unwrap();
    device(connection, &phone.id)
}

fn read_all(f: &Fixture, reference: &AttachmentRef, context: &RequestContext) -> Vec<u8> {
    let open = f.service.open(reference, Some(context)).unwrap();
    let mut bytes = Vec::new();
    loop {
        let chunk = f
            .read(&open.transfer_id, bytes.len() as u64, CHUNK as u32, context)
            .unwrap();
        bytes.extend(STANDARD.decode(&chunk.bytes).unwrap());
        if chunk.eof {
            return bytes;
        }
    }
}

#[test]
fn commits_an_in_order_upload_unlinked_and_serves_it_only_once_a_message_links_it() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    // A PNG by its bytes, whatever its name says, spread over three chunks.
    let mut bytes = vec![137, 80, 78, 71, 13, 10, 26, 10];
    bytes.resize(2 * UPLOAD_CHUNK + 10, 7);
    let open = f
        .begin("chart.txt", bytes.len() as u64, &f.context)
        .unwrap();
    assert_eq!(open.chunk_bytes, UPLOAD_CHUNK_BYTES);
    assert_eq!(open.max_bytes, bytes.len() as u64);
    assert_eq!(f.parts(), [format!("{}.upload.part", open.upload_id)]);
    let mut at = 0;
    for chunk in bytes.chunks(UPLOAD_CHUNK) {
        at = f.write(&open.upload_id, at, chunk, &f.context).unwrap();
    }
    let info = f.commit(&open.upload_id, &sha(&bytes), &f.context).unwrap();
    assert_eq!(
        (info.name.as_str(), info.size, info.content_type.as_str()),
        ("chart.txt", bytes.len() as u64, "image/png")
    );
    assert_eq!(info.sha256, sha(&bytes));
    assert!(f.parts().is_empty());
    assert_eq!(fs::read(f.stored(&info)).unwrap(), bytes);
    // Unlinked, it is no message's file, and a cleanup keeps it for the message still to come.
    let unlinked = AttachmentRef {
        message_id: "no-message".into(),
        attachment_index: 0,
        attachment_id: Some(info.id.clone()),
    };
    assert_eq!(
        code(f.service.metadata(&unlinked, Some(&f.context))),
        ErrorCode::Unavailable
    );
    f.service.cleanup().unwrap();
    assert!(f.stored(&info).exists());
    let message = f.send(std::slice::from_ref(&info.id), &f.context).unwrap();
    assert_eq!(read_all(&f, &reference(&message, 0), &f.context), bytes);
}

#[test]
fn refuses_gaps_overlaps_and_oversized_chunks_without_ending_the_upload() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    let open = f
        .begin("notes.md", UPLOAD_CHUNK as u64 + 2, &f.context)
        .unwrap();
    let id = open.upload_id.as_str();
    let oversized = vec![1; UPLOAD_CHUNK + 1];
    for (offset, bytes) in [
        (1, b"ab".as_slice()),
        (0, oversized.as_slice()),
        (0, b"".as_slice()),
    ] {
        assert_eq!(
            code(f.write(id, offset, bytes, &f.context)),
            ErrorCode::BadParams
        );
    }
    let not_base64 = AttachmentUploadWrite {
        upload_id: id.into(),
        offset: 0,
        bytes: "!!!!".into(),
    };
    assert_eq!(
        code(f.service.upload_write(&not_base64, Some(&f.context))),
        ErrorCode::BadParams
    );
    assert_eq!(
        f.write(id, 0, &[1; UPLOAD_CHUNK], &f.context).unwrap(),
        UPLOAD_CHUNK as u64
    );
    // Writing the same bytes again, or past the size it began with, is refused too.
    assert_eq!(
        code(f.write(id, 0, b"ab", &f.context)),
        ErrorCode::BadParams
    );
    assert_eq!(
        code(f.write(id, UPLOAD_CHUNK as u64, b"abc", &f.context)),
        ErrorCode::BadParams
    );
    assert_eq!(
        code(f.commit(id, &sha(b"anything"), &f.context)),
        ErrorCode::BadParams,
        "incomplete"
    );
    assert_eq!(
        f.write(id, UPLOAD_CHUNK as u64, b"ab", &f.context).unwrap(),
        UPLOAD_CHUNK as u64 + 2
    );
    // A digest that doesn't match ends the upload and deletes its bytes.
    assert_eq!(
        code(f.commit(id, &sha(b"something else"), &f.context)),
        ErrorCode::Corrupt
    );
    assert!(f.parts().is_empty());
    assert_eq!(
        code(f.write(id, 0, b"ab", &f.context)),
        ErrorCode::Forbidden
    );
    // So does one that differs from the digest given at the start.
    let said = AttachmentUploadBegin {
        name: "said.md".into(),
        byte_length: 2,
        sha256: Some(sha(b"no")),
    };
    let open = f.service.upload_begin(&said, Some(&f.context)).unwrap();
    f.write(&open.upload_id, 0, b"ok", &f.context).unwrap();
    assert_eq!(
        code(f.commit(&open.upload_id, &sha(b"ok"), &f.context)),
        ErrorCode::Corrupt
    );
    assert_eq!(f.records(), 0);
}

#[test]
fn accepts_only_names_that_are_safe_as_one_ntfs_file_in_an_inbox() {
    for name in [
        "",
        "../escape.txt",
        "..",
        ".",
        "folder/file.txt",
        "folder\\file.txt",
        "C:file.txt",
        "file.txt:hidden",
        "a<b.txt",
        "a>b.txt",
        "a\"b.txt",
        "a|b.txt",
        "a?b.txt",
        "a*b.txt",
        "tab\there.txt",
        "bell\u{7}.txt",
        "delete\u{7f}.txt",
        "trailing.",
        "trailing ",
        "CON",
        "con.txt",
        "Nul.tar.gz",
        "AUX .txt",
        "prn",
        "COM1",
        "com9.log",
        "LPT1.txt",
        "lpt0",
        "COM\u{b9}.txt",
        "CONIN$",
        "conout$.txt",
    ] {
        assert_eq!(upload_name(name), None, "{name:?}");
    }
    assert_eq!(upload_name(&"x".repeat(181)), None);
    // UTF-16 units, not characters: 91 emoji are 182 units.
    assert_eq!(upload_name(&"\u{1f600}".repeat(91)), None);
    for name in [
        "report.pdf",
        ".gitignore",
        "a..b.txt",
        "CONSOLE.txt",
        "COM10.txt",
        "my notes (final).md",
        "\u{1f600}.png",
    ] {
        assert_eq!(upload_name(name).as_deref(), Some(name), "{name:?}");
    }
    assert_eq!(
        upload_name(&"x".repeat(180)).map(|name| name.len()),
        Some(180)
    );
    // A Mac sends decomposed names; the PC keeps them composed.
    assert_eq!(
        upload_name("cafe\u{301}.txt").as_deref(),
        Some("caf\u{e9}.txt")
    );
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    for name in ["CON.txt", "../escape.txt", "a:b"] {
        assert_eq!(code(f.begin(name, 1, &f.context)), ErrorCode::BadParams);
    }
    assert!(f.parts().is_empty());
}

#[test]
fn limits_uploads_per_owner_the_bytes_waiting_and_what_the_disk_can_take() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    assert_eq!(
        code(f.begin("huge.bin", MAX_ATTACHMENT_BYTES + 1, &f.context)),
        ErrorCode::BadParams
    );
    let mine: Vec<_> = (0..MAX_UPLOAD_FILES_PER_MESSAGE)
        .map(|n| f.begin(&format!("{n}.txt"), 1, &f.context).unwrap())
        .collect();
    assert_eq!(
        code(f.begin("one-more.txt", 1, &f.context)),
        ErrorCode::Busy
    );
    let phone = paired(&f, "phone");
    f.begin("theirs.txt", 1, &phone).unwrap();
    for open in &mine {
        f.cancel(&open.upload_id, &f.context).unwrap();
    }
    f.begin("again.txt", 1, &f.context).unwrap();

    let f = fixture();
    f.service.set_upload_limits(UploadLimits {
        quota_bytes: 100,
        ..no_limits()
    });
    assert_eq!(code(f.begin("big.bin", 101, &f.context)), ErrorCode::Busy);
    let held = f.upload("first.bin", &[1; 60], &f.context);
    // Committed but unsent bytes still count until their message takes them.
    assert_eq!(code(f.begin("second.bin", 41, &f.context)), ErrorCode::Busy);
    f.send(&[held.id], &f.context).unwrap();
    f.begin("second.bin", 41, &f.context).unwrap();

    let f = fixture();
    f.service.set_upload_limits(UploadLimits {
        free_space_headroom: u64::MAX / 2,
        ..no_limits()
    });
    let refused = f.begin("full.bin", 1, &f.context).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Unavailable);
    assert!(
        refused.message.contains("disk space"),
        "{}",
        refused.message
    );
    f.service.set_upload_limits(no_limits());
    let open = f.begin("filling.bin", 2, &f.context).unwrap();
    f.write(&open.upload_id, 0, b"a", &f.context).unwrap();
    f.service.set_upload_limits(UploadLimits {
        free_space_headroom: u64::MAX / 2,
        ..no_limits()
    });
    assert_eq!(
        code(f.write(&open.upload_id, 1, b"b", &f.context)),
        ErrorCode::Unavailable
    );
}

#[test]
fn ends_a_revoked_devices_upload_part_way_and_deletes_its_bytes() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    let phone = paired(&f, "phone");
    let Principal::Device { device_id } = &phone.principal else {
        unreachable!()
    };
    let waiting = f.upload("done.txt", b"sent", &phone);
    let open = f.begin("half.txt", 4, &phone).unwrap();
    f.write(&open.upload_id, 0, b"ha", &phone).unwrap();
    revoke_device(&f.db.lock().unwrap(), device_id).unwrap();
    assert_eq!(
        code(f.write(&open.upload_id, 2, b"lf", &phone)),
        ErrorCode::Forbidden
    );
    assert!(f.parts().is_empty());
    assert_eq!(
        code(f.commit(&open.upload_id, &sha(b"half"), &phone)),
        ErrorCode::Forbidden
    );
    assert_eq!(code(f.begin("new.txt", 1, &phone)), ErrorCode::Forbidden);
    assert_eq!(code(f.claim(&[waiting.id], &phone)), ErrorCode::Forbidden);
}

#[tokio::test]
async fn a_closed_connection_deletes_its_partial_file_at_once() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    let closing = local("closing");
    let open = f.begin("partial.txt", 4, &closing).unwrap();
    f.write(&open.upload_id, 0, b"pa", &closing).unwrap();
    closing.signal.cancel();
    for _ in 0..500 {
        if f.parts().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(f.parts().is_empty());
}

#[test]
fn a_message_claims_only_its_senders_unexpired_uploads_once() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    let (phone, tablet) = (paired(&f, "phone"), paired(&f, "tablet"));
    let theirs = f.upload("phone.txt", b"phone", &phone);
    for other in [&tablet, &f.context] {
        assert_eq!(
            code(f.claim(std::slice::from_ref(&theirs.id), other)),
            ErrorCode::Forbidden
        );
    }
    // A device's uploads are the device's, whichever of its connections sends them.
    let reconnected = device(
        "phone-again",
        match &phone.principal {
            Principal::Device { device_id } => device_id,
            Principal::Local => unreachable!(),
        },
    );
    f.send(std::slice::from_ref(&theirs.id), &reconnected)
        .unwrap();
    assert_eq!(
        code(f.send(std::slice::from_ref(&theirs.id), &phone)),
        ErrorCode::Unavailable,
        "claimed twice"
    );
    // This PC's uploads belong to the connection that made them.
    let local_file = f.upload("local.txt", b"local", &f.context);
    assert_eq!(
        code(f.claim(std::slice::from_ref(&local_file.id), &local("another"))),
        ErrorCode::Forbidden
    );
    assert_eq!(
        code(f.claim(&[local_file.id.clone(), local_file.id.clone()], &f.context)),
        ErrorCode::BadParams
    );
    assert_eq!(
        code(f.claim(&[daemon::ids::new_id()], &f.context)),
        ErrorCode::Unavailable
    );
    let nine: Vec<String> = (0..9).map(|_| local_file.id.clone()).collect();
    assert_eq!(code(f.claim(&nine, &f.context)), ErrorCode::BadParams);
    // A claim given up before its message is stored leaves the upload for the next try.
    f.claim(std::slice::from_ref(&local_file.id), &f.context)
        .unwrap();
    f.send(std::slice::from_ref(&local_file.id), &f.context)
        .unwrap();

    f.service.set_upload_limits(UploadLimits {
        message_bytes: 5,
        ..no_limits()
    });
    let (a, b) = (
        f.upload("a.txt", b"abc", &f.context),
        f.upload("b.txt", b"abc", &f.context),
    );
    assert_eq!(
        code(f.claim(&[a.id.clone(), b.id.clone()], &f.context)),
        ErrorCode::BadParams
    );
    f.send(&[a.id], &f.context).unwrap();
}

#[test]
fn cancels_an_upload_in_flight_or_one_committed_but_unsent() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    let open = f.begin("flight.txt", 4, &f.context).unwrap();
    f.write(&open.upload_id, 0, b"fl", &f.context).unwrap();
    assert_eq!(
        code(f.cancel(&open.upload_id, &local("another"))),
        ErrorCode::Forbidden
    );
    f.cancel(&open.upload_id, &f.context).unwrap();
    assert!(f.parts().is_empty());
    let committed = f.upload("committed.txt", b"bytes", &f.context);
    assert_eq!(
        code(f.cancel(&committed.id, &local("another"))),
        ErrorCode::Forbidden
    );
    f.cancel(&committed.id, &f.context).unwrap();
    assert!(!f.stored(&committed).exists());
    assert_eq!(f.records(), 0);
    assert_eq!(
        code(f.claim(std::slice::from_ref(&committed.id), &f.context)),
        ErrorCode::Unavailable
    );
    // Cancelling what is already gone is fine.
    f.cancel(&committed.id, &f.context).unwrap();
}

#[tokio::test(start_paused = true)]
async fn sweeps_idle_uploads_unsent_commits_and_stray_partial_files() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    let idle = f.begin("idle.txt", 4, &f.context).unwrap();
    f.write(&idle.upload_id, 0, b"id", &f.context).unwrap();
    let unsent = f.upload("unsent.txt", b"unsent", &f.context);
    let sent = f.upload("sent.txt", b"sent", &f.context);
    let message = f.send(std::slice::from_ref(&sent.id), &f.context).unwrap();
    tokio::time::advance(Duration::from_millis(5 * 60 * 1000 + 1)).await;
    assert_eq!(
        code(f.write(&idle.upload_id, 2, b"le", &f.context)),
        ErrorCode::Expired
    );
    assert!(f.parts().is_empty());
    tokio::time::advance(Duration::from_secs(25 * 60)).await;
    assert_eq!(
        code(f.claim(std::slice::from_ref(&unsent.id), &f.context)),
        ErrorCode::Expired
    );
    f.service.sweep_uploads().unwrap();
    assert!(!f.stored(&unsent).exists());
    assert_eq!(f.records(), 1, "only the sent file is left");
    assert_eq!(read_all(&f, &reference(&message, 0), &f.context), b"sent");
    // At start no upload is in flight, so every partial file is a stray; other names are left alone.
    let stray = f
        .uploads_dir()
        .join(format!("{}.upload.part", daemon::ids::new_id()));
    let other = f.uploads_dir().join("notes.upload.part");
    fs::write(&stray, b"stray").unwrap();
    fs::write(&other, b"not ours").unwrap();
    f.service.cleanup().unwrap();
    assert!(!stray.exists());
    assert!(other.exists());
}

#[tokio::test]
async fn answers_every_upload_method_within_the_manifest() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    let server = server(&f.service).await;
    let context = Some(f.context.clone());
    let bytes = b"manifest";
    let open = server
        .dispatch(
            "attachments.uploadBegin",
            json!({ "name": "manifest.md", "byteLength": bytes.len() }),
            context.clone(),
        )
        .await
        .unwrap();
    protocol::assert_valid("attachments.uploadBegin", &open);
    let upload = open["uploadId"].clone();
    let ack = server
        .dispatch(
            "attachments.uploadWrite",
            json!({ "uploadId": upload, "offset": 0, "bytes": STANDARD.encode(bytes) }),
            context.clone(),
        )
        .await
        .unwrap();
    protocol::assert_valid("attachments.uploadWrite", &ack);
    let committed = server
        .dispatch(
            "attachments.uploadCommit",
            json!({ "uploadId": upload, "sha256": sha(bytes) }),
            context.clone(),
        )
        .await
        .unwrap();
    protocol::assert_valid("attachments.uploadCommit", &committed);
    assert_eq!(committed["attachment"]["contentType"], "text/markdown");
    let cancelled = server
        .dispatch(
            "attachments.uploadCancel",
            json!({ "uploadId": upload }),
            context.clone(),
        )
        .await
        .unwrap();
    protocol::assert_valid("attachments.uploadCancel", &cancelled);
    for (method, params) in [
        (
            "attachments.uploadBegin",
            json!({ "name": "x", "byteLength": MAX_ATTACHMENT_BYTES + 1 }),
        ),
        (
            "attachments.uploadBegin",
            json!({ "name": "x", "byteLength": 1, "path": "C:\\private.txt" }),
        ),
        (
            "attachments.uploadWrite",
            json!({ "uploadId": "not-a-uuid", "offset": 0, "bytes": "YWJj" }),
        ),
    ] {
        let refused = server.dispatch(method, params, context.clone()).await;
        assert_eq!(code(refused), ErrorCode::BadParams, "{method}");
    }
    let refused = server
        .dispatch(
            "attachments.uploadBegin",
            json!({ "name": "x", "byteLength": 1 }),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::Forbidden);
    server.close().await;
}

/// Pauses the next commit inside the statement that records its upload, while it holds the database lock: `entered`
/// says it is paused, and it goes on when `release` is sent or dropped. Like [`hold_a_read_in_progress`], the seam is the
/// test's own: a temporary trigger on the shared connection calls a function that waits on a channel, once.
fn pause_the_next_record(db: &Db) -> Held {
    let (entered_tx, entered) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let (paused, released) = (
        std::sync::atomic::AtomicBool::new(false),
        Mutex::new(released),
    );
    let connection = db.lock().unwrap();
    connection
        .create_scalar_function(
            "pause_the_record",
            0,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8,
            move |_| {
                if !paused.swap(true, Ordering::SeqCst) {
                    let _ = entered_tx.send(());
                    let _ = released.lock().unwrap().recv();
                }
                Ok(1)
            },
        )
        .unwrap();
    connection
        .execute_batch(
            "CREATE TEMP TRIGGER pause_the_record AFTER INSERT ON main.attachments
             BEGIN SELECT pause_the_record(); END;",
        )
        .unwrap();
    Held {
        entered,
        _release: release,
    }
}

/// Gives a racing thread up to a second to get somewhere. Only the code before fix round 1 gets there while the test
/// holds the database; the fixed code waits for the lock instead. The test goes on either way, and what it asserts
/// after doesn't depend on how long this took.
fn up_to_a_second(arrived: impl Fn() -> bool) {
    let until = std::time::Instant::now() + Duration::from_secs(1);
    while !arrived() && std::time::Instant::now() < until {
        std::thread::yield_now();
    }
}

/// I1: a cleanup that runs while a message holds an upload, and gives it back before letting go of the database, keeps
/// it.
#[test]
fn a_cleanup_keeps_an_upload_a_message_gives_back_before_letting_go_of_the_database() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    let held = f.upload("held.txt", b"held", &f.context);
    // A stray partial file, which cleanup deletes: the code before the fix did so before it took the database.
    let stray = f
        .uploads_dir()
        .join(format!("{}.upload.part", daemon::ids::new_id()));
    fs::write(&stray, b"stray").unwrap();
    let db = f.db.lock().unwrap();
    let claim = f
        .service
        .claim_uploads_in(&db, std::slice::from_ref(&held.id), Some(&f.context))
        .unwrap();
    let service = f.service.clone();
    let cleanup = std::thread::spawn(move || service.cleanup());
    up_to_a_second(|| !stray.exists());
    drop(claim);
    drop(db);
    cleanup.join().unwrap().unwrap();
    assert!(f.stored(&held).exists(), "the waiting upload's file stays");
    f.send(std::slice::from_ref(&held.id), &f.context).unwrap();
}

/// I2: a cancel that arrives while the commit of the same upload is publishing it waits for the commit, then removes
/// the committed upload. It never answers `{}` while the upload lives on.
#[test]
fn a_cancel_during_a_commit_removes_the_upload_once_the_commit_is_done() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    let bytes = b"committing";
    let open = f
        .begin("racing.txt", bytes.len() as u64, &f.context)
        .unwrap();
    f.write(&open.upload_id, 0, bytes, &f.context).unwrap();
    let pause = pause_the_next_record(&f.db);
    let commit = {
        let (service, context, id) = (f.service.clone(), f.context.clone(), open.upload_id.clone());
        std::thread::spawn(move || {
            let input = AttachmentUploadCommit {
                upload_id: id,
                sha256: sha(bytes),
            };
            service.upload_commit(&input, Some(&context))
        })
    };
    pause.entered.recv().unwrap();
    let (cancelled_tx, cancelled) = mpsc::channel();
    {
        let (service, context, id) = (f.service.clone(), f.context.clone(), open.upload_id.clone());
        std::thread::spawn(move || {
            let input = AttachmentUploadCancel { upload_id: id };
            let _ = cancelled_tx.send(service.upload_cancel(&input, Some(&context)));
        });
    }
    let early = cancelled.recv_timeout(Duration::from_secs(1)).ok();
    drop(pause);
    let info = commit.join().unwrap().unwrap().attachment;
    let cancel = early.unwrap_or_else(|| cancelled.recv().unwrap());
    assert!(cancel.is_ok(), "{cancel:?}");
    assert!(!f.stored(&info).exists());
    assert_eq!(f.records(), 0);
    assert_eq!(
        code(f.claim(std::slice::from_ref(&info.id), &f.context)),
        ErrorCode::Unavailable
    );
}

/// I3: a commit after the upload sat idle past its lease is refused, and the partial file goes.
#[tokio::test(start_paused = true)]
async fn refuses_a_commit_after_the_upload_sat_idle() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    let open = f.begin("idle.txt", 4, &f.context).unwrap();
    f.write(&open.upload_id, 0, b"idle", &f.context).unwrap();
    tokio::time::advance(Duration::from_millis(5 * 60 * 1000 + 1)).await;
    assert_eq!(
        code(f.commit(&open.upload_id, &sha(b"idle"), &f.context)),
        ErrorCode::Expired
    );
    assert!(f.parts().is_empty());
    assert_eq!(f.records(), 0);
}

/// I4: one owner can't hold the whole quota by declaring big uploads it never sends.
#[test]
fn caps_what_one_owner_holds_so_others_can_still_upload() {
    let f = fixture();
    f.service.set_upload_limits(UploadLimits {
        quota_bytes: 1000,
        owner_bytes: 100,
        ..no_limits()
    });
    f.begin("declared.bin", 60, &f.context).unwrap();
    assert_eq!(code(f.begin("more.bin", 41, &f.context)), ErrorCode::Busy);
    let phone = paired(&f, "phone");
    f.begin("theirs.bin", 100, &phone).unwrap();
}

/// I4: what a revoked device holds, in flight or committed, is freed by the next begin or sweep, with its quota.
#[test]
fn frees_what_a_revoked_device_held_at_the_next_begin_or_sweep() {
    let f = fixture();
    let phone = paired(&f, "phone");
    let committed = f.upload("committed.txt", b"committed", &phone);
    let open = f.begin("flight.txt", 6, &phone).unwrap();
    f.write(&open.upload_id, 0, b"fli", &phone).unwrap();
    f.service.set_upload_limits(UploadLimits {
        quota_bytes: 15,
        ..no_limits()
    });
    assert_eq!(code(f.begin("mine.txt", 1, &f.context)), ErrorCode::Busy);
    let Principal::Device { device_id } = &phone.principal else {
        unreachable!()
    };
    // Revoked in the database only: the device's connections stay open, so nothing else ends its uploads.
    revoke_device(&f.db.lock().unwrap(), device_id).unwrap();
    f.begin("mine.txt", 15, &f.context).unwrap();
    assert!(!f.stored(&committed).exists());
    assert_eq!(f.records(), 0);
    assert_eq!(f.parts().len(), 1, "only this PC's new upload is left");

    let tablet = paired(&f, "tablet");
    f.service.set_upload_limits(no_limits());
    let waiting = f.upload("waiting.txt", b"waiting", &tablet);
    let Principal::Device { device_id } = &tablet.principal else {
        unreachable!()
    };
    revoke_device(&f.db.lock().unwrap(), device_id).unwrap();
    f.service.sweep_uploads().unwrap();
    assert!(!f.stored(&waiting).exists());
    assert_eq!(f.records(), 0);
}

/// I4: a device revoked while its commit flushes publishes nothing. The test's own view of `devices` answers "still
/// paired" to the commit's first check and "revoked" to the second, as if the revocation landed in between.
#[test]
fn a_device_revoked_during_its_commit_publishes_nothing() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    let phone = paired(&f, "phone");
    let open = f.begin("late.txt", 4, &phone).unwrap();
    f.write(&open.upload_id, 0, b"late", &phone).unwrap();
    {
        let connection = f.db.lock().unwrap();
        let checks = AtomicUsize::new(0);
        connection
            .create_scalar_function(
                "paired_until_the_second_check",
                0,
                rusqlite::functions::FunctionFlags::SQLITE_UTF8,
                move |_| Ok(i64::from(checks.fetch_add(1, Ordering::SeqCst) == 0)),
            )
            .unwrap();
        connection
            .execute_batch(
                "CREATE TEMP VIEW devices AS
                   SELECT * FROM main.devices WHERE paired_until_the_second_check();",
            )
            .unwrap();
    }
    assert_eq!(
        code(f.commit(&open.upload_id, &sha(b"late"), &phone)),
        ErrorCode::Forbidden
    );
    assert_eq!(f.records(), 0);
    assert!(f.parts().is_empty());
    assert!(
        fs::read_dir(f.uploads_dir()).unwrap().next().is_none(),
        "no stored copy either"
    );
}

/// I5: a message that finds an upload's stored copy gone drops the upload instead of putting it back to wait, so it no
/// longer counts against the quota.
#[test]
fn a_message_that_finds_an_upload_broken_drops_it() {
    let f = fixture();
    f.service.set_upload_limits(UploadLimits {
        quota_bytes: 10,
        ..no_limits()
    });
    let broken = f.upload("broken.txt", b"broken", &f.context);
    fs::remove_file(f.stored(&broken)).unwrap();
    assert_eq!(
        code(f.claim(std::slice::from_ref(&broken.id), &f.context)),
        ErrorCode::Unavailable
    );
    assert_eq!(f.records(), 0);
    f.begin("whole-quota.bin", 10, &f.context).unwrap();
}

/// Something that stops a sweep deleting `path` until it is dropped. Windows won't delete a file another handle holds
/// without sharing delete; Unix will, so there the file is swapped for a folder with a file in it, which `remove_file`
/// refuses.
#[cfg(windows)]
fn hold(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    fs::File::options()
        .read(true)
        .share_mode(0)
        .open(path)
        .unwrap()
}

/// Not `Held`: that name is the parent module's paused-statement guard.
#[cfg(unix)]
struct Swapped(PathBuf);

#[cfg(unix)]
fn hold(path: &Path) -> Swapped {
    fs::remove_file(path).unwrap();
    fs::create_dir(path).unwrap();
    fs::write(path.join("held"), b"synthetic").unwrap();
    Swapped(path.to_path_buf())
}

#[cfg(unix)]
impl Drop for Swapped {
    fn drop(&mut self) {
        // A plain file is back where the upload was, so the next sweep is what deletes it.
        fs::remove_dir_all(&self.0).unwrap();
        fs::write(&self.0, b"synthetic").unwrap();
    }
}

/// I6: a sweep that can't delete one upload (its file held open, or its record refused) still deletes the rest, and
/// keeps trying that one on the next sweep.
#[tokio::test(start_paused = true)]
async fn keeps_retrying_an_unsent_upload_it_could_not_delete() {
    let f = fixture();
    f.service.set_upload_limits(no_limits());
    let locked = f.upload("locked.txt", b"locked", &f.context);
    let refused = f.upload("refused.txt", b"refused", &f.context);
    let others: Vec<_> = (0..4)
        .map(|n| f.upload(&format!("{n}.txt"), b"other", &f.context))
        .collect();
    tokio::time::advance(Duration::from_secs(30 * 60 + 1)).await;
    let holder = hold(&f.stored(&locked));
    f.db.lock()
        .unwrap()
        .execute_batch(&format!(
            "CREATE TEMP TRIGGER refuse_the_delete BEFORE DELETE ON main.attachments
             WHEN OLD.id = '{}' BEGIN SELECT RAISE(ABORT, 'synthetic'); END;",
            refused.id
        ))
        .unwrap();
    assert!(f.service.sweep_uploads().is_err());
    for other in &others {
        assert!(!f.stored(other).exists());
    }
    assert!(f.stored(&locked).exists());
    assert_eq!(
        f.records(),
        2,
        "the locked and the refused upload are still recorded"
    );
    assert_eq!(
        code(f.claim(std::slice::from_ref(&locked.id), &f.context)),
        ErrorCode::Expired
    );
    drop(holder);
    f.db.lock()
        .unwrap()
        .execute_batch("DROP TRIGGER refuse_the_delete;")
        .unwrap();
    f.service.sweep_uploads().unwrap();
    assert!(!f.stored(&locked).exists());
    assert_eq!(f.records(), 0);
}

/// Review finding I7 said a long name would break the copy or drop the mark past Windows' 260-character path limit.
/// Rust's `std::fs` gives long absolute paths the `\\?\` prefix itself, so both work. The mark is an NTFS stream, so a
/// Mac has nothing to test here.
#[cfg(windows)]
#[test]
fn copies_and_marks_a_long_named_upload_past_the_260_character_path_limit() {
    let f = fixture();
    let home = f
        .root
        .join("bots")
        .join("an-agent-whose-folder-name-is-long-enough-to-matter");
    let name = format!("{}.txt", "n".repeat(176));
    assert_eq!(upload_name(&name).as_deref(), Some(name.as_str()));
    let inbox = home.join("inbox");
    fs::create_dir_all(&inbox).unwrap();
    // An earlier file of the same name makes the copy take the longer `<ms>-<name>` name.
    fs::write(inbox.join(&name), b"earlier").unwrap();
    let source = f.root.join("upload.bin");
    fs::write(&source, b"uploaded").unwrap();
    let copied = daemon::runner::copy_upload_into_inbox(&home, &source, &name).unwrap();
    let path = inbox.join(&copied);
    assert!(path.as_os_str().len() > 260, "{}", path.display());
    daemon::runner::mark_from_internet(&path).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"uploaded");
    let mut zone = path.into_os_string();
    zone.push(":Zone.Identifier");
    assert_eq!(
        fs::read_to_string(zone).unwrap(),
        "[ZoneTransfer]\r\nZoneId=3\r\n"
    );
}
