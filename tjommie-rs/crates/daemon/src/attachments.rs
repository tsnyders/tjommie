//! `attachments.ts` and `attachment-handlers.ts`: files shared in chat, copied once into `shared-files\attachments` and
//! served in 256 KiB chunks. A file is reachable only through a message that links it on this host, never by path.
//! A transfer handle belongs to one connection and one principal: `device:<id>` for a paired device, which is
//! re-checked against revocation on every call, or `local:<connection>` for this PC.
//!
//! The methods run on the blocking pool, so this is plain synchronous file I/O. A read uses its own handle to the
//! leased file, so a second read is refused at once and a close stops a long content check between chunks.
//!
//! Uploads (`attachments.upload*`) come the other way, from a paired device or this PC, in order, into
//! `<id>.upload.part`. The upload belongs to its connection and principal like a transfer, and ends with its connection,
//! after five idle minutes, on a cancel, or when its device is revoked. A commit checks the length and SHA-256, renames
//! the file to `<id>.bin` and records it, but no message links it yet, so nothing serves it. It waits 30 minutes, in
//! memory, for a `chat.send` from the same principal to claim it ([`Attachments::claim_uploads_in`]); a restart or the
//! sweep deletes it otherwise. Nothing about uploads is stored beyond the existing tables, so the schema is unchanged.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata, OpenOptions};
use std::future::ready;
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::FileExt;
#[cfg(windows)]
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use protocol::ErrorCode;
use protocol::attachments::{
    ATTACHMENT_CHUNK_BYTES, AttachmentChunk, AttachmentInfo, AttachmentOpen, AttachmentRead,
    AttachmentRef, AttachmentUploadAck, AttachmentUploadBegin, AttachmentUploadCancel,
    AttachmentUploadCommit, AttachmentUploadCommitted, AttachmentUploadOpen, AttachmentUploadWrite,
    MAX_ATTACHMENT_BYTES, MAX_UPLOAD_FILES_PER_MESSAGE, MAX_UPLOAD_MESSAGE_BYTES, TransferId,
    UPLOAD_CHUNK_BYTES,
};
use protocol::wire::{Empty, method};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use unicode_normalization::UnicodeNormalization;

use crate::context::Db;
use crate::fsid;
use crate::ids::{new_id, now_iso};
use crate::server::{Handlers, Principal, RequestContext, RpcError};

const LEASE: Duration = Duration::from_secs(5 * 60);
const CHUNK: u64 = ATTACHMENT_CHUNK_BYTES as u64;
const MAX_LEASES: usize = 16;
const LEASES_PER_OWNER: usize = 2;
const STALE_PART: Duration = Duration::from_secs(24 * 60 * 60);
/// An upload's idle time, and how long a committed upload waits for a message to claim it.
const UPLOAD_IDLE: Duration = LEASE;
const UPLOAD_CLAIM: Duration = Duration::from_secs(30 * 60);
const MAX_UPLOADS: usize = 16;
const UPLOADS_PER_OWNER: usize = MAX_UPLOAD_FILES_PER_MESSAGE;
/// Uploads in flight and committed ones still waiting for their message, together, per owner.
const HELD_PER_OWNER: usize = 4 * MAX_UPLOAD_FILES_PER_MESSAGE;
/// The longest upload name, in UTF-16 units: the inbox may put a 20-character collision prefix in front of it.
const UPLOAD_NAME_UNITS: usize = 180;
const SAMPLE_BYTES: usize = 8192;
const SWEEP_EVERY: Duration = Duration::from_secs(60);
const GIB: u64 = 1024 * 1024 * 1024;

fn error(code: ErrorCode, message: &str) -> RpcError {
    RpcError::new(code, message)
}

fn database(_: rusqlite::Error) -> RpcError {
    error(
        ErrorCode::Internal,
        "The shared file records could not be read.",
    )
}

/// The size, write time and creation time a handle reports. They say whether the open file changed; they can't say
/// which file a path names, which is `fsid`'s job (`sameFile` in Node also compares the device and inode).
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    a.len() == b.len()
        && a.modified().ok() == b.modified().ok()
        && a.created().ok() == b.created().ok()
}

/// The snapshot open as `input` is unmodified since `initial` and is still the file at `source`. An identity that
/// can't be read refuses.
fn unchanged(initial: &Metadata, input: &File, source: &Path) -> bool {
    input.metadata().is_ok_and(|now| same_file(initial, &now))
        && fsid::is_open_file(input, source).unwrap_or(false)
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink())
}

/// A plain directory: not a link or junction.
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
}

/// Node's `path.win32.basename`: the last part after `/` or `\`, without a drive prefix.
fn basename(name: &str) -> &str {
    let trimmed = name.trim_end_matches(['/', '\\']);
    let last = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    match last.as_bytes() {
        [drive, b':', ..] if drive.is_ascii_alphabetic() && last == trimmed => &last[2..],
        _ => last,
    }
}

pub(crate) fn storage_name_ok(id: &str, storage: &str) -> bool {
    let valid = storage.len() == 40
        && storage.ends_with(".bin")
        && storage[..36]
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f' | b'-'));
    valid && storage == format!("{id}.bin")
}

/// `attachmentContentType`: by content signature only, so a file can't claim an active type by its name.
pub fn attachment_content_type(name: &str, data: &[u8]) -> &'static str {
    let starts = |prefix: &[u8]| data.starts_with(prefix);
    let at = |range: std::ops::Range<usize>, value: &[u8]| {
        data.get(range).is_some_and(|bytes| bytes == value)
    };
    let lower = name.to_ascii_lowercase();
    if starts(&[137, 80, 78, 71, 13, 10, 26, 10]) {
        "image/png"
    } else if starts(&[255, 216, 255]) {
        "image/jpeg"
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        "image/gif"
    } else if starts(b"RIFF") && at(8..12, b"WEBP") {
        "image/webp"
    } else if starts(b"RIFF") && at(8..12, b"WAVE") {
        "audio/wav"
    } else if starts(b"%PDF-") {
        "application/pdf"
    } else if starts(b"ID3")
        || (data.first() == Some(&255)
            && data
                .get(1)
                .is_some_and(|byte| [251, 243, 242].contains(byte)))
    {
        "audio/mpeg"
    } else if at(4..8, b"ftyp") {
        if lower.ends_with(".m4a") {
            "audio/mp4"
        } else {
            "video/mp4"
        }
    } else if starts(&[26, 69, 223, 163]) && data.windows(4).any(|window| window == b"webm") {
        "video/webm"
    } else if (lower.ends_with(".md") || lower.ends_with(".markdown"))
        && !data.contains(&0)
        // A streaming decode: a character cut off at the end of the sample is fine.
        && std::str::from_utf8(data).map_or_else(|error| error.error_len().is_none(), |_| true)
    {
        "text/markdown"
    } else {
        "application/octet-stream"
    }
}

/// The name an uploaded file may have, NFC-normalized, or `None`. It must be safe as one NTFS file name in a bot's
/// inbox, so it can't be empty, longer than 180 UTF-16 units, or contain a path separator, drive or stream colon, an
/// NTFS-illegal character (`< > : " | ? *`) or a control character. It can't end in a dot or space (which also rules
/// out `.` and `..`), and it can't be a reserved device name, with or without an extension (`CON`, `nul.txt`,
/// `COM1.tar.gz`, `LPT¹`).
pub fn upload_name(name: &str) -> Option<String> {
    let name: String = name.nfc().collect();
    let units = name.encode_utf16().count();
    let illegal = |c: char| {
        c.is_control() || matches!(c, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*')
    };
    if units == 0 || units > UPLOAD_NAME_UNITS || name.chars().any(illegal) {
        return None;
    }
    if name.ends_with(['.', ' ']) {
        return None;
    }
    // Windows reads `CON.txt` and `CON .txt` as the device too: compare the part before the first dot.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix).is_some_and(|rest| {
            matches!(
                rest,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    };
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numbered("COM")
        || numbered("LPT");
    (!reserved).then_some(name)
}

/// What uploads may hold on disk. [`UploadLimits::default`] is the daemon's; tests lower them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UploadLimits {
    /// Upload bytes in flight (as declared) and committed but not yet sent, across every device.
    pub quota_bytes: u64,
    /// The same, for one owner, so no device can hold the whole quota.
    pub owner_bytes: u64,
    /// One message's uploads, together.
    pub message_bytes: u64,
    /// Free space the volume must keep after an upload's bytes.
    pub free_space_headroom: u64,
}

impl Default for UploadLimits {
    fn default() -> Self {
        UploadLimits {
            quota_bytes: GIB,
            owner_bytes: 2 * MAX_UPLOAD_MESSAGE_BYTES,
            message_bytes: MAX_UPLOAD_MESSAGE_BYTES,
            free_space_headroom: GIB,
        }
    }
}

/// Reads at `offset` without needing the file's cursor.
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    #[cfg(windows)]
    {
        file.seek_read(buffer, offset)
    }
    #[cfg(unix)]
    {
        file.read_at(buffer, offset)
    }
}

/// The bytes free to this user on the volume holding `directory`.
#[cfg(windows)]
pub(crate) fn free_bytes(directory: &Path) -> Option<u64> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::core::PCWSTR;
    let wide: Vec<u16> = directory
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain([0])
        .collect();
    let mut free = 0u64;
    // SAFETY: a NUL-terminated path and one output integer, both alive for the call.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None) }
        .ok()
        .map(|()| free)
}

/// The bytes free to this user on the volume holding `directory`: the blocks an unprivileged user may still take.
#[cfg(unix)]
pub(crate) fn free_bytes(directory: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt as _;
    let path = std::ffi::CString::new(directory.as_os_str().as_bytes()).ok()?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: a NUL-terminated path and one output struct, both alive for the call.
    if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: `statvfs` succeeded, so it filled the struct.
    let stats = unsafe { stats.assume_init() };
    // `f_bavail` is 32 bits on macOS and 64 on Linux, so the conversion is a no-op on one of them.
    #[allow(clippy::useless_conversion)]
    let (blocks, size) = (u64::from(stats.f_bavail), u64::from(stats.f_frsize));
    Some(blocks.saturating_mul(size))
}

/// The volume keeps `headroom` free after `bytes` more. One that can't say counts as full.
fn has_room(directory: &Path, bytes: u64, headroom: u64) -> bool {
    free_bytes(directory).is_some_and(|free| free >= bytes.saturating_add(headroom))
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    fs::remove_file(path).or_else(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            Ok(())
        } else {
            Err(error)
        }
    })
}

/// The id in an upload's partial file name, `<id>.upload.part`.
fn upload_part_id(name: &str) -> Option<&str> {
    let id = name.strip_suffix(".upload.part")?;
    (id.len() == 36
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f' | b'-')))
    .then_some(id)
}

/// `expiresAt`: now plus `duration`, as the protocol's ISO time.
fn expires_at(duration: Duration) -> String {
    jiff::Timestamp::try_from(SystemTime::now() + duration)
        .unwrap_or_else(|_| jiff::Timestamp::now())
        .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// What a legacy backfill found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Backfill {
    pub registered: u32,
    pub unavailable: u32,
}

struct Row {
    id: String,
    host_id: String,
    storage_name: String,
    original_name: String,
    byte_length: i64,
    content_type: String,
    sha256: String,
}

fn read_row(row: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok(Row {
        id: row.get("id")?,
        host_id: row.get("host_id")?,
        storage_name: row.get("storage_name")?,
        original_name: row.get("original_name")?,
        byte_length: row.get("byte_length")?,
        content_type: row.get("content_type")?,
        sha256: row.get("sha256")?,
    })
}

struct LeaseState {
    file: Option<File>,
    stats: Option<Metadata>,
    reading: bool,
    verified: bool,
    expires: Instant,
}

struct Lease {
    id: String,
    connection_id: String,
    owner: String,
    signal: tokio_util::sync::CancellationToken,
    reference: AttachmentRef,
    info: AttachmentInfo,
    closed: AtomicBool,
    state: Mutex<LeaseState>,
}

impl Lease {
    fn state(&self) -> MutexGuard<'_, LeaseState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// Idle, closed, or its connection ended: it no longer holds capacity.
    fn finished(&self, now: Instant) -> bool {
        self.is_closed() || self.signal.is_cancelled() || now >= self.state().expires
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.state().file = None;
    }
}

struct UploadState {
    file: Option<File>,
    received: u64,
    hash: Sha256,
    /// The first bytes, for [`attachment_content_type`].
    sample: Vec<u8>,
    expires: Instant,
    closed: bool,
}

/// An upload in flight.
///
/// The database lock owns every change to which uploads exist (the uploads map), which committed uploads wait (the
/// pending map) and their records: begin, the publishing half of a commit, cancel, a message's claim, cleanup and the
/// sweep all hold it, so none of them interleave. A write takes it only to authorize; then it holds just the upload's
/// state. Lock order: the database, then the uploads map, then the pending map, then an upload's state. Nothing takes
/// the database while holding an upload's state.
struct Upload {
    id: String,
    connection_id: String,
    owner: String,
    signal: CancellationToken,
    /// Cancelled when the upload ends. A child of `signal`, so a closed connection cancels it too.
    done: CancellationToken,
    name: String,
    byte_length: u64,
    sha256: Option<String>,
    part: PathBuf,
    state: Mutex<UploadState>,
}

impl Upload {
    fn state(&self) -> MutexGuard<'_, UploadState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Closed, idle too long, or its connection ended.
    fn finished(&self, now: Instant) -> bool {
        let state = self.state();
        state.closed || self.signal.is_cancelled() || now >= state.expires
    }

    /// Closes the upload and deletes its partial file. A file that can't go now is a stray part, which the next sweep
    /// or start deletes.
    fn discard(&self) {
        Self::close(&mut self.state());
        self.done.cancel();
        let _ = remove_if_present(&self.part);
    }

    /// Closes the upload under its state's lock, so no write slips in after a failure.
    fn close(state: &mut UploadState) {
        state.closed = true;
        state.file = None;
    }
}

/// A committed upload waiting for its message.
#[derive(Debug, Clone)]
struct Pending {
    owner: String,
    size: u64,
    expires: Instant,
}

/// An upload a message is taking: the stored copy and the name it was uploaded with.
#[derive(Debug, Clone)]
pub struct ClaimedUpload {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
}

/// Uploads one message is taking. [`UploadClaim::finish`] once the message links them; dropped before that, they go
/// back to waiting, so the sender can try again.
pub struct UploadClaim<'a> {
    store: &'a Attachments,
    taken: Vec<(String, Pending)>,
    pub files: Vec<ClaimedUpload>,
}

impl UploadClaim<'_> {
    pub fn finish(mut self) {
        self.taken.clear();
    }
}

impl Drop for UploadClaim<'_> {
    fn drop(&mut self) {
        if !self.taken.is_empty() {
            self.store.pending().extend(self.taken.drain(..));
        }
    }
}

fn owner_of(context: &RequestContext) -> String {
    match &context.principal {
        Principal::Device { device_id } => format!("device:{device_id}"),
        Principal::Local => format!("local:{}", context.connection_id),
    }
}

fn closed_transfer() -> RpcError {
    error(ErrorCode::Forbidden, "This file transfer was closed.")
}

/// The database for one operation: the caller's connection when it already holds the lock (the team's code runs inside
/// the runner's locks, and locking again here would deadlock), else this store's own, locked.
enum Handle<'a> {
    Given(&'a Connection),
    Own(MutexGuard<'a, Connection>),
}

impl std::ops::Deref for Handle<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        match self {
            Handle::Given(db) => db,
            Handle::Own(guard) => guard,
        }
    }
}

pub struct Attachments {
    db: Db,
    host_id: String,
    staging: PathBuf,
    root: PathBuf,
    leases: Mutex<HashMap<String, Arc<Lease>>>,
    uploads: Mutex<HashMap<String, Arc<Upload>>>,
    pending: Mutex<HashMap<String, Pending>>,
    limits: Mutex<UploadLimits>,
    closed: AtomicBool,
}

impl Attachments {
    /// `root\shared-files` must already be a plain folder (the daemon makes it at start).
    pub fn new(db: Db, data_root: &Path, host_id: &str) -> Result<Attachments, RpcError> {
        let unavailable = || {
            error(
                ErrorCode::Unavailable,
                "The protected shared-files folder is unavailable.",
            )
        };
        if host_id.is_empty() {
            return Err(error(
                ErrorCode::Internal,
                "Attachments need a host identity.",
            ));
        }
        let staging =
            std::path::absolute(data_root.join("shared-files")).map_err(|_| unavailable())?;
        if !is_real_dir(&staging) {
            return Err(unavailable());
        }
        let staging = fs::canonicalize(&staging).map_err(|_| unavailable())?;
        let root = staging.join("attachments");
        if !root.exists() {
            fs::create_dir(&root).map_err(|_| unavailable())?;
        }
        let attachments = Attachments {
            db,
            host_id: host_id.to_owned(),
            staging,
            root,
            leases: Mutex::default(),
            uploads: Mutex::default(),
            pending: Mutex::default(),
            limits: Mutex::default(),
            closed: AtomicBool::new(false),
        };
        attachments.check_root()?;
        Ok(attachments)
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn handle<'a>(&'a self, given: Option<&'a Connection>) -> Handle<'a> {
        match given {
            Some(db) => Handle::Given(db),
            None => Handle::Own(self.db()),
        }
    }
    fn leases(&self) -> MutexGuard<'_, HashMap<String, Arc<Lease>>> {
        self.leases.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn uploads(&self) -> MutexGuard<'_, HashMap<String, Arc<Upload>>> {
        self.uploads.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn pending(&self) -> MutexGuard<'_, HashMap<String, Pending>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn limits(&self) -> UploadLimits {
        *self.limits.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Replaces the upload limits; uploads already in flight keep going under the new ones.
    pub fn set_upload_limits(&self, limits: UploadLimits) {
        *self.limits.lock().unwrap_or_else(PoisonError::into_inner) = limits;
    }

    fn check_root(&self) -> Result<(), RpcError> {
        let intact = is_real_dir(&self.root)
            && is_real_dir(&self.staging)
            && fs::canonicalize(&self.root).is_ok_and(|real| real == self.root);
        if intact {
            Ok(())
        } else {
            Err(error(
                ErrorCode::Unavailable,
                "Shared files are unavailable.",
            ))
        }
    }

    /// `#safeFile`: the real path of a plain file inside `base`, reached without any link or junction on the way.
    fn safe_file(base: &Path, candidate: &Path) -> Option<PathBuf> {
        let file = std::path::absolute(candidate).ok()?;
        let canonical = fs::canonicalize(&file).ok()?;
        let base = fs::canonicalize(base).ok()?;
        if canonical == base || !canonical.starts_with(&base) {
            return None;
        }
        if file.ancestors().any(is_link) {
            return None;
        }
        fs::symlink_metadata(&file)
            .ok()?
            .is_file()
            .then_some(canonical)
    }

    /// A file directly inside a `share-*` folder of the staging area.
    fn snapshot_path(&self, candidate: &Path) -> Option<PathBuf> {
        let file = Self::safe_file(&self.staging, candidate)?;
        let folder = file.parent()?;
        let shared = folder.parent() == Some(self.staging.as_path())
            && folder
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("share-"));
        shared.then_some(file)
    }

    /// A staged snapshot, or a file directly in a bot's inbox (deliveries from before attachments existed).
    fn legacy_path(&self, candidate: &Path) -> Option<PathBuf> {
        if let Some(staged) = self.snapshot_path(candidate) {
            return Some(staged);
        }
        let homes: Vec<String> = {
            let db = self.db();
            let mut statement = db.prepare("SELECT home_folder FROM bots").ok()?;
            statement
                .query_map([], |row| row.get(0))
                .ok()?
                .filter_map(Result::ok)
                .collect()
        };
        homes.into_iter().find_map(|home| {
            let inbox = std::path::absolute(Path::new(&home).join("inbox")).ok()?;
            let file = Self::safe_file(&inbox, candidate)?;
            (file.parent() == Some(fs::canonicalize(&inbox).ok()?.as_path())).then_some(file)
        })
    }

    pub fn register_snapshot(&self, path: &Path, name: &str) -> Result<AttachmentInfo, RpcError> {
        self.register_snapshot_with(None, path, name)
    }

    /// [`Attachments::register_snapshot`] for a caller that holds the database lock already, and passes its connection.
    pub fn register_snapshot_in(
        &self,
        db: &Connection,
        path: &Path,
        name: &str,
    ) -> Result<AttachmentInfo, RpcError> {
        self.register_snapshot_with(Some(db), path, name)
    }

    fn register_snapshot_with(
        &self,
        db: Option<&Connection>,
        path: &Path,
        name: &str,
    ) -> Result<AttachmentInfo, RpcError> {
        self.check_root()?;
        let safe = self.snapshot_path(path).ok_or_else(|| {
            error(
                ErrorCode::BadParams,
                "Only a protected shared snapshot can be registered.",
            )
        })?;
        self.copy(db, &safe, name)
    }

    fn copy(
        &self,
        given: Option<&Connection>,
        source: &Path,
        name: &str,
    ) -> Result<AttachmentInfo, RpcError> {
        let id = new_id();
        let storage = format!("{id}.bin");
        let destination = self.root.join(&storage);
        let temporary = self.root.join(format!("{storage}.part"));
        let mut input = File::open(source).map_err(|_| {
            error(
                ErrorCode::Unavailable,
                "The shared snapshot could not be opened.",
            )
        })?;
        let published = || {
            error(
                ErrorCode::Unavailable,
                "The shared file could not be published.",
            )
        };
        let attempt = (|| -> Result<AttachmentInfo, RpcError> {
            let initial = input.metadata().map_err(|_| published())?;
            let still = |input: &File| -> bool {
                self.legacy_path(source).as_deref() == Some(source)
                    && unchanged(&initial, input, source)
            };
            if !initial.is_file() || initial.len() > MAX_ATTACHMENT_BYTES || !still(&input) {
                return Err(error(
                    ErrorCode::BadParams,
                    "The shared snapshot is invalid or too large.",
                ));
            }
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .map_err(|_| published())?;
            self.check_root()?;
            let (mut hash, mut buffer) = (Sha256::new(), vec![0u8; 64 * 1024]);
            let (mut size, mut sample) = (0u64, Vec::new());
            loop {
                let count = input.read(&mut buffer).map_err(|_| published())?;
                if count == 0 {
                    break;
                }
                if size == 0 {
                    sample = buffer[..count.min(8192)].to_vec();
                }
                size += count as u64;
                if size > MAX_ATTACHMENT_BYTES {
                    return Err(error(
                        ErrorCode::BadParams,
                        "The file exceeds the 200 MB sharing limit.",
                    ));
                }
                hash.update(&buffer[..count]);
                output
                    .write_all(&buffer[..count])
                    .map_err(|_| published())?;
            }
            if size != initial.len() || !still(&input) {
                return Err(error(
                    ErrorCode::Corrupt,
                    "The shared snapshot changed while being registered.",
                ));
            }
            output.sync_all().map_err(|_| published())?;
            drop(output);
            let info = AttachmentInfo {
                id: id.clone(),
                host_id: self.host_id.clone(),
                name: basename(name).to_owned(),
                size,
                content_type: attachment_content_type(name, &sample).to_owned(),
                sha256: format!("{:x}", hash.finalize()),
            };
            // `AttachmentInfo.parse`
            let shown = serde_json::to_value(&info).expect("attachment info serializes");
            protocol::validate("attachments.metadata", &shown).map_err(|_| {
                error(
                    ErrorCode::BadParams,
                    "The shared file's details are invalid.",
                )
            })?;
            fs::rename(&temporary, &destination).map_err(|_| published())?;
            self.handle(given)
                .execute(
                    "INSERT INTO attachments(id,host_id,storage_name,original_name,byte_length,content_type,sha256,created_at) VALUES(?,?,?,?,?,?,?,?)",
                    params![id, info.host_id, storage, info.name, info.size as i64, info.content_type, info.sha256, now_iso()],
                )
                .map_err(|_| published())?;
            Ok(info)
        })();
        attempt.map_err(|failure| {
            let gone = |path: &Path| {
                fs::remove_file(path).or_else(|error| {
                    if error.kind() == io::ErrorKind::NotFound {
                        Ok(())
                    } else {
                        Err(error)
                    }
                })
            };
            if gone(&temporary).and(gone(&destination)).is_err() {
                return error(
                    ErrorCode::Unavailable,
                    "The shared file could not be published; temporary cleanup will retry later.",
                );
            }
            failure
        })
    }

    pub fn link(&self, message_id: &str, index: u64, attachment_id: &str) -> Result<(), RpcError> {
        self.link_with(None, message_id, index, attachment_id)
    }

    /// [`Attachments::link`] for a caller that holds the database lock already, and passes its connection.
    pub fn link_in(
        &self,
        db: &Connection,
        message_id: &str,
        index: u64,
        attachment_id: &str,
    ) -> Result<(), RpcError> {
        self.link_with(Some(db), message_id, index, attachment_id)
    }

    fn link_with(
        &self,
        given: Option<&Connection>,
        message_id: &str,
        index: u64,
        attachment_id: &str,
    ) -> Result<(), RpcError> {
        // `AttachmentRef.parse`
        let bounded = |text: &str| (1..=128).contains(&text.encode_utf16().count());
        if !bounded(message_id) || !bounded(attachment_id) {
            return Err(error(ErrorCode::BadParams, "Invalid attachment reference."));
        }
        let db = self.handle(given);
        let known: Option<i64> = db
            .query_row(
                "SELECT 1 FROM attachments WHERE id=? AND host_id=?",
                [attachment_id, &self.host_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(database)?;
        if known.is_none() {
            return Err(error(
                ErrorCode::Unavailable,
                "This shared file is unavailable.",
            ));
        }
        db.execute(
            "INSERT INTO message_attachments(message_id,attachment_index,attachment_id) VALUES(?,?,?) ON CONFLICT(message_id,attachment_index) DO UPDATE SET attachment_id=excluded.attachment_id",
            params![message_id, index as i64, attachment_id],
        )
        .map(drop)
        .map_err(database)
    }

    fn backfill_message(&self, message_id: &str) -> Result<Backfill, RpcError> {
        let mut result = Backfill::default();
        let row: Option<(String, Option<String>)> = self
            .db()
            .query_row(
                "SELECT kind,data FROM messages WHERE id=?",
                [message_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(database)?;
        let Some((kind, Some(data))) = row else {
            return Ok(result);
        };
        let Ok(Value::Object(data)) = serde_json::from_str::<Value>(&data) else {
            return Ok(result);
        };
        let files: Vec<Value> = match (kind.as_str(), data.get("files")) {
            ("file", _) => vec![Value::Object(data.clone())],
            ("text", Some(Value::Array(files))) => files.clone(),
            _ => Vec::new(),
        };
        for (index, file) in files.iter().enumerate() {
            let (Some(path), Some(name)) = (
                file.get("path").and_then(Value::as_str),
                file.get("name").and_then(Value::as_str),
            ) else {
                continue;
            };
            let linked: Option<i64> = self
                .db()
                .query_row(
                    "SELECT 1 FROM message_attachments WHERE message_id=? AND attachment_index=?",
                    params![message_id, index as i64],
                    |row| row.get(0),
                )
                .optional()
                .map_err(database)?;
            if linked.is_some() {
                continue;
            }
            let Some(source) = self.legacy_path(Path::new(path)) else {
                result.unavailable += 1;
                continue;
            };
            let size = fs::metadata(&source)
                .map(|metadata| metadata.len())
                .unwrap_or(u64::MAX);
            let recorded = file.get("size").and_then(Value::as_u64);
            if size > MAX_ATTACHMENT_BYTES || (kind == "file" && recorded != Some(size)) {
                result.unavailable += 1;
                continue;
            }
            let info = match self.copy(None, &source, name) {
                Ok(info) => info,
                Err(failure)
                    if matches!(
                        failure.code,
                        ErrorCode::BadParams | ErrorCode::Corrupt | ErrorCode::Unavailable
                    ) =>
                {
                    result.unavailable += 1;
                    continue;
                }
                Err(failure) => return Err(failure),
            };
            self.link(message_id, index as u64, &info.id)?;
            result.registered += 1;
        }
        Ok(result)
    }

    /// Registers files that messages from before attachments point at, where they are still safe to adopt.
    pub fn backfill_legacy(&self) -> Result<Backfill, RpcError> {
        self.check_root()?;
        let messages: Vec<String> = {
            let db = self.db();
            let mut statement = db
                .prepare(
                    "SELECT id FROM messages WHERE kind IN ('file','text') AND data IS NOT NULL",
                )
                .map_err(database)?;
            statement
                .query_map([], |row| row.get(0))
                .map_err(database)?
                .filter_map(Result::ok)
                .collect()
        };
        let mut result = Backfill::default();
        for message in messages {
            let next = self.backfill_message(&message)?;
            result.registered += next.registered;
            result.unavailable += next.unavailable;
        }
        Ok(result)
    }

    /// `#context`: a live connection, and for a device, one that is still paired.
    fn authorize(&self, context: Option<&RequestContext>) -> Result<RequestContext, RpcError> {
        self.authorize_with(None, context)
    }

    /// [`Attachments::authorize`] on the caller's connection, when it holds the database lock already.
    fn authorize_with(
        &self,
        given: Option<&Connection>,
        context: Option<&RequestContext>,
    ) -> Result<RequestContext, RpcError> {
        let context = match context {
            Some(context)
                if !self.closed.load(Ordering::Acquire)
                    && !context.signal.is_cancelled()
                    && !context.connection_id.is_empty() =>
            {
                context
            }
            _ => {
                return Err(error(
                    ErrorCode::Forbidden,
                    "This file connection is no longer authorized.",
                ));
            }
        };
        if let Principal::Device { device_id } = &context.principal {
            let paired: Option<i64> = self
                .handle(given)
                .query_row(
                    "SELECT 1 FROM devices WHERE id=? AND revoked_at IS NULL",
                    [device_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(database)?;
            if paired.is_none() {
                return Err(error(
                    ErrorCode::Forbidden,
                    "This device is no longer authorized.",
                ));
            }
        }
        Ok(context.clone())
    }

    fn row(&self, reference: &AttachmentRef) -> Result<Row, RpcError> {
        let find = |joined: bool| -> Result<Option<Row>, RpcError> {
            let sql = if joined {
                "SELECT a.* FROM attachments a JOIN message_attachments m ON m.attachment_id=a.id JOIN messages msg ON msg.id=m.message_id WHERE m.message_id=? AND m.attachment_index=?"
            } else {
                "SELECT a.* FROM attachments a JOIN message_attachments m ON m.attachment_id=a.id WHERE m.message_id=? AND m.attachment_index=?"
            };
            self.db()
                .query_row(
                    sql,
                    params![reference.message_id, reference.attachment_index as i64],
                    read_row,
                )
                .optional()
                .map_err(database)
        };
        let row = match find(true)? {
            Some(row) => Some(row),
            None => {
                self.backfill_message(&reference.message_id)?;
                find(false)?
            }
        };
        match row {
            Some(row)
                if row.host_id == self.host_id
                    && reference
                        .attachment_id
                        .as_ref()
                        .is_none_or(|id| *id == row.id) =>
            {
                Ok(row)
            }
            _ => Err(error(
                ErrorCode::Unavailable,
                "This shared file is unavailable.",
            )),
        }
    }

    fn info(row: &Row) -> Result<AttachmentInfo, RpcError> {
        let corrupt = || error(ErrorCode::Corrupt, "The shared file record is invalid.");
        let info = AttachmentInfo {
            id: row.id.clone(),
            host_id: row.host_id.clone(),
            name: row.original_name.clone(),
            size: u64::try_from(row.byte_length).map_err(|_| corrupt())?,
            content_type: row.content_type.clone(),
            sha256: row.sha256.clone(),
        };
        let shown = serde_json::to_value(&info).expect("attachment info serializes");
        protocol::validate("attachments.metadata", &shown).map_err(|_| corrupt())?;
        Ok(info)
    }

    fn path(&self, row: &Row) -> Result<PathBuf, RpcError> {
        self.check_root()?;
        if !storage_name_ok(&row.id, &row.storage_name) {
            return Err(error(
                ErrorCode::Corrupt,
                "The shared file record is invalid.",
            ));
        }
        Self::safe_file(&self.root, &self.root.join(&row.storage_name))
            .ok_or_else(|| error(ErrorCode::Unavailable, "This shared file is unavailable."))
    }

    pub fn metadata(
        &self,
        reference: &AttachmentRef,
        context: Option<&RequestContext>,
    ) -> Result<AttachmentInfo, RpcError> {
        self.authorize(context)?;
        let row = self.row(reference)?;
        let info = Self::info(&row)?;
        let size = fs::metadata(self.path(&row)?)
            .map(|metadata| metadata.len())
            .ok();
        if size != Some(info.size) {
            return Err(error(ErrorCode::Corrupt, "The shared file changed."));
        }
        Ok(info)
    }

    pub fn open(
        &self,
        reference: &AttachmentRef,
        context: Option<&RequestContext>,
    ) -> Result<AttachmentOpen, RpcError> {
        let context = self.authorize(context)?;
        let info = self.metadata(reference, Some(&context))?;
        let row = self.row(reference)?;
        let file = File::open(self.path(&row)?).map_err(|_| {
            error(
                ErrorCode::Unavailable,
                "This shared file could not be opened.",
            )
        })?;
        let initial = file.metadata().map_err(|_| {
            error(
                ErrorCode::Unavailable,
                "This shared file could not be opened.",
            )
        })?;
        if initial.len() != info.size {
            return Err(error(ErrorCode::Corrupt, "The shared file changed."));
        }
        self.authorize(Some(&context))?;
        if self.row(reference)?.id != info.id {
            return Err(error(
                ErrorCode::Unavailable,
                "This shared file is no longer available.",
            ));
        }
        let owner = owner_of(&context);
        let now = Instant::now();
        let mut leases = self.leases();
        leases.retain(|_, lease| !lease.finished(now));
        if leases.len() >= MAX_LEASES
            || leases.values().filter(|lease| lease.owner == owner).count() >= LEASES_PER_OWNER
        {
            return Err(error(
                ErrorCode::Busy,
                "Two file transfers are already active. Close one and try again.",
            ));
        }
        let id = new_id();
        leases.insert(
            id.clone(),
            Arc::new(Lease {
                id: id.clone(),
                connection_id: context.connection_id.clone(),
                owner,
                signal: context.signal.clone(),
                reference: reference.clone(),
                info: info.clone(),
                closed: AtomicBool::new(false),
                state: Mutex::new(LeaseState {
                    file: Some(file),
                    stats: Some(initial),
                    reading: false,
                    verified: false,
                    expires: now + LEASE,
                }),
            }),
        );
        Ok(AttachmentOpen {
            transfer_id: id,
            attachment: info,
            chunk_bytes: ATTACHMENT_CHUNK_BYTES,
            expires_at: expires_at(LEASE),
        })
    }

    /// The caller's own lease, or `forbidden`.
    fn lease(
        &self,
        transfer_id: &str,
        context: &RequestContext,
    ) -> Result<Option<Arc<Lease>>, RpcError> {
        let Some(lease) = self.leases().get(transfer_id).cloned() else {
            return Ok(None);
        };
        if lease.connection_id != context.connection_id || lease.owner != owner_of(context) {
            return Err(error(
                ErrorCode::Forbidden,
                "This file transfer is not authorized.",
            ));
        }
        Ok(Some(lease))
    }

    fn close_lease(&self, lease: &Lease) {
        lease.close();
        self.leases().remove(&lease.id);
    }

    pub fn read(
        &self,
        input: &AttachmentRead,
        context: Option<&RequestContext>,
    ) -> Result<AttachmentChunk, RpcError> {
        let context = self.authorize(context)?;
        let not_authorized = || {
            error(
                ErrorCode::Forbidden,
                "This file transfer is not authorized.",
            )
        };
        let lease = self
            .lease(&input.transfer_id, &context)?
            .ok_or_else(not_authorized)?;
        if lease.is_closed() {
            return Err(not_authorized());
        }
        if Instant::now() >= lease.state().expires {
            self.close_lease(&lease);
            return Err(error(
                ErrorCode::Expired,
                "This file transfer expired. Open it again.",
            ));
        }
        let size = lease.info.size;
        if input.offset > size || input.length < 1 || u64::from(input.length) > CHUNK {
            return Err(error(ErrorCode::BadParams, "Invalid file byte range."));
        }
        let busy = || error(ErrorCode::Busy, "A file read is already in progress.");
        {
            let state = lease.state();
            if state.reading || state.file.is_none() || state.stats.is_none() {
                return Err(busy());
            }
        }
        if self.row(&lease.reference)?.id != lease.info.id {
            return Err(error(
                ErrorCode::Unavailable,
                "This shared file is no longer available.",
            ));
        }
        let (file, stats, verified) = {
            let mut state = lease.state();
            let (Some(file), Some(stats)) = (state.file.as_ref(), state.stats.clone()) else {
                return Err(busy());
            };
            if state.reading {
                return Err(busy());
            }
            let file = file
                .try_clone()
                .map_err(|_| error(ErrorCode::Unavailable, "The shared file could not be read."))?;
            state.reading = true;
            (file, stats, state.verified)
        };
        let result = self.read_leased(&lease, &context, &file, &stats, verified, input);
        lease.state().reading = false;
        result.inspect_err(|_| self.close_lease(&lease))
    }

    fn read_leased(
        &self,
        lease: &Lease,
        context: &RequestContext,
        file: &File,
        stats: &Metadata,
        verified: bool,
        input: &AttachmentRead,
    ) -> Result<AttachmentChunk, RpcError> {
        let changed = || error(ErrorCode::Corrupt, "The shared file changed.");
        let incomplete = || error(ErrorCode::Corrupt, "The shared file is incomplete.");
        let unreadable = |_| error(ErrorCode::Unavailable, "The shared file could not be read.");
        if !file.metadata().is_ok_and(|now| same_file(stats, &now)) {
            return Err(changed());
        }
        if !verified {
            // Check the whole content before releasing any byte; a close or a lost connection stops it between chunks.
            let (mut hash, mut buffer) = (Sha256::new(), vec![0u8; 64 * 1024]);
            let mut at = 0u64;
            while at < lease.info.size {
                self.authorize(Some(context))?;
                if lease.is_closed() {
                    return Err(closed_transfer());
                }
                let want = buffer.len().min((lease.info.size - at) as usize);
                let count = read_at(file, &mut buffer[..want], at).map_err(unreadable)?;
                if count == 0 {
                    return Err(incomplete());
                }
                hash.update(&buffer[..count]);
                at += count as u64;
            }
            if lease.is_closed() {
                return Err(closed_transfer());
            }
            let intact = file.metadata().is_ok_and(|now| same_file(stats, &now))
                && format!("{:x}", hash.finalize()) == lease.info.sha256;
            if !intact {
                return Err(error(
                    ErrorCode::Corrupt,
                    "The shared file failed its content check.",
                ));
            }
            lease.state().verified = true;
        }
        let mut bytes =
            vec![0u8; u64::from(input.length).min(lease.info.size - input.offset) as usize];
        let mut count = 0;
        while count < bytes.len() {
            if lease.is_closed() {
                return Err(closed_transfer());
            }
            let read = read_at(file, &mut bytes[count..], input.offset + count as u64)
                .map_err(unreadable)?;
            if read == 0 {
                return Err(incomplete());
            }
            count += read;
        }
        self.authorize(Some(context))?;
        if lease.is_closed() {
            return Err(closed_transfer());
        }
        if !file.metadata().is_ok_and(|now| same_file(stats, &now))
            || self.row(&lease.reference).map(|row| row.id).ok().as_deref() != Some(&lease.info.id)
        {
            return Err(changed());
        }
        lease.state().expires = Instant::now() + LEASE;
        Ok(AttachmentChunk {
            transfer_id: lease.id.clone(),
            revision: lease.info.sha256.clone(),
            offset: input.offset,
            bytes: STANDARD.encode(&bytes),
            eof: input.offset + count as u64 == lease.info.size,
        })
    }

    pub fn close_transfer(
        &self,
        transfer_id: &str,
        context: Option<&RequestContext>,
    ) -> Result<(), RpcError> {
        let context = self.authorize(context)?;
        if let Some(lease) = self.lease(transfer_id, &context)? {
            self.close_lease(&lease);
        }
        Ok(())
    }

    /// Ends an upload: closes it, deletes its partial file and forgets it. Under the database lock.
    fn end(&self, upload: &Upload) {
        upload.discard();
        self.uploads().remove(&upload.id);
    }

    /// Ends uploads that are closed, idle or cut off, deleting their partial files.
    fn end_finished(uploads: &mut HashMap<String, Arc<Upload>>, now: Instant) {
        uploads.retain(|_, upload| {
            let finished = upload.finished(now);
            if finished {
                upload.discard();
            }
            !finished
        });
    }

    /// Deletes ended uploads and any `<id>.upload.part` no live upload owns. Under the database lock, so no begin is
    /// making a partial file meanwhile.
    fn remove_stray_uploads(&self, now: Instant) {
        let mut uploads = self.uploads();
        Self::end_finished(&mut uploads, now);
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stray = upload_part_id(&name).is_some_and(|id| !uploads.contains_key(id));
            let plain = fs::symlink_metadata(entry.path())
                .is_ok_and(|metadata| metadata.is_file() && !metadata.file_type().is_symlink());
            if stray && plain {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Deletes an upload's stored copy and record, under the caller's database lock. `true` once it is gone, or a
    /// message links it; `false` while its file can't be deleted (Windows keeps a file another process has open).
    fn remove_unlinked(&self, db: &Connection, id: &str) -> Result<bool, RpcError> {
        let linked: Option<i64> = db
            .query_row(
                "SELECT 1 FROM message_attachments WHERE attachment_id=?",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(database)?;
        if linked.is_some() {
            return Ok(true);
        }
        if remove_if_present(&self.root.join(format!("{id}.bin"))).is_err() {
            return Ok(false);
        }
        db.execute(
            "DELETE FROM attachments WHERE id=? AND NOT EXISTS(SELECT 1 FROM message_attachments m WHERE m.attachment_id=attachments.id)",
            [id],
        )
        .map_err(database)?;
        Ok(true)
    }

    /// Deletes waiting uploads, under the caller's database lock, and stops them waiting. One that can't go yet keeps
    /// waiting but expired, so no message can take it and the next sweep tries again. Every id is tried; the first
    /// error comes back after.
    fn remove_waiting(&self, db: &Connection, ids: &[String]) -> Result<(), RpcError> {
        let mut failure = None;
        for id in ids {
            let removed = self.remove_unlinked(db, id);
            let mut pending = self.pending();
            if matches!(removed, Ok(true)) {
                pending.remove(id);
            } else if let Some(held) = pending.get_mut(id) {
                held.expires = held.expires.min(Instant::now());
            }
            if let Err(error) = removed {
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }

    /// Ends the uploads of devices revoked since, and deletes what they committed, under the caller's database lock.
    /// Revoking closes a device's connections, which ends its uploads in flight at once; this frees the rest, and the
    /// device's share of the quota.
    fn purge_revoked(&self, db: &Connection) -> Result<(), RpcError> {
        let owners: HashSet<String> = {
            let uploads = self.uploads();
            let pending = self.pending();
            uploads
                .values()
                .map(|upload| upload.owner.clone())
                .chain(pending.values().map(|held| held.owner.clone()))
                .collect()
        };
        let mut revoked = HashSet::new();
        for owner in owners {
            let Some(device) = owner.strip_prefix("device:") else {
                continue;
            };
            let paired: Option<i64> = db
                .query_row(
                    "SELECT 1 FROM devices WHERE id=? AND revoked_at IS NULL",
                    [device],
                    |row| row.get(0),
                )
                .optional()
                .map_err(database)?;
            if paired.is_none() {
                revoked.insert(owner);
            }
        }
        if revoked.is_empty() {
            return Ok(());
        }
        let ended: Vec<Arc<Upload>> = self
            .uploads()
            .values()
            .filter(|upload| revoked.contains(&upload.owner))
            .cloned()
            .collect();
        for upload in ended {
            self.end(&upload);
        }
        let dropped: Vec<String> = self
            .pending()
            .iter()
            .filter(|(_, held)| revoked.contains(&held.owner))
            .map(|(id, _)| id.clone())
            .collect();
        self.remove_waiting(db, &dropped)
    }

    /// The caller's own upload, authorized under the caller's database lock. A connection that is no longer authorized
    /// (closed, or its device revoked) loses the upload it names at once, partial file and all.
    fn upload_in(
        &self,
        db: &Connection,
        upload_id: &str,
        context: Option<&RequestContext>,
    ) -> Result<Arc<Upload>, RpcError> {
        let upload = self.uploads().get(upload_id).cloned();
        let theirs = |upload: &Upload, context: &RequestContext| {
            upload.connection_id == context.connection_id && upload.owner == owner_of(context)
        };
        let context = match self.authorize_with(Some(db), context) {
            Ok(context) => context,
            Err(refused) => {
                if let (Some(upload), Some(context)) = (&upload, context)
                    && theirs(upload, context)
                {
                    self.end(upload);
                }
                return Err(refused);
            }
        };
        match upload {
            Some(upload) if theirs(&upload, &context) => Ok(upload),
            _ => Err(error(
                ErrorCode::Forbidden,
                "This upload is not authorized.",
            )),
        }
    }

    /// `attachments.uploadBegin`: checks the name, the size, the caller's share of uploads and the disk, then makes the
    /// partial file.
    pub fn upload_begin(
        &self,
        input: &AttachmentUploadBegin,
        context: Option<&RequestContext>,
    ) -> Result<AttachmentUploadOpen, RpcError> {
        let db = self.db();
        let context = self.authorize_with(Some(&db), context)?;
        self.check_root()?;
        let name = upload_name(&input.name).ok_or_else(|| {
            error(
                ErrorCode::BadParams,
                "This file name can't be used on the PC. Rename the file and try again.",
            )
        })?;
        if input.byte_length > MAX_ATTACHMENT_BYTES {
            return Err(error(
                ErrorCode::BadParams,
                "The file exceeds the 200 MB sharing limit.",
            ));
        }
        self.purge_revoked(&db)?;
        let limits = self.limits();
        let owner = owner_of(&context);
        let mut uploads = self.uploads();
        Self::end_finished(&mut uploads, Instant::now());
        // What this owner and everyone hold: uploads in flight as declared, and committed ones not yet sent.
        let (mut mine, mut owner_bytes, mut all_bytes) = (0, 0u64, 0u64);
        for upload in uploads.values() {
            all_bytes += upload.byte_length;
            if upload.owner == owner {
                mine += 1;
                owner_bytes += upload.byte_length;
            }
        }
        let mut held = mine;
        for waiting in self.pending().values() {
            all_bytes += waiting.size;
            if waiting.owner == owner {
                held += 1;
                owner_bytes += waiting.size;
            }
        }
        if uploads.len() >= MAX_UPLOADS || mine >= UPLOADS_PER_OWNER || held >= HELD_PER_OWNER {
            return Err(error(
                ErrorCode::Busy,
                "Too many files are uploading or waiting to be sent. Send or remove some and try again.",
            ));
        }
        if owner_bytes.saturating_add(input.byte_length) > limits.owner_bytes
            || all_bytes.saturating_add(input.byte_length) > limits.quota_bytes
        {
            return Err(error(
                ErrorCode::Busy,
                "Too many uploaded files are waiting to be sent. Send or remove some and try again.",
            ));
        }
        if !has_room(&self.root, input.byte_length, limits.free_space_headroom) {
            return Err(error(
                ErrorCode::Unavailable,
                "The PC is low on disk space.",
            ));
        }
        let id = new_id();
        let part = self.root.join(format!("{id}.upload.part"));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)
            .map_err(|_| error(ErrorCode::Unavailable, "The upload could not be started."))?;
        let upload = Arc::new(Upload {
            id: id.clone(),
            connection_id: context.connection_id.clone(),
            owner,
            signal: context.signal.clone(),
            done: context.signal.child_token(),
            name,
            byte_length: input.byte_length,
            sha256: input.sha256.clone(),
            part,
            state: Mutex::new(UploadState {
                file: Some(file),
                received: 0,
                hash: Sha256::new(),
                sample: Vec::new(),
                expires: Instant::now() + UPLOAD_IDLE,
                closed: false,
            }),
        });
        uploads.insert(id.clone(), upload.clone());
        drop(uploads);
        drop(db);
        // A closed connection deletes the partial file now, not at the next sweep.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                upload.done.cancelled().await;
                if upload.signal.is_cancelled() {
                    let _ = tokio::task::spawn_blocking(move || upload.discard()).await;
                }
            });
        }
        Ok(AttachmentUploadOpen {
            upload_id: id,
            chunk_bytes: UPLOAD_CHUNK_BYTES,
            max_bytes: input.byte_length,
            expires_at: expires_at(UPLOAD_IDLE),
        })
    }

    /// Ends `upload` after a refusal its state's lock already closed it for. Takes the database lock, so call it only
    /// after letting go of the state.
    fn end_refused(&self, upload: &Upload, refused: RpcError) -> RpcError {
        let _db = self.db();
        self.end(upload);
        refused
    }

    /// `attachments.uploadWrite`: the next bytes, exactly at the end of what arrived, at most `chunkBytes`.
    pub fn upload_write(
        &self,
        input: &AttachmentUploadWrite,
        context: Option<&RequestContext>,
    ) -> Result<AttachmentUploadAck, RpcError> {
        let upload = self.upload_in(&self.db(), &input.upload_id, context)?;
        let bytes = STANDARD
            .decode(&input.bytes)
            .map_err(|_| error(ErrorCode::BadParams, "The upload's bytes are not base64."))?;
        if bytes.is_empty() || bytes.len() > UPLOAD_CHUNK_BYTES as usize {
            return Err(error(
                ErrorCode::BadParams,
                "An upload chunk must hold between 1 byte and the chunk size the PC chose.",
            ));
        }
        let headroom = self.limits().free_space_headroom;
        let mut state = upload.state();
        if state.closed {
            return Err(error(ErrorCode::Forbidden, "This upload was closed."));
        }
        let now = Instant::now();
        if now >= state.expires {
            Upload::close(&mut state);
            drop(state);
            return Err(self.end_refused(
                &upload,
                error(ErrorCode::Expired, "This upload expired. Start it again."),
            ));
        }
        if input.offset != state.received {
            return Err(error(
                ErrorCode::BadParams,
                "Upload chunks must arrive in order, each at the end of the last.",
            ));
        }
        let size = bytes.len() as u64;
        if state.received + size > upload.byte_length {
            return Err(error(
                ErrorCode::BadParams,
                "The upload is longer than the size it began with.",
            ));
        }
        if !has_room(&self.root, size, headroom) {
            return Err(error(
                ErrorCode::Unavailable,
                "The PC is low on disk space.",
            ));
        }
        let written = state
            .file
            .as_mut()
            .is_some_and(|file| file.write_all(&bytes).is_ok());
        if !written {
            Upload::close(&mut state);
            drop(state);
            return Err(self.end_refused(
                &upload,
                error(
                    ErrorCode::Unavailable,
                    "The upload could not be saved. Start it again.",
                ),
            ));
        }
        let room = SAMPLE_BYTES.saturating_sub(state.sample.len());
        state
            .sample
            .extend_from_slice(&bytes[..room.min(bytes.len())]);
        state.hash.update(&bytes);
        state.received += size;
        state.expires = now + UPLOAD_IDLE;
        Ok(AttachmentUploadAck {
            upload_id: upload.id.clone(),
            received_bytes: state.received,
        })
    }

    /// `attachments.uploadCommit`: every byte arrived, in time, and matches the digest. The flush runs first, outside
    /// the database lock; then, under it, the file becomes `<id>.bin` with its record, unlinked, and waits for its
    /// message.
    pub fn upload_commit(
        &self,
        input: &AttachmentUploadCommit,
        context: Option<&RequestContext>,
    ) -> Result<AttachmentUploadCommitted, RpcError> {
        let upload = self.upload_in(&self.db(), &input.upload_id, context)?;
        let sha256 = {
            let mut state = upload.state();
            if state.closed {
                return Err(error(ErrorCode::Forbidden, "This upload was closed."));
            }
            let expired = Instant::now() >= state.expires;
            if !expired && state.received != upload.byte_length {
                return Err(error(ErrorCode::BadParams, "The upload is incomplete."));
            }
            let sha256 = format!("{:x}", state.hash.clone().finalize());
            let refused = if expired {
                Some(error(
                    ErrorCode::Expired,
                    "This upload expired. Start it again.",
                ))
            } else if sha256 != input.sha256
                || upload.sha256.as_ref().is_some_and(|said| *said != sha256)
            {
                Some(error(
                    ErrorCode::Corrupt,
                    "The uploaded file failed its content check. Upload it again.",
                ))
            } else if !state
                .file
                .as_ref()
                .is_some_and(|file| file.sync_all().is_ok())
            {
                Some(error(
                    ErrorCode::Unavailable,
                    "The uploaded file could not be saved.",
                ))
            } else {
                None
            };
            if let Some(refused) = refused {
                Upload::close(&mut state);
                drop(state);
                return Err(self.end_refused(&upload, refused));
            }
            sha256
        };
        let db = self.db();
        let published = self.publish_upload(&db, &upload, sha256, context);
        if published.is_err() {
            self.end(&upload);
        }
        published.map(|attachment| AttachmentUploadCommitted { attachment })
    }

    /// Under the database lock: checks the caller again (a device revoked during the flush loses the upload), renames
    /// the partial file to `<id>.bin`, records it and makes it wait for its message. On failure the caller ends the
    /// upload; no stored copy or record is left.
    fn publish_upload(
        &self,
        db: &Connection,
        upload: &Upload,
        sha256: String,
        context: Option<&RequestContext>,
    ) -> Result<AttachmentInfo, RpcError> {
        self.authorize_with(Some(db), context)?;
        let sample = {
            let mut state = upload.state();
            if state.closed {
                return Err(error(ErrorCode::Forbidden, "This upload was closed."));
            }
            // No more writes, and the handle closes before the rename.
            Upload::close(&mut state);
            std::mem::take(&mut state.sample)
        };
        let failed = || {
            error(
                ErrorCode::Unavailable,
                "The uploaded file could not be saved.",
            )
        };
        if !fs::metadata(&upload.part).is_ok_and(|metadata| metadata.len() == upload.byte_length) {
            return Err(error(ErrorCode::Corrupt, "The uploaded file changed."));
        }
        let info = AttachmentInfo {
            id: upload.id.clone(),
            host_id: self.host_id.clone(),
            name: upload.name.clone(),
            size: upload.byte_length,
            content_type: attachment_content_type(&upload.name, &sample).to_owned(),
            sha256,
        };
        let shown = serde_json::to_value(&info).expect("attachment info serializes");
        protocol::validate("attachments.metadata", &shown).map_err(|_| {
            error(
                ErrorCode::BadParams,
                "The uploaded file's details are invalid.",
            )
        })?;
        self.check_root()?;
        let storage = format!("{}.bin", upload.id);
        let destination = self.root.join(&storage);
        fs::rename(&upload.part, &destination).map_err(|_| failed())?;
        let recorded = db.execute(
            "INSERT INTO attachments(id,host_id,storage_name,original_name,byte_length,content_type,sha256,created_at) VALUES(?,?,?,?,?,?,?,?)",
            params![info.id, info.host_id, storage, info.name, info.size as i64, info.content_type, info.sha256, now_iso()],
        );
        if recorded.is_err() {
            let _ = remove_if_present(&destination);
            return Err(failed());
        }
        self.pending().insert(
            info.id.clone(),
            Pending {
                owner: upload.owner.clone(),
                size: info.size,
                expires: Instant::now() + UPLOAD_CLAIM,
            },
        );
        upload.done.cancel();
        self.uploads().remove(&upload.id);
        Ok(info)
    }

    /// `attachments.uploadCancel`: ends an upload in flight, or deletes a committed one no message has taken yet.
    /// Cancelling what is already gone is fine. Under the database lock, so a cancel and a commit of the same upload
    /// happen one after the other: a cancel that answers `{}` has always removed the file.
    pub fn upload_cancel(
        &self,
        input: &AttachmentUploadCancel,
        context: Option<&RequestContext>,
    ) -> Result<(), RpcError> {
        let db = self.db();
        let id = &input.upload_id;
        let in_flight = self.uploads().contains_key(id);
        if in_flight {
            let upload = self.upload_in(&db, id, context)?;
            self.end(&upload);
            return Ok(());
        }
        let context = self.authorize_with(Some(&db), context)?;
        let owner = owner_of(&context);
        let waiting = self.pending().get(id).map(|held| held.owner == owner);
        match waiting {
            Some(false) => Err(error(
                ErrorCode::Forbidden,
                "This upload is not authorized.",
            )),
            Some(true) => self.remove_waiting(&db, std::slice::from_ref(id)),
            None => Ok(()),
        }
    }

    /// The stored copy of a committed upload, if it is still whole and no message links it.
    fn stored_upload(&self, db: &Connection, id: &str) -> Result<Option<ClaimedUpload>, RpcError> {
        let linked: Option<i64> = db
            .query_row(
                "SELECT 1 FROM message_attachments WHERE attachment_id=?",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(database)?;
        let row = db
            .query_row(
                "SELECT * FROM attachments WHERE id=? AND host_id=?",
                [id, &self.host_id],
                read_row,
            )
            .optional()
            .map_err(database)?;
        let (None, Some(row)) = (linked, row) else {
            return Ok(None);
        };
        if !storage_name_ok(&row.id, &row.storage_name) {
            return Ok(None);
        }
        let Some(path) = Self::safe_file(&self.root, &self.root.join(&row.storage_name)) else {
            return Ok(None);
        };
        let intact = u64::try_from(row.byte_length)
            .is_ok_and(|size| fs::metadata(&path).is_ok_and(|stored| stored.len() == size));
        Ok(intact.then_some(ClaimedUpload {
            id: row.id,
            name: row.original_name,
            path,
        }))
    }

    /// Takes committed uploads for one message, under the caller's database lock: each must be this principal's,
    /// unexpired, not yet taken or linked, and stored whole, with no id twice and their sizes within one message's
    /// limit. Every id is checked before any is taken. One that can never be sent (its copy is gone or damaged) stops
    /// waiting and is deleted. The caller copies [`UploadClaim::files`] into the bot's inbox, links them to the message,
    /// then calls [`UploadClaim::finish`]; dropping the claim first, still under the lock, puts them back.
    pub fn claim_uploads_in<'a>(
        &'a self,
        db: &Connection,
        ids: &[String],
        context: Option<&RequestContext>,
    ) -> Result<UploadClaim<'a>, RpcError> {
        let context = self.authorize_with(Some(db), context)?;
        if ids.is_empty() || ids.len() > MAX_UPLOAD_FILES_PER_MESSAGE {
            return Err(error(
                ErrorCode::BadParams,
                "A message can carry at most 8 uploaded files.",
            ));
        }
        if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
            return Err(error(
                ErrorCode::BadParams,
                "The same uploaded file is attached twice.",
            ));
        }
        let gone = || {
            error(
                ErrorCode::Unavailable,
                "An uploaded file is no longer available. Upload it again.",
            )
        };
        let owner = owner_of(&context);
        let now = Instant::now();
        let mut total = 0u64;
        {
            let pending = self.pending();
            for id in ids {
                let held = pending.get(id).ok_or_else(gone)?;
                if held.owner != owner {
                    return Err(error(
                        ErrorCode::Forbidden,
                        "An uploaded file belongs to someone else.",
                    ));
                }
                if now >= held.expires {
                    return Err(error(
                        ErrorCode::Expired,
                        "An uploaded file waited too long to be sent. Upload it again.",
                    ));
                }
                total += held.size;
            }
        }
        if total > self.limits().message_bytes {
            return Err(error(
                ErrorCode::BadParams,
                "The files in one message must total at most 200 MB.",
            ));
        }
        self.check_root()?;
        let (mut files, mut broken) = (Vec::new(), Vec::new());
        for id in ids {
            match self.stored_upload(db, id)? {
                Some(file) => files.push(file),
                None => broken.push(id.clone()),
            }
        }
        if !broken.is_empty() {
            let _ = self.remove_waiting(db, &broken);
            return Err(gone());
        }
        let taken = {
            let mut pending = self.pending();
            ids.iter()
                .filter_map(|id| pending.remove(id).map(|held| (id.clone(), held)))
                .collect()
        };
        Ok(UploadClaim {
            store: self,
            taken,
            files,
        })
    }

    /// Ends idle or cut-off uploads, deletes stray partial files, frees what revoked devices held, and deletes committed
    /// uploads no message took in time. A file that can't be deleted yet is tried again on the next run. The daemon
    /// runs it every minute ([`Attachments::sweep_periodically`]).
    pub fn sweep_uploads(&self) -> Result<(), RpcError> {
        let db = self.db();
        let now = Instant::now();
        self.remove_stray_uploads(now);
        let revoked = self.purge_revoked(&db);
        let expired: Vec<String> = self
            .pending()
            .iter()
            .filter(|(_, held)| now >= held.expires)
            .map(|(id, _)| id.clone())
            .collect();
        let removed = self.remove_waiting(&db, &expired);
        revoked.and(removed)
    }

    /// Runs [`Attachments::sweep_uploads`] every minute until the store closes. Needs a Tokio runtime.
    pub fn sweep_periodically(self: &Arc<Self>) {
        let store = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut every = tokio::time::interval(SWEEP_EVERY);
            every.tick().await;
            loop {
                every.tick().await;
                let Some(store) = store
                    .upgrade()
                    .filter(|store| !store.closed.load(Ordering::Acquire))
                else {
                    return;
                };
                let swept = tokio::task::spawn_blocking(move || store.sweep_uploads()).await;
                if !matches!(swept, Ok(Ok(()))) {
                    eprintln!("Abandoned uploads could not be removed. The sweep will retry.");
                }
            }
        });
    }

    /// Removes attachments no message links (unless a transfer still holds them) and stray copies older than a day.
    pub fn cleanup(&self) -> Result<(), RpcError> {
        self.cleanup_with(None)
    }

    /// [`Attachments::cleanup`] for a caller that holds the database lock already, and passes its connection.
    pub fn cleanup_in(&self, db: &Connection) -> Result<(), RpcError> {
        self.cleanup_with(Some(db))
    }

    fn cleanup_with(&self, given: Option<&Connection>) -> Result<(), RpcError> {
        self.check_root()?;
        let now = Instant::now();
        let leased: Vec<String> = {
            let mut leases = self.leases();
            leases.retain(|_, lease| {
                let finished = lease.finished(now);
                if finished {
                    lease.close();
                }
                !finished
            });
            leases.values().map(|lease| lease.info.id.clone()).collect()
        };
        // One database lock for the rest. Committed uploads are unlinked until their message claims them, and under the
        // lock the waiting ones are exactly those recorded: a commit records and makes wait in one step, and a claim
        // gives back what it took before it lets go.
        let db = self.handle(given);
        self.remove_stray_uploads(now);
        let waiting: HashSet<String> = self.pending().keys().cloned().collect();
        let orphans: Vec<Row> = {
            let mut statement = db
                .prepare("SELECT a.* FROM attachments a WHERE NOT EXISTS(SELECT 1 FROM message_attachments m WHERE m.attachment_id=a.id)")
                .map_err(database)?;
            statement
                .query_map([], read_row)
                .map_err(database)?
                .filter_map(Result::ok)
                .collect()
        };
        for row in orphans {
            if leased.contains(&row.id)
                || waiting.contains(&row.id)
                || !storage_name_ok(&row.id, &row.storage_name)
            {
                continue;
            }
            match fs::remove_file(self.root.join(&row.storage_name)) {
                Err(failure) if failure.kind() != io::ErrorKind::NotFound => continue,
                _ => {}
            }
            db.execute("DELETE FROM attachments WHERE id=?", [&row.id])
                .map_err(database)?;
        }
        let known: Vec<String> = {
            let mut statement = db
                .prepare("SELECT storage_name FROM attachments")
                .map_err(database)?;
            statement
                .query_map([], |row| row.get(0))
                .map_err(database)?
                .filter_map(Result::ok)
                .collect()
        };
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stray = name.len() >= 40
                && storage_name_ok(&name[..36], &name[..40])
                && matches!(&name[40..], "" | ".part")
                && !known.contains(&name);
            let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            let old = metadata
                .modified()
                .ok()
                .and_then(|at| at.elapsed().ok())
                .is_some_and(|age| age > STALE_PART);
            if stray && metadata.is_file() && !metadata.file_type().is_symlink() && old {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(())
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        for (_, lease) in self.leases().drain() {
            lease.close();
        }
        for (_, upload) in self.uploads().drain() {
            upload.discard();
        }
    }

    /// `attachment-handlers.ts`. Each runs on the blocking pool and returns a finished future.
    pub fn handlers(self: &Arc<Self>, handlers: Handlers) -> Handlers {
        let (metadata, open, read, close) =
            (self.clone(), self.clone(), self.clone(), self.clone());
        let (begin, write, commit, cancel) =
            (self.clone(), self.clone(), self.clone(), self.clone());
        handlers
            .on::<method::AttachmentsUploadBegin, _>(move |input, context| {
                ready(begin.upload_begin(&input, context.as_ref()))
            })
            .on::<method::AttachmentsUploadWrite, _>(move |input, context| {
                ready(write.upload_write(&input, context.as_ref()))
            })
            .on::<method::AttachmentsUploadCommit, _>(move |input, context| {
                ready(commit.upload_commit(&input, context.as_ref()))
            })
            .on::<method::AttachmentsUploadCancel, _>(move |input, context| {
                ready(
                    cancel
                        .upload_cancel(&input, context.as_ref())
                        .map(|()| Empty {}),
                )
            })
            .on::<method::AttachmentsMetadata, _>(move |reference, context| {
                ready(metadata.metadata(&reference, context.as_ref()))
            })
            .on::<method::AttachmentsOpen, _>(move |reference, context| {
                ready(open.open(&reference, context.as_ref()))
            })
            .on::<method::AttachmentsRead, _>(move |input, context| {
                ready(read.read(&input, context.as_ref()))
            })
            .on::<method::AttachmentsClose, _>(move |TransferId { transfer_id }, context| {
                ready(
                    close
                        .close_transfer(&transfer_id, context.as_ref())
                        .map(|()| Empty {}),
                )
            })
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use std::fs::{self, File, FileTimes};
    #[cfg(target_os = "macos")]
    use std::os::macos::fs::FileTimesExt;
    #[cfg(windows)]
    use std::os::windows::fs::FileTimesExt;

    use super::{same_file, unchanged};

    #[test]
    fn a_copy_swapped_in_with_the_same_size_and_times_is_not_the_opened_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let (source, moved) = (
            dir.path().join("snapshot.bin"),
            dir.path().join("moved.bin"),
        );
        fs::write(&source, b"synthetic snapshot").unwrap();
        let input = File::open(&source).unwrap();
        let initial = input.metadata().unwrap();
        assert!(unchanged(&initial, &input, &source));
        fs::rename(&source, &moved).unwrap();
        fs::write(&source, b"synthetic snapshot").unwrap();
        let times = FileTimes::new()
            .set_modified(initial.modified().unwrap())
            .set_created(initial.created().unwrap());
        File::options()
            .write(true)
            .open(&source)
            .unwrap()
            .set_times(times)
            .unwrap();
        let copy = fs::metadata(&source).unwrap();
        assert!(
            same_file(&initial, &copy),
            "size and times alone can't tell them apart"
        );
        assert!(
            !unchanged(&initial, &input, &source),
            "only the file identity can"
        );
        assert!(unchanged(&initial, &input, &moved));
    }
}
