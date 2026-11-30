//! `attachments.test.ts` and `attachment-companions.test.ts`

use super::{invalid, params, rejects, round_trip, with};
use protocol::attachments::{
    ATTACHMENT_CHUNK_BYTES, AttachmentChunk, AttachmentCompanions, AttachmentUploadAck,
    AttachmentUploadCommitted, AttachmentUploadOpen, MAX_ATTACHMENT_BYTES,
    MAX_UPLOAD_FILES_PER_MESSAGE, UPLOAD_CHUNK_BYTES, attachment_companion_name,
};
use protocol::model::TEAM_ROOM_ID;
use serde_json::json;

const TRANSFER_ID: &str = "83c70656-e163-478e-a934-6a5801f5ef18";

#[test]
fn accepts_only_a_message_owned_reference_never_a_filesystem_or_caller_context() {
    let reference = json!({ "messageId": "message", "attachmentIndex": 0 });
    assert_eq!(params("attachments.metadata", reference.clone()), reference);
    for extra in [
        json!({ "path": "C:\\private.txt" }),
        json!({ "connectionId": "owner" }),
        json!({ "deviceId": "owner" }),
    ] {
        rejects("attachments.metadata", with(reference.clone(), extra));
    }
    rejects(
        "attachments.metadata",
        json!({ "messageId": "x".repeat(129), "attachmentIndex": 0 }),
    );
}

#[test]
fn rejects_oversized_negative_fractional_and_unsafe_byte_ranges() {
    let read = json!({ "transferId": TRANSFER_ID, "offset": 0, "length": 1 });
    for patch in [
        json!({ "length": ATTACHMENT_CHUNK_BYTES + 1 }),
        json!({ "length": 0 }),
        json!({ "offset": -1 }),
        json!({ "offset": 0.5 }),
        json!({ "offset": 9_007_199_254_740_992_u64 }),
    ] {
        rejects("attachments.read", with(read.clone(), patch));
    }
}

#[test]
fn rejects_malformed_or_oversized_base64_responses_before_a_native_write() {
    let chunk = json!({ "transferId": TRANSFER_ID, "revision": "a".repeat(64), "offset": 0, "bytes": "YWJj", "eof": true });
    let _: AttachmentChunk = round_trip("attachments.read", chunk.clone());
    let oversized = "A".repeat(4 * (ATTACHMENT_CHUNK_BYTES as usize).div_ceil(3) + 4);
    for bytes in ["abc", "YWJj\n", "!!!!", oversized.as_str()] {
        invalid(
            "attachments.read",
            with(chunk.clone(), json!({ "bytes": bytes })),
        );
    }
}

#[test]
fn normalizes_explicit_companion_names_without_accepting_host_paths_urls_or_traversal() {
    assert_eq!(
        attachment_companion_name("./images/chart%20one.png").as_deref(),
        Some("images/chart one.png")
    );
    for name in [
        "../private.png",
        "a/../private.png",
        "%2e%2e/private.png",
        "a/%2f../private",
        "/private.png",
        "//host/file",
        "C:\\private.png",
        "https://host/image",
        "image.png?secret",
        "a/%252e%252e/file",
        "a//b",
        "a\u{0}b",
    ] {
        assert_eq!(attachment_companion_name(name), None, "{name}");
    }
    let companion = |index: u32| json!({ "name": "chart.png", "attachmentId": "41f8bac7-358c-48cf-9f48-a3a358804da6", "attachmentIndex": index });
    assert!(serde_json::from_value::<AttachmentCompanions>(json!([companion(1)])).is_ok());
    assert!(
        serde_json::from_value::<AttachmentCompanions>(json!([companion(1), companion(2)]))
            .is_err()
    );
}

const UPLOAD_ID: &str = "5d0b8f8e-3c1a-4f3e-9a51-2b7f0c6d9e14";

#[test]
fn begins_an_upload_with_a_bounded_name_and_size_and_an_optional_digest() {
    let begin = json!({ "name": "report.pdf", "byteLength": 3 });
    assert_eq!(params("attachments.uploadBegin", begin.clone()), begin);
    let digested = with(begin.clone(), json!({ "sha256": "a".repeat(64) }));
    assert_eq!(
        params("attachments.uploadBegin", digested.clone()),
        digested
    );
    for patch in [
        json!({ "name": "" }),
        json!({ "name": "x".repeat(256) }),
        json!({ "byteLength": MAX_ATTACHMENT_BYTES + 1 }),
        json!({ "byteLength": -1 }),
        json!({ "byteLength": 0.5 }),
        json!({ "sha256": "A".repeat(64) }),
        json!({ "path": "C:\\private.txt" }),
    ] {
        rejects("attachments.uploadBegin", with(begin.clone(), patch));
    }
}

#[test]
fn lets_the_host_choose_a_chunk_size_no_larger_than_a_download_chunk() {
    const { assert!(UPLOAD_CHUNK_BYTES <= ATTACHMENT_CHUNK_BYTES) };
    let open = json!({ "uploadId": UPLOAD_ID, "chunkBytes": UPLOAD_CHUNK_BYTES, "maxBytes": MAX_ATTACHMENT_BYTES, "expiresAt": "2026-11-30T00:00:00.000Z" });
    let _: AttachmentUploadOpen = round_trip("attachments.uploadBegin", open.clone());
    let _: AttachmentUploadOpen = round_trip(
        "attachments.uploadBegin",
        with(
            open.clone(),
            json!({ "chunkBytes": ATTACHMENT_CHUNK_BYTES }),
        ),
    );
    for patch in [
        json!({ "chunkBytes": 0 }),
        json!({ "chunkBytes": ATTACHMENT_CHUNK_BYTES + 1 }),
        json!({ "uploadId": "upload" }),
        json!({ "maxBytes": MAX_ATTACHMENT_BYTES + 1 }),
        json!({ "expiresAt": "tomorrow" }),
    ] {
        invalid("attachments.uploadBegin", with(open.clone(), patch));
    }
}

#[test]
fn writes_only_non_empty_standard_base64_at_safe_offsets() {
    let write = json!({ "uploadId": UPLOAD_ID, "offset": 0, "bytes": "YWJj" });
    assert_eq!(params("attachments.uploadWrite", write.clone()), write);
    let oversized = "A".repeat(4 * (ATTACHMENT_CHUNK_BYTES as usize).div_ceil(3) + 4);
    for bytes in ["", "abc", "YWJj\n", "!!!!", oversized.as_str()] {
        rejects(
            "attachments.uploadWrite",
            with(write.clone(), json!({ "bytes": bytes })),
        );
    }
    for offset in [json!(-1), json!(0.5), json!(9_007_199_254_740_992_u64)] {
        rejects(
            "attachments.uploadWrite",
            with(write.clone(), json!({ "offset": offset })),
        );
    }
    let _: AttachmentUploadAck = round_trip(
        "attachments.uploadWrite",
        json!({ "uploadId": UPLOAD_ID, "receivedBytes": 3 }),
    );
}

#[test]
fn commits_against_a_digest_and_answers_with_the_attachment() {
    let commit = json!({ "uploadId": UPLOAD_ID, "sha256": "a".repeat(64) });
    assert_eq!(params("attachments.uploadCommit", commit.clone()), commit);
    for commit in [
        json!({ "uploadId": UPLOAD_ID }),
        json!({ "uploadId": UPLOAD_ID, "sha256": "abc" }),
    ] {
        rejects("attachments.uploadCommit", commit);
    }
    let attachment = json!({ "id": UPLOAD_ID, "hostId": "host", "name": "report.pdf", "size": 3, "contentType": "application/pdf", "sha256": "a".repeat(64) });
    let _: AttachmentUploadCommitted = round_trip(
        "attachments.uploadCommit",
        json!({ "attachment": attachment }),
    );
    let cancel = json!({ "uploadId": UPLOAD_ID });
    assert_eq!(params("attachments.uploadCancel", cancel.clone()), cancel);
    rejects(
        "attachments.uploadCancel",
        with(cancel, json!({ "transferId": UPLOAD_ID })),
    );
}

#[test]
fn lets_chat_send_and_room_post_claim_up_to_the_per_message_limit_of_uploads() {
    let ids = vec![UPLOAD_ID; MAX_UPLOAD_FILES_PER_MESSAGE];
    assert_eq!(
        params(
            "chat.send",
            json!({ "botId": "b", "text": "hi", "attachmentIds": ids })
        ),
        json!({ "botId": "b", "text": "hi", "files": [], "attachmentIds": ids })
    );
    assert_eq!(
        params("room.post", json!({ "text": "hi", "attachmentIds": ids })),
        json!({ "roomId": TEAM_ROOM_ID, "text": "hi", "attachmentIds": ids })
    );
    let too_many = [ids.clone(), vec![UPLOAD_ID]].concat();
    for attachment_ids in [json!(too_many), json!(["upload"])] {
        rejects(
            "chat.send",
            json!({ "botId": "b", "text": "hi", "attachmentIds": attachment_ids }),
        );
        rejects(
            "room.post",
            json!({ "text": "hi", "attachmentIds": attachment_ids }),
        );
    }
}
