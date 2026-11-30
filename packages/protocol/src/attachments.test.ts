import { describe, expect, it } from "vitest";
import {
  ATTACHMENT_CHUNK_BYTES, AttachmentChunk, AttachmentRead, AttachmentRef, AttachmentUploadAck, AttachmentUploadBegin, AttachmentUploadCancel, AttachmentUploadCommit,
  AttachmentUploadCommitted, AttachmentUploadOpen, AttachmentUploadWrite, MAX_ATTACHMENT_BYTES, MAX_UPLOAD_FILES_PER_MESSAGE, UPLOAD_CHUNK_BYTES,
} from "./attachments.ts";
import { TEAM_ROOM_ID } from "./model.ts";
import { methods } from "./wire.ts";

describe("attachment wire boundaries", () => {
  const transferId = "83c70656-e163-478e-a934-6a5801f5ef18";
  it("accepts only a message-owned reference, never a filesystem or caller context", () => {
    expect(AttachmentRef.parse({ messageId: "message", attachmentIndex: 0 })).toEqual({ messageId: "message", attachmentIndex: 0 });
    for (const extra of [{ path: "C:\\private.txt" }, { connectionId: "owner" }, { deviceId: "owner" }]) expect(AttachmentRef.safeParse({ messageId: "message", attachmentIndex: 0, ...extra }).success).toBe(false);
    expect(AttachmentRef.safeParse({ messageId: "x".repeat(129), attachmentIndex: 0 }).success).toBe(false);
  });
  it("rejects oversized, negative, fractional and unsafe byte ranges", () => {
    for (const patch of [{ length: ATTACHMENT_CHUNK_BYTES + 1 }, { length: 0 }, { offset: -1 }, { offset: 0.5 }, { offset: Number.MAX_SAFE_INTEGER + 1 }]) expect(AttachmentRead.safeParse({ transferId, offset: 0, length: 1, ...patch }).success).toBe(false);
  });
  it("rejects malformed or oversized base64 responses before a native write", () => {
    const chunk = { transferId, revision: "a".repeat(64), offset: 0, bytes: "YWJj", eof: true };
    expect(AttachmentChunk.safeParse(chunk).success).toBe(true);
    for (const bytes of ["abc", "YWJj\n", "!!!!", "A".repeat(4 * Math.ceil(ATTACHMENT_CHUNK_BYTES / 3) + 4)]) expect(AttachmentChunk.safeParse({ ...chunk, bytes }).success).toBe(false);
  });
});

describe("attachment upload wire boundaries", () => {
  const uploadId = "5d0b8f8e-3c1a-4f3e-9a51-2b7f0c6d9e14";
  const sha256 = "a".repeat(64);
  it("begins an upload with a bounded name and size, and an optional digest", () => {
    const begin = { name: "report.pdf", byteLength: 3 };
    expect(AttachmentUploadBegin.parse(begin)).toEqual(begin);
    expect(AttachmentUploadBegin.parse({ ...begin, sha256 })).toEqual({ ...begin, sha256 });
    for (const patch of [{ name: "" }, { name: "x".repeat(256) }, { byteLength: MAX_ATTACHMENT_BYTES + 1 }, { byteLength: -1 }, { byteLength: 0.5 }, { sha256: "A".repeat(64) }, { path: "C:\\private.txt" }]) {
      expect(AttachmentUploadBegin.safeParse({ ...begin, ...patch }).success).toBe(false);
    }
  });
  it("lets the host choose a chunk size no larger than a download chunk", () => {
    expect(UPLOAD_CHUNK_BYTES).toBeLessThanOrEqual(ATTACHMENT_CHUNK_BYTES);
    const open = { uploadId, chunkBytes: UPLOAD_CHUNK_BYTES, maxBytes: MAX_ATTACHMENT_BYTES, expiresAt: "2026-11-30T00:00:00.000Z" };
    expect(AttachmentUploadOpen.parse(open)).toEqual(open);
    expect(AttachmentUploadOpen.parse({ ...open, chunkBytes: ATTACHMENT_CHUNK_BYTES }).chunkBytes).toBe(ATTACHMENT_CHUNK_BYTES);
    for (const patch of [{ chunkBytes: 0 }, { chunkBytes: ATTACHMENT_CHUNK_BYTES + 1 }, { uploadId: "upload" }, { maxBytes: MAX_ATTACHMENT_BYTES + 1 }, { expiresAt: "tomorrow" }]) {
      expect(AttachmentUploadOpen.safeParse({ ...open, ...patch }).success).toBe(false);
    }
  });
  it("writes only non-empty standard base64 at safe offsets", () => {
    const write = { uploadId, offset: 0, bytes: "YWJj" };
    expect(AttachmentUploadWrite.parse(write)).toEqual(write);
    for (const bytes of ["", "abc", "YWJj\n", "!!!!", "A".repeat(4 * Math.ceil(ATTACHMENT_CHUNK_BYTES / 3) + 4)]) expect(AttachmentUploadWrite.safeParse({ ...write, bytes }).success).toBe(false);
    for (const offset of [-1, 0.5, Number.MAX_SAFE_INTEGER + 1]) expect(AttachmentUploadWrite.safeParse({ ...write, offset }).success).toBe(false);
    expect(AttachmentUploadAck.parse({ uploadId, receivedBytes: 3 })).toEqual({ uploadId, receivedBytes: 3 });
  });
  it("commits against a digest and answers with the attachment", () => {
    expect(AttachmentUploadCommit.parse({ uploadId, sha256 })).toEqual({ uploadId, sha256 });
    for (const commit of [{ uploadId }, { uploadId, sha256: "abc" }]) expect(AttachmentUploadCommit.safeParse(commit).success).toBe(false);
    const attachment = { id: uploadId, hostId: "host", name: "report.pdf", size: 3, contentType: "application/pdf", sha256 };
    expect(AttachmentUploadCommitted.parse({ attachment })).toEqual({ attachment });
    expect(AttachmentUploadCancel.parse({ uploadId })).toEqual({ uploadId });
    expect(AttachmentUploadCancel.safeParse({ uploadId, transferId: uploadId }).success).toBe(false);
  });
  it("lets chat.send and room.post claim up to the per-message limit of uploads", () => {
    const ids = Array.from({ length: MAX_UPLOAD_FILES_PER_MESSAGE }, () => uploadId);
    expect(methods["chat.send"].params.parse({ botId: "b", text: "hi", attachmentIds: ids })).toEqual({ botId: "b", text: "hi", files: [], attachmentIds: ids });
    expect(methods["room.post"].params.parse({ text: "hi", attachmentIds: ids })).toEqual({ roomId: TEAM_ROOM_ID, text: "hi", attachmentIds: ids });
    for (const attachmentIds of [[...ids, uploadId], ["upload"]]) {
      expect(methods["chat.send"].params.safeParse({ botId: "b", text: "hi", attachmentIds }).success).toBe(false);
      expect(methods["room.post"].params.safeParse({ text: "hi", attachmentIds }).success).toBe(false);
    }
  });
});
