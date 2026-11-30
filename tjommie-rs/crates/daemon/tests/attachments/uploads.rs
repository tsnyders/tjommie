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
