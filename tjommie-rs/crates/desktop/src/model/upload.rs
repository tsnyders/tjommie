//! Files attached in another PC's chat (plan M1.U3). A file there can't go as a path on this computer: it goes up to that
//! PC first, through `attachments.upload*`, in order and in the chunks the PC chose, with its SHA-256 worked out on the
//! way. The message then claims it by id (`chat.send`'s `attachmentIds`). A PC from before uploads (0.6.0) answers
//! `unknown_method`; [`UploadSupport`] remembers that for the connection, so Attach says to update that PC and nothing
//! asks it again until the next connection. No GPUI here: the composer runs [`upload_file`] off the UI thread and draws
//! what it reports.

use std::io::{ErrorKind, Read};
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use client::{Rpc, RpcError};
use protocol::ErrorCode;
use protocol::attachments::{
    ATTACHMENT_CHUNK_BYTES, AttachmentInfo, AttachmentUploadBegin, AttachmentUploadCancel,
    AttachmentUploadCommit, AttachmentUploadWrite, MAX_ATTACHMENT_BYTES,
};
use protocol::wire::method;
use sha2::{Digest, Sha256};

use super::attachments::file_name;
use super::document_ranges::Signal;

/// What Attach says on a PC from before uploads.
pub const UPLOADS_UNSUPPORTED: &str =
    "Update Tjommie on that PC to 0.6.1 or later to attach files.";

/// Why an upload didn't finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadError {
    /// The PC is from before uploads: it doesn't know the methods.
    Unsupported,
    /// The person cancelled it.
    Cancelled,
    /// Why, in words for the file's chip.
    Failed(String),
}

fn failed(text: &str) -> UploadError {
    UploadError::Failed(text.to_owned())
}

/// A daemon error as the chip says it. The daemon words its upload errors for people ("The PC is low on disk space."),
/// so they're shown as they come.
fn rpc_failure(error: RpcError) -> UploadError {
    match error {
        RpcError::Daemon {
            code: ErrorCode::UnknownMethod,
            ..
        } => UploadError::Unsupported,
        RpcError::Daemon { message, .. } => UploadError::Failed(message),
        RpcError::Closed(_) => failed("That PC is offline. Reconnect and try again."),
        RpcError::BadParams(_) | RpcError::BadResult(_) => {
            failed("The file couldn't be uploaded. Try again.")
        }
    }
}

/// Which connection said it can't take uploads: a PC (`None`: this one) and its connection's generation. Another PC, or
/// a new connection to the same one, asks again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UploadSupport {
    refused: Option<(Option<String>, Option<u64>)>,
}

impl UploadSupport {
    /// Remembers a refusal on a concrete connection. An upload that went over none (it started while offline) proves
    /// nothing about the next one, so it isn't remembered.
    pub fn refuse(&mut self, host: Option<String>, link: Option<u64>) {
        if link.is_some() {
            self.refused = Some((host, link));
        }
    }

    pub fn refused(&self, host: &Option<String>, link: Option<u64>) -> bool {
        self.refused
            .as_ref()
            .is_some_and(|(refused_host, refused_link)| {
                refused_host == host && *refused_link == link
            })
    }
}

/// At most this many uploads run at once from one chat; the rest wait their turn, so eight 200 MB files don't all stream
/// at once.
pub const RUNNING_UPLOADS: usize = 2;

/// Which waiting uploads may start now: the first ones, while fewer than [`RUNNING_UPLOADS`] run.
pub fn uploads_to_start<T>(running: usize, waiting: impl IntoIterator<Item = T>) -> Vec<T> {
    waiting
        .into_iter()
        .take(RUNNING_UPLOADS.saturating_sub(running))
        .collect()
}

/// How far an upload got, as the whole percentage its chip shows.
pub fn percent(sent: u64, total: u64) -> u64 {
    (sent.min(total) * 100).checked_div(total).unwrap_or(0)
}

/// Lets an upload's progress through only when its percentage moves: a 200 MB file is 4,358 chunks of 47 KiB, but its
/// chip has 101 percentages to show.
#[derive(Debug, Default)]
pub struct ProgressSteps {
    shown: Option<u64>,
}

impl ProgressSteps {
    /// The new percentage, or `None` when it is the one already shown.
    pub fn next(&mut self, sent: u64, total: u64) -> Option<u64> {
        let now = percent(sent, total);
        if self.shown == Some(now) {
            return None;
        }
        self.shown = Some(now);
        Some(now)
    }
}

/// Uploads the file at `path` (read here, so run it off the UI thread). See [`upload`].
pub async fn upload_file<R: Rpc>(
    rpc: &R,
    path: &Path,
    signal: &Signal,
    progress: impl FnMut(u64, u64),
) -> Result<AttachmentInfo, UploadError> {
    let unreadable = || failed("The file couldn't be read.");
    let mut file = std::fs::File::open(path).map_err(|_| unreadable())?;
    let metadata = file.metadata().map_err(|_| unreadable())?;
    if !metadata.is_file() {
        return Err(unreadable());
    }
    let name = file_name(&path.to_string_lossy()).to_owned();
    upload(rpc, &name, metadata.len(), &mut file, signal, progress).await
}

/// Uploads `len` bytes of `source` as `name`: begin, then each chunk in order at most the size the PC chose, then a
/// commit with the SHA-256 of what was sent. `progress` hears each chunk the PC acknowledged, as (sent, total). An
/// aborted `signal` stops between chunks; whatever was begun is then cancelled on the PC, as it is after any failure,
/// and after a cancel that came during the commit.
pub async fn upload<R: Rpc>(
    rpc: &R,
    name: &str,
    len: u64,
    source: &mut (impl Read + ?Sized),
    signal: &Signal,
    mut progress: impl FnMut(u64, u64),
) -> Result<AttachmentInfo, UploadError> {
    if len > MAX_ATTACHMENT_BYTES {
        return Err(failed("The file exceeds the 200 MB sharing limit."));
    }
    if signal.aborted() {
        return Err(UploadError::Cancelled);
    }
    let open = rpc
        .call::<method::AttachmentsUploadBegin>(AttachmentUploadBegin {
            name: name.to_owned(),
            byte_length: len,
            sha256: None,
        })
        .await
        .map_err(rpc_failure)?;
    let upload_id = open.upload_id;
    let sent = send(
        rpc,
        &upload_id,
        open.chunk_bytes,
        len,
        source,
        signal,
        &mut progress,
    )
    .await;
    match sent {
        Ok(info) if !signal.aborted() => Ok(info),
        outcome => {
            let _ = rpc
                .call::<method::AttachmentsUploadCancel>(AttachmentUploadCancel { upload_id })
                .await;
            Err(match outcome {
                Err(error) if !signal.aborted() => error,
                _ => UploadError::Cancelled,
            })
        }
    }
}

/// The chunks and the commit of a begun upload.
async fn send<R: Rpc>(
    rpc: &R,
    upload_id: &str,
    chunk_bytes: u32,
    len: u64,
    source: &mut (impl Read + ?Sized),
    signal: &Signal,
    progress: &mut impl FnMut(u64, u64),
) -> Result<AttachmentInfo, UploadError> {
    if chunk_bytes == 0 || chunk_bytes > ATTACHMENT_CHUNK_BYTES {
        return Err(failed("That PC asked for chunks of a size it can't take."));
    }
    let changed = || failed("The file changed while it was uploading. Attach it again.");
    // A file that ends early has changed; any other failed read is a read error, and says so (M1 follow-up F2).
    let unreadable = |error: std::io::Error| match error.kind() {
        ErrorKind::UnexpectedEof => changed(),
        _ => UploadError::Failed(format!("Couldn't read the file: {error}")),
    };
    let mut hash = Sha256::new();
    let mut sent = 0u64;
    while sent < len {
        if signal.aborted() {
            return Err(UploadError::Cancelled);
        }
        let want = u64::from(chunk_bytes).min(len - sent);
        let mut chunk = vec![0u8; usize::try_from(want).map_err(|_| changed())?];
        source.read_exact(&mut chunk).map_err(unreadable)?;
        hash.update(&chunk);
        let ack = rpc
            .call::<method::AttachmentsUploadWrite>(AttachmentUploadWrite {
                upload_id: upload_id.to_owned(),
                offset: sent,
                bytes: STANDARD.encode(&chunk),
            })
            .await
            .map_err(rpc_failure)?;
        sent += want;
        if ack.received_bytes != sent {
            return Err(failed("That PC lost track of the upload. Try again."));
        }
        progress(sent, len);
    }
    // A file that grew since it was measured has more to read. A read a signal interrupted (EINTR, on Unix) is asked
    // again, as `read_exact` does for the chunks.
    let more = loop {
        match source.read(&mut [0u8; 1]) {
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            read => break read.map_err(unreadable)?,
        }
    };
    if more != 0 {
        return Err(changed());
    }
    if signal.aborted() {
        return Err(UploadError::Cancelled);
    }
    rpc.call::<method::AttachmentsUploadCommit>(AttachmentUploadCommit {
        upload_id: upload_id.to_owned(),
        sha256: format!("{:x}", hash.finalize()),
    })
    .await
    .map(|committed| committed.attachment)
    .map_err(rpc_failure)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use client::CloseReason;
    use futures::executor::block_on;
    use protocol::attachments::{
        AttachmentUploadAck, AttachmentUploadCommitted, AttachmentUploadOpen,
    };
    use protocol::wire::Empty;
    use serde_json::Value;

    use super::*;
    use crate::model::testing::FakeRpc;

    const ID: &str = "41f8bac7-358c-48cf-9f48-a3a358804da6";

    fn info(size: u64, sha256: &str) -> AttachmentInfo {
        AttachmentInfo {
            id: ID.into(),
            host_id: "pc-2".into(),
            name: "notes.md".into(),
            size,
            content_type: "text/markdown".into(),
            sha256: sha256.into(),
        }
    }

    /// A PC that takes uploads in chunks of `chunk` bytes: it acknowledges what it was sent and commits whatever the
    /// digest says.
    fn host(chunk: u32) -> FakeRpc {
        FakeRpc::new()
            .on::<method::AttachmentsUploadBegin>(move |params| {
                Ok(AttachmentUploadOpen {
                    upload_id: "u1".into(),
                    chunk_bytes: chunk,
                    max_bytes: params["byteLength"].as_u64().unwrap_or(0),
                    expires_at: "2026-11-30T00:05:00.000Z".into(),
                })
            })
            .on::<method::AttachmentsUploadWrite>(|params| {
                let bytes = STANDARD
                    .decode(params["bytes"].as_str().unwrap_or(""))
                    .unwrap_or_default();
                Ok(AttachmentUploadAck {
                    upload_id: "u1".into(),
                    received_bytes: params["offset"].as_u64().unwrap_or(0) + bytes.len() as u64,
                })
            })
            .on::<method::AttachmentsUploadCommit>(|params| {
                Ok(AttachmentUploadCommitted {
                    attachment: info(0, params["sha256"].as_str().unwrap_or("")),
                })
            })
            .on::<method::AttachmentsUploadCancel>(|_| Ok(Empty {}))
    }

    fn called(rpc: &FakeRpc, name: &str) -> Vec<Value> {
        rpc.calls()
            .into_iter()
            .filter(|(method, _)| *method == name)
            .map(|(_, params)| params)
            .collect()
    }

    fn run(
        rpc: &FakeRpc,
        bytes: &[u8],
        signal: &Signal,
    ) -> (Result<AttachmentInfo, UploadError>, Vec<(u64, u64)>) {
        let mut reports = Vec::new();
        let outcome = block_on(upload(
            rpc,
            "notes.md",
            bytes.len() as u64,
            &mut &bytes[..],
            signal,
            |sent, total| reports.push((sent, total)),
        ));
        (outcome, reports)
    }

    #[test]
    fn sends_the_chunks_the_pc_chose_in_order_and_commits_their_digest() {
        let rpc = host(4);
        let bytes = b"0123456789";
        let (outcome, reports) = run(&rpc, bytes, &Signal::new());
        let expected = format!("{:x}", Sha256::digest(bytes));
        assert_eq!(outcome, Ok(info(0, &expected)));
        assert_eq!(
            called(&rpc, "attachments.uploadBegin"),
            [serde_json::json!({ "name": "notes.md", "byteLength": 10 })]
        );
        let writes = called(&rpc, "attachments.uploadWrite");
        let offsets: Vec<u64> = writes
            .iter()
            .filter_map(|write| write["offset"].as_u64())
            .collect();
        assert_eq!(offsets, [0, 4, 8]);
        let sent: Vec<u8> = writes
            .iter()
            .flat_map(|write| {
                STANDARD
                    .decode(write["bytes"].as_str().unwrap_or(""))
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(sent, bytes);
        assert_eq!(reports, [(4, 10), (8, 10), (10, 10)]);
        assert_eq!(
            called(&rpc, "attachments.uploadCommit"),
            [serde_json::json!({ "uploadId": "u1", "sha256": expected })]
        );
        assert!(called(&rpc, "attachments.uploadCancel").is_empty());
    }

    #[test]
    fn an_empty_file_commits_without_a_chunk() {
        let rpc = host(4);
        let (outcome, reports) = run(&rpc, b"", &Signal::new());
        assert!(outcome.is_ok());
        assert!(called(&rpc, "attachments.uploadWrite").is_empty());
        assert!(reports.is_empty());
        assert_eq!(called(&rpc, "attachments.uploadCommit").len(), 1);
    }

    #[test]
    fn a_cancel_stops_between_chunks_and_cancels_the_upload_on_the_pc() {
        let signal = Signal::new();
        let writes = Arc::new(Mutex::new(0));
        let (cancel, counted) = (signal.clone(), writes.clone());
        let rpc = host(4).on::<method::AttachmentsUploadWrite>(move |params| {
            // The person cancels while the first chunk is on its way.
            *counted
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
            cancel.abort();
            Ok(AttachmentUploadAck {
                upload_id: "u1".into(),
                received_bytes: params["offset"].as_u64().unwrap_or(0) + 4,
            })
        });
        let (outcome, _) = run(&rpc, b"0123456789", &signal);
        assert_eq!(outcome, Err(UploadError::Cancelled));
        assert_eq!(
            *writes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            1
        );
        assert!(called(&rpc, "attachments.uploadCommit").is_empty());
        assert_eq!(
            called(&rpc, "attachments.uploadCancel"),
            [serde_json::json!({ "uploadId": "u1" })]
        );
    }

    #[test]
    fn a_cancel_before_it_starts_asks_the_pc_nothing() {
        let rpc = host(4);
        let signal = Signal::new();
        signal.abort();
        let (outcome, _) = run(&rpc, b"0123", &signal);
        assert_eq!(outcome, Err(UploadError::Cancelled));
        assert!(rpc.calls().is_empty());
    }

    #[test]
    fn an_older_pc_is_unsupported_and_asked_nothing_more() {
        // FakeRpc answers a method it has no answer for as unknown_method, as a 0.6.0 daemon does.
        let rpc = FakeRpc::new();
        let (outcome, _) = run(&rpc, b"0123", &Signal::new());
        assert_eq!(outcome, Err(UploadError::Unsupported));
        assert_eq!(rpc.calls().len(), 1, "only the begin");
    }

    #[test]
    fn the_pcs_own_words_explain_a_refusal_and_the_upload_is_cancelled() {
        let rpc = host(4).on::<method::AttachmentsUploadWrite>(|_| {
            Err(RpcError::Daemon {
                code: ErrorCode::Unavailable,
                message: "The PC is low on disk space.".into(),
            })
        });
        let (outcome, _) = run(&rpc, b"0123456789", &Signal::new());
        assert_eq!(
            outcome,
            Err(UploadError::Failed("The PC is low on disk space.".into()))
        );
        assert_eq!(called(&rpc, "attachments.uploadCancel").len(), 1);
        let offline = host(4).on::<method::AttachmentsUploadBegin>(|_| {
            Err(RpcError::Closed(CloseReason {
                code: 1006,
                reason: String::new(),
                opened: true,
            }))
        });
        let (outcome, _) = run(&offline, b"0123", &Signal::new());
        assert_eq!(
            outcome,
            Err(UploadError::Failed(
                "That PC is offline. Reconnect and try again.".into()
            ))
        );
    }

    #[test]
    fn refuses_a_file_over_the_limit_or_one_that_changed_size() {
        let rpc = host(4);
        let mut nothing: &[u8] = b"";
        let outcome = block_on(upload(
            &rpc,
            "huge.bin",
            MAX_ATTACHMENT_BYTES + 1,
            &mut nothing,
            &Signal::new(),
            |_, _| {},
        ));
        assert_eq!(
            outcome,
            Err(UploadError::Failed(
                "The file exceeds the 200 MB sharing limit.".into()
            ))
        );
        assert!(rpc.calls().is_empty());
        let changed = Err(UploadError::Failed(
            "The file changed while it was uploading. Attach it again.".into(),
        ));
        // Shorter than measured, then longer.
        for (said, bytes) in [(10, &b"01234"[..]), (4, &b"0123456789"[..])] {
            let rpc = host(4);
            let mut source = bytes;
            let outcome = block_on(upload(
                &rpc,
                "notes.md",
                said,
                &mut source,
                &Signal::new(),
                |_, _| {},
            ));
            assert_eq!(outcome, changed);
            assert_eq!(called(&rpc, "attachments.uploadCancel").len(), 1);
            assert!(called(&rpc, "attachments.uploadCommit").is_empty());
        }
    }

    /// A file as a reader that fails once, at read number `at` (0 is the first), with an error of `kind`, then reads on.
    struct FailsOnce<'a> {
        bytes: &'a [u8],
        reads: usize,
        at: usize,
        kind: ErrorKind,
    }

    impl Read for FailsOnce<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let now = self.reads;
            self.reads += 1;
            if now == self.at {
                return Err(std::io::Error::new(self.kind, "Access is denied."));
            }
            self.bytes.read(buf)
        }
    }

    /// Uploads ten bytes in chunks of 4: reads 0 to 2 are the chunks, read 3 checks that the file didn't grow.
    fn upload_failing_once(
        at: usize,
        kind: ErrorKind,
    ) -> (FakeRpc, Result<AttachmentInfo, UploadError>) {
        let rpc = host(4);
        let mut source = FailsOnce {
            bytes: b"0123456789",
            reads: 0,
            at,
            kind,
        };
        let outcome = block_on(upload(
            &rpc,
            "notes.md",
            10,
            &mut source,
            &Signal::new(),
            |_, _| {},
        ));
        (rpc, outcome)
    }

    /// M1 follow-up F2: a read a signal interrupts (EINTR, on Unix) is read again, the last one too.
    #[test]
    fn an_interrupted_read_is_read_again() {
        let expected = format!("{:x}", Sha256::digest(b"0123456789"));
        for at in [1, 3] {
            let (rpc, outcome) = upload_failing_once(at, ErrorKind::Interrupted);
            assert_eq!(outcome, Ok(info(0, &expected)), "interrupted at read {at}");
            assert!(called(&rpc, "attachments.uploadCancel").is_empty());
        }
    }

    /// M1 follow-up F2: a read that fails says so; it isn't a file that changed. The upload is cancelled on the PC.
    #[test]
    fn a_read_that_fails_says_so_rather_than_that_the_file_changed() {
        for at in [1, 3] {
            let (rpc, outcome) = upload_failing_once(at, ErrorKind::PermissionDenied);
            assert_eq!(
                outcome,
                Err(UploadError::Failed(
                    "Couldn't read the file: Access is denied.".into()
                )),
                "failed at read {at}"
            );
            assert_eq!(called(&rpc, "attachments.uploadCancel").len(), 1);
            assert!(called(&rpc, "attachments.uploadCommit").is_empty());
        }
    }

    #[test]
    fn uploads_a_file_from_disk_by_its_name() {
        let path =
            std::env::temp_dir().join(format!("tjommie-upload-test-{}.md", std::process::id()));
        std::fs::write(&path, b"# Notes\n").unwrap_or_default();
        let rpc = host(64);
        let outcome = block_on(upload_file(&rpc, &path, &Signal::new(), |_, _| {}));
        let _ = std::fs::remove_file(&path);
        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(
            called(&rpc, "attachments.uploadBegin")
                .first()
                .and_then(|begin| begin["name"].as_str().map(str::to_owned)),
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        );
        let missing = block_on(upload_file(&rpc, &path, &Signal::new(), |_, _| {}));
        assert_eq!(
            missing,
            Err(UploadError::Failed("The file couldn't be read.".into()))
        );
    }

    #[test]
    fn refuses_a_chunk_size_the_pc_cant_take_and_cancels_the_upload() {
        for chunk in [0, ATTACHMENT_CHUNK_BYTES + 1] {
            let rpc = host(chunk);
            let (outcome, _) = run(&rpc, b"0123", &Signal::new());
            assert_eq!(
                outcome,
                Err(UploadError::Failed(
                    "That PC asked for chunks of a size it can't take.".into()
                )),
                "{chunk}"
            );
            assert!(called(&rpc, "attachments.uploadWrite").is_empty());
            assert_eq!(called(&rpc, "attachments.uploadCancel").len(), 1);
        }
    }

    #[test]
    fn stops_when_the_pc_acknowledges_another_length_than_was_sent() {
        let rpc = host(4).on::<method::AttachmentsUploadWrite>(|_| {
            Ok(AttachmentUploadAck {
                upload_id: "u1".into(),
                received_bytes: 3,
            })
        });
        let (outcome, reports) = run(&rpc, b"0123456789", &Signal::new());
        assert_eq!(
            outcome,
            Err(UploadError::Failed(
                "That PC lost track of the upload. Try again.".into()
            ))
        );
        assert_eq!(called(&rpc, "attachments.uploadWrite").len(), 1);
        assert!(reports.is_empty());
        assert!(called(&rpc, "attachments.uploadCommit").is_empty());
        assert_eq!(called(&rpc, "attachments.uploadCancel").len(), 1);
    }

    #[test]
    fn a_cancel_during_the_commit_deletes_the_committed_upload_on_the_pc() {
        let signal = Signal::new();
        let cancel = signal.clone();
        let rpc = host(4).on::<method::AttachmentsUploadCommit>(move |params| {
            // The person cancels while the commit is on its way: the PC commits anyway.
            cancel.abort();
            Ok(AttachmentUploadCommitted {
                attachment: info(0, params["sha256"].as_str().unwrap_or("")),
            })
        });
        let (outcome, _) = run(&rpc, b"0123456789", &signal);
        assert_eq!(outcome, Err(UploadError::Cancelled));
        assert_eq!(called(&rpc, "attachments.uploadCommit").len(), 1);
        assert_eq!(
            called(&rpc, "attachments.uploadCancel"),
            [serde_json::json!({ "uploadId": "u1" })]
        );
    }

    #[test]
    fn reports_progress_only_when_the_percentage_moves() {
        let total = MAX_ATTACHMENT_BYTES;
        let chunk = 47 * 1024;
        let mut steps = ProgressSteps::default();
        let mut shown = Vec::new();
        let mut sent = 0;
        while sent < total {
            sent = (sent + chunk).min(total);
            shown.extend(steps.next(sent, total));
        }
        assert_eq!(shown.len(), 101, "0 to 100, once each, of 4,358 chunks");
        assert!(shown.windows(2).all(|pair| pair.first() < pair.last()));
        assert_eq!(shown.last(), Some(&100));
        assert_eq!(percent(0, 0), 0);
    }

    #[test]
    fn lets_two_uploads_run_at_once_and_the_rest_wait() {
        assert_eq!(uploads_to_start(0, [1, 2, 3]), [1, 2]);
        assert_eq!(uploads_to_start(1, [2, 3]), [2]);
        assert!(uploads_to_start(2, [3]).is_empty());
        assert!(uploads_to_start(3, [4]).is_empty());
    }

    #[test]
    fn remembers_a_refusal_for_its_pc_and_connection_only() {
        let mut support = UploadSupport::default();
        let pc = Some("pc-2".to_owned());
        assert!(!support.refused(&pc, Some(1)));
        support.refuse(pc.clone(), Some(1));
        assert!(support.refused(&pc, Some(1)));
        assert!(
            !support.refused(&pc, Some(2)),
            "a new connection asks again"
        );
        assert!(!support.refused(&Some("pc-3".to_owned()), Some(1)));
        assert!(!support.refused(&None, Some(1)));
        // A refusal over no connection (an upload that started offline) proves nothing and isn't remembered.
        let mut offline = UploadSupport::default();
        offline.refuse(pc.clone(), None);
        assert!(!offline.refused(&pc, None));
        assert_eq!(offline, UploadSupport::default());
    }
}
