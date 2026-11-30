//! The build id of an exe: the PE header's timestamp and size of image, and the CodeView record that names its PDB (the
//! PDB's GUID and age). A crash log carries them (`crash`), so a stack in it can be matched to the PDB of the release that
//! made it (`Tjommie-<version>-symbols.zip`): the PDB's own GUID and age must be the same.
//!
//! The headers are read from the file with plain reads (no loading, no `unsafe`), a few kilobytes of it, never more than
//! the first 16 KiB plus the debug directory and its CodeView record. A file that is not a PE, or has no CodeView record, has
//! no id, and a caller says so.
//!
//! On macOS (plan M1.3) the exe is a 64-bit Mach-O: its id is the `LC_UUID` load command (the UUID its dSYM carries, as
//! `dwarfdump --uuid` prints it) and the size of its `__TEXT` segment, where its code is. A universal ("fat") file is not
//! read: the Mac app is built for arm64 only.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// More than any real PE puts before its section table (DOS stub, headers, 16 data directories, a few dozen sections).
const HEADER_BYTES: usize = 16 * 1024;
/// The debug directory has a handful of entries; this is generous.
const MAX_DEBUG_ENTRIES: usize = 32;
/// `IMAGE_DEBUG_DIRECTORY` is 28 bytes.
const DEBUG_ENTRY: usize = 28;
/// A CodeView record is the signature, a GUID, an age and a path.
const MAX_CODEVIEW: usize = 1024;
const IMAGE_DEBUG_TYPE_CODEVIEW: u32 = 2;
const DEBUG_DIRECTORY: usize = 6;
/// A 64-bit Mach-O, little-endian.
const MH_MAGIC_64: u32 = 0xfeed_facf;
/// The 64-bit Mach-O header; the load commands follow it.
const MACH_HEADER_64: usize = 32;
const LC_SEGMENT_64: u32 = 0x19;
const LC_UUID: u32 = 0x1b;
/// More than any real executable's load commands.
const MAX_LOAD_COMMANDS: usize = 1024 * 1024;

/// Where a PE's symbols are: the PDB's file name (never its folder, which is the build machine's), GUID and age.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pdb {
    pub name: String,
    /// `XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX`, upper case: the GUID a PDB's own header carries.
    pub guid: String,
    pub age: u32,
}

/// What names one build of an exe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildId {
    /// A PE's link time; 0 for a Mach-O, which has none.
    pub timestamp: u32,
    /// A PE's size of image; a Mach-O's `__TEXT` size. A frame at most this far past the base is in the exe.
    pub size_of_image: u32,
    pub pdb: Option<Pdb>,
    /// A Mach-O's `LC_UUID`, `XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX` upper case; `None` for a PE.
    pub uuid: Option<String>,
}

impl BuildId {
    /// `timestamp=0x… size=0x… pdb=… guid=… age=…` (a Mach-O: `size=0x… uuid=…`): one line's worth, the way a crash log
    /// writes it.
    pub fn describe(&self) -> String {
        if let Some(uuid) = &self.uuid {
            return format!("size=0x{:x} uuid={uuid}", self.size_of_image);
        }
        let mut text = format!(
            "size=0x{:x} timestamp=0x{:08x}",
            self.size_of_image, self.timestamp
        );
        if let Some(pdb) = &self.pdb {
            text.push_str(&format!(
                " pdb={} guid={} age={}",
                pdb.name, pdb.guid, pdb.age
            ));
        }
        text
    }
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let end = at.checked_add(2)?;
    Some(u16::from_le_bytes(bytes.get(at..end)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    Some(u32::from_le_bytes(bytes.get(at..end)?.try_into().ok()?))
}

fn usize_at(bytes: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32_at(bytes, at)?).ok()
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    let end = at.checked_add(8)?;
    Some(u64::from_le_bytes(bytes.get(at..end)?.try_into().ok()?))
}

/// The build id of the PE or 64-bit Mach-O at `path`, or `None` when it is neither or says nothing about its symbols.
pub fn read(path: &Path) -> Option<BuildId> {
    let mut file = File::open(path).ok()?;
    let mut head = Vec::with_capacity(HEADER_BYTES);
    (&mut file)
        .take(HEADER_BYTES as u64)
        .read_to_end(&mut head)
        .ok()?;
    parse(&head, |offset, wanted| {
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut bytes = Vec::with_capacity(wanted);
        (&mut file)
            .take(wanted as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    })
}

/// The build id from a PE's first bytes (`head`), asking `at(offset, length)` for anything beyond them: the debug directory
/// and its CodeView record, which a linker puts in a section. A Mach-O's first bytes go to [`mach_o`].
pub fn parse(head: &[u8], mut at: impl FnMut(u64, usize) -> Option<Vec<u8>>) -> Option<BuildId> {
    if u32_at(head, 0) == Some(MH_MAGIC_64) {
        return mach_o(head, at);
    }
    if head.get(..2)? != b"MZ" {
        return None;
    }
    let nt = usize_at(head, 0x3c)?;
    if head.get(nt..nt.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let coff = nt.checked_add(4)?;
    let sections = usize::from(u16_at(head, coff.checked_add(2)?)?);
    let timestamp = u32_at(head, coff.checked_add(4)?)?;
    let optional_size = usize::from(u16_at(head, coff.checked_add(16)?)?);
    let optional = coff.checked_add(20)?;
    // PE32+ (0x20b) and PE32 (0x10b) differ only in where the data directories start.
    let directories = match u16_at(head, optional)? {
        0x20b => optional.checked_add(112)?,
        0x10b => optional.checked_add(96)?,
        _ => return None,
    };
    let size_of_image = u32_at(head, optional.checked_add(56)?)?;
    let build = |pdb| BuildId {
        timestamp,
        size_of_image,
        pdb,
        uuid: None,
    };
    let entry = directories.checked_add(DEBUG_DIRECTORY.checked_mul(8)?)?;
    let (debug_rva, debug_size) = (u32_at(head, entry)?, usize_at(head, entry.checked_add(4)?)?);
    if debug_rva == 0 || debug_size == 0 {
        return Some(build(None));
    }
    // The file offset of an RVA: through the section that holds it.
    let table = optional.checked_add(optional_size)?;
    let file_offset = |rva: u32| -> Option<u64> {
        (0..sections).find_map(|index| {
            let section = table.checked_add(index.checked_mul(40)?)?;
            let (virtual_size, address, raw_size, raw) = (
                u32_at(head, section.checked_add(8)?)?,
                u32_at(head, section.checked_add(12)?)?,
                u32_at(head, section.checked_add(16)?)?,
                u32_at(head, section.checked_add(20)?)?,
            );
            let inside = rva >= address && rva - address < virtual_size.max(raw_size);
            inside.then(|| u64::from(raw) + u64::from(rva - address))
        })
    };
    // The timestamp is known by now, so a directory that can't be read costs only the PDB's name.
    let Some(directory) = file_offset(debug_rva)
        .and_then(|offset| at(offset, debug_size.min(MAX_DEBUG_ENTRIES * DEBUG_ENTRY)))
    else {
        return Some(build(None));
    };
    let pdb = directory
        .as_chunks::<DEBUG_ENTRY>()
        .0
        .iter()
        .find(|entry| u32_at(entry.as_slice(), 12) == Some(IMAGE_DEBUG_TYPE_CODEVIEW))
        .and_then(|entry| {
            let size = usize_at(entry, 16)?;
            let raw = u32_at(entry, 24)?;
            codeview(&at(u64::from(raw), size.min(MAX_CODEVIEW))?)
        });
    Some(build(pdb))
}

/// A 64-bit Mach-O's id: its `LC_UUID` and the size of its `__TEXT` segment, from the load commands after the header,
/// which `at(0, length)` re-reads whole when they run past `head`.
fn mach_o(head: &[u8], mut at: impl FnMut(u64, usize) -> Option<Vec<u8>>) -> Option<BuildId> {
    let count = usize_at(head, 16)?;
    let end = MACH_HEADER_64.checked_add(usize_at(head, 20)?)?;
    let longer;
    let file = if end <= head.len() {
        head
    } else {
        longer = at(0, end.min(MACH_HEADER_64 + MAX_LOAD_COMMANDS))?;
        longer.as_slice()
    };
    let (mut uuid, mut text) = (None, 0u64);
    let mut command = MACH_HEADER_64;
    for _ in 0..count {
        let (kind, size) = (
            u32_at(file, command)?,
            usize_at(file, command.checked_add(4)?)?,
        );
        let body = command.checked_add(8)?;
        match kind {
            LC_UUID => uuid = Some(uuid_text(file.get(body..body.checked_add(16)?)?)?),
            LC_SEGMENT_64 if file.get(body..body.checked_add(7)?)? == b"__TEXT\0" => {
                text = u64_at(file, body.checked_add(24)?)?;
            }
            _ => {}
        }
        // A command is at least its 8-byte kind and size; anything shorter would loop in place.
        command = command.checked_add(size.max(8))?;
    }
    Some(BuildId {
        timestamp: 0,
        size_of_image: u32::try_from(text).unwrap_or(u32::MAX),
        pdb: None,
        uuid,
    })
}

/// 16 bytes as `XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX`, in their own order.
fn uuid_text(bytes: &[u8]) -> Option<String> {
    let hex = |range: std::ops::Range<usize>| -> Option<String> {
        Some(
            bytes
                .get(range)?
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect(),
        )
    };
    Some(format!(
        "{}-{}-{}-{}-{}",
        hex(0..4)?,
        hex(4..6)?,
        hex(6..8)?,
        hex(8..10)?,
        hex(10..16)?
    ))
}

/// The `RSDS` record: signature, GUID, age, then the PDB's path as the linker wrote it.
fn codeview(record: &[u8]) -> Option<Pdb> {
    if record.get(..4)? != b"RSDS" {
        return None;
    }
    let guid = record.get(4..20)?;
    let age = u32_at(record, 20)?;
    let path = record.get(24..)?.split(|byte| *byte == 0).next()?;
    // Only the file name: the folder is the build machine's, and a log is read, shared and attached to reports.
    let name = String::from_utf8_lossy(path)
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_owned();
    let d4 = guid.get(8..16)?;
    let guid = format!(
        "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{}",
        u32_at(guid, 0)?,
        u16_at(guid, 4)?,
        u16_at(guid, 6)?,
        d4.first()?,
        d4.get(1)?,
        d4.get(2..)?
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<String>(),
    );
    Some(Pdb { name, guid, age })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PE32+ of one section (`.rdata`, RVA 0x1000, raw 0x400) that holds a debug directory with a CodeView entry.
    fn synthetic(pdb_path: &str) -> Vec<u8> {
        let mut file = vec![0u8; 0x400];
        file[..2].copy_from_slice(b"MZ");
        file[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        file[0x80..0x84].copy_from_slice(b"PE\0\0");
        let coff = 0x84;
        file[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
        file[coff + 4..coff + 8].copy_from_slice(&0x6740_1234u32.to_le_bytes());
        file[coff + 16..coff + 18].copy_from_slice(&240u16.to_le_bytes());
        let optional = coff + 20;
        file[optional..optional + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        file[optional + 56..optional + 60].copy_from_slice(&0x5000u32.to_le_bytes());
        let debug_entry = optional + 112 + 6 * 8;
        file[debug_entry..debug_entry + 4].copy_from_slice(&0x1000u32.to_le_bytes());
        file[debug_entry + 4..debug_entry + 8].copy_from_slice(&28u32.to_le_bytes());
        // The section table follows the optional header.
        let section = optional + 240;
        file[section + 8..section + 12].copy_from_slice(&0x400u32.to_le_bytes());
        file[section + 12..section + 16].copy_from_slice(&0x1000u32.to_le_bytes());
        file[section + 16..section + 20].copy_from_slice(&0x400u32.to_le_bytes());
        file[section + 20..section + 24].copy_from_slice(&0x400u32.to_le_bytes());
        // The section's raw data: the directory at 0x400, its CodeView record at 0x420.
        let mut tail = vec![0u8; 0x20];
        tail[12..16].copy_from_slice(&IMAGE_DEBUG_TYPE_CODEVIEW.to_le_bytes());
        let mut record = b"RSDS".to_vec();
        record.extend_from_slice(&0x0123_4567u32.to_le_bytes());
        record.extend_from_slice(&0x89abu16.to_le_bytes());
        record.extend_from_slice(&0xcdefu16.to_le_bytes());
        record.extend_from_slice(&[0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]);
        record.extend_from_slice(&7u32.to_le_bytes());
        record.extend_from_slice(pdb_path.as_bytes());
        record.push(0);
        tail[16..20].copy_from_slice(&(record.len() as u32).to_le_bytes());
        tail[24..28].copy_from_slice(&0x420u32.to_le_bytes());
        tail.truncate(28);
        file.extend_from_slice(&tail);
        file.resize(0x420, 0);
        file.extend_from_slice(&record);
        file
    }

    fn read_from(file: &[u8]) -> Option<BuildId> {
        let head = &file[..file.len().min(0x400)];
        parse(head, |offset, wanted| {
            let start = usize::try_from(offset).ok()?;
            Some(file.get(start..)?.iter().take(wanted).copied().collect())
        })
    }

    #[test]
    fn reads_the_timestamp_the_image_size_and_the_pdb() {
        let id = read_from(&synthetic(r"D:\a\build\target\release\deps\app.pdb")).unwrap();
        assert_eq!(id.timestamp, 0x6740_1234);
        assert_eq!(id.size_of_image, 0x5000);
        assert_eq!(
            id.pdb,
            Some(Pdb {
                // The build machine's folder is dropped.
                name: "app.pdb".into(),
                guid: "01234567-89AB-CDEF-0123-456789ABCDEF".into(),
                age: 7,
            })
        );
        assert_eq!(
            id.describe(),
            "size=0x5000 timestamp=0x67401234 pdb=app.pdb guid=01234567-89AB-CDEF-0123-456789ABCDEF age=7"
        );
    }

    #[test]
    fn a_file_that_is_no_pe_has_no_id_and_nothing_panics() {
        assert_eq!(read_from(b""), None);
        assert_eq!(read_from(b"MZ"), None);
        assert_eq!(read_from(b"not an exe at all"), None);
        // Headers that point past the end of the file.
        let mut broken = synthetic("app.pdb");
        broken[0x3c..0x40].copy_from_slice(&0xffff_fff0u32.to_le_bytes());
        assert_eq!(read_from(&broken), None);
        // A debug directory whose section is not there: the timestamp is still known, only the PDB is not.
        let mut cut = synthetic("app.pdb");
        cut[0x84 + 2..0x84 + 4].copy_from_slice(&0u16.to_le_bytes());
        assert_eq!(
            read_from(&cut).map(|id| (id.timestamp, id.pdb)),
            Some((0x6740_1234, None))
        );
    }

    #[test]
    fn an_image_with_no_debug_directory_has_the_timestamp_and_no_pdb() {
        let mut bare = synthetic("app.pdb");
        let entry = 0x84 + 20 + 112 + 6 * 8;
        bare[entry..entry + 8].fill(0);
        let id = read_from(&bare).unwrap();
        assert_eq!(id.timestamp, 0x6740_1234);
        assert_eq!(id.pdb, None);
    }

    /// A 64-bit Mach-O with a `__TEXT` segment (vmsize 0x4000) and an `LC_UUID`, after a `__PAGEZERO` segment.
    fn synthetic_mach_o() -> Vec<u8> {
        let segment = |name: &[u8], size: u64| {
            let mut command = vec![0u8; 72];
            command[..4].copy_from_slice(&LC_SEGMENT_64.to_le_bytes());
            command[4..8].copy_from_slice(&72u32.to_le_bytes());
            command[8..8 + name.len()].copy_from_slice(name);
            command[32..40].copy_from_slice(&size.to_le_bytes());
            command
        };
        let mut uuid = vec![0u8; 24];
        uuid[..4].copy_from_slice(&LC_UUID.to_le_bytes());
        uuid[4..8].copy_from_slice(&24u32.to_le_bytes());
        uuid[8..24].copy_from_slice(&[
            0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab,
            0xcd, 0xef,
        ]);
        let commands = [
            segment(b"__PAGEZERO", 1 << 32),
            segment(b"__TEXT", 0x4000),
            uuid,
        ]
        .concat();
        let mut file = vec![0u8; 32];
        file[..4].copy_from_slice(&MH_MAGIC_64.to_le_bytes());
        file[16..20].copy_from_slice(&3u32.to_le_bytes());
        file[20..24].copy_from_slice(&(commands.len() as u32).to_le_bytes());
        file.extend_from_slice(&commands);
        file
    }

    #[test]
    fn reads_a_mach_os_uuid_and_text_size() {
        let file = synthetic_mach_o();
        let id = read_from(&file).unwrap();
        assert_eq!(
            id.uuid.as_deref(),
            Some("01234567-89AB-CDEF-0123-456789ABCDEF")
        );
        assert_eq!(
            (id.size_of_image, id.timestamp, id.pdb.clone()),
            (0x4000, 0, None)
        );
        assert_eq!(
            id.describe(),
            "size=0x4000 uuid=01234567-89AB-CDEF-0123-456789ABCDEF"
        );
        // Load commands past the first bytes are read again from the file, whole.
        let short = &file[..40];
        let again = parse(short, |offset, wanted| {
            let start = usize::try_from(offset).ok()?;
            Some(file.get(start..)?.iter().take(wanted).copied().collect())
        });
        assert_eq!(again, Some(id));
        // Cut short: no id, and no panic.
        assert_eq!(parse(short, |_, _| None), None);
        // More commands than there are: no id.
        let mut lying = file.clone();
        lying[16..20].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(read_from(&lying), None);
    }

    #[cfg(windows)]
    #[test]
    fn this_test_binary_has_a_build_id_with_a_pdb() {
        let exe = std::env::current_exe().unwrap();
        let id = read(&exe).expect("the test binary is a PE");
        let pdb = id.pdb.expect("a dev build keeps a PDB");
        assert!(pdb.name.ends_with(".pdb"), "{pdb:?}");
        assert!(!pdb.name.contains(['\\', '/']), "{pdb:?}");
        assert_eq!(pdb.guid.len(), 36, "{pdb:?}");
        assert!(pdb.age >= 1, "{pdb:?}");
        assert!(id.size_of_image > 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn this_test_binary_has_a_mach_o_uuid() {
        let exe = std::env::current_exe().unwrap();
        let id = read(&exe).expect("the test binary is a Mach-O");
        let uuid = id.uuid.expect("the linker writes an LC_UUID");
        assert_eq!(uuid.len(), 36, "{uuid}");
        assert!(id.size_of_image > 0);
        assert_eq!(id.pdb, None);
    }
}
