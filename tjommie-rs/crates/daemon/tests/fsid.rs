//! `daemon::fsid`: where a path really is, compared by file identity (volume serial and 128-bit file id) of its
//! nearest existing ancestor plus the missing rest. Spellings, `\\?\`, UNC loopback, junctions, `subst` drives and
//! volume-GUID paths all reach the same folder; on Unix (device and inode), so do symlinks and `/var` for
//! `/private/var`. Only temp folders made here are used.

use daemon::fsid::{is_open_file, is_within, same_location};
#[cfg(windows)]
use daemon::spawn;
use std::fs;
#[cfg(windows)]
use std::path::Path;
use std::path::PathBuf;
use tempfile::TempDir;
#[cfg(windows)]
use windows::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
#[cfg(windows)]
use windows::core::HSTRING;

#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    let output = spawn::command("cmd")
        .arg("/c")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "mklink /J: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(windows)]
/// `C:\x` as `<prefix><letter>$\x`, for the loopback admin share spellings.
fn share(path: &Path, prefix: &str) -> PathBuf {
    let text = path.to_str().unwrap();
    PathBuf::from(format!("{prefix}{}$\\{}", &text[..1], &text[3..]))
}

#[cfg(windows)]
fn loopback(path: &Path) -> [PathBuf; 3] {
    [
        share(path, r"\\localhost\"),
        share(path, r"\\127.0.0.1\"),
        share(path, r"\\?\UNC\localhost\"),
    ]
}

#[cfg(windows)]
fn tree() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("Root");
    fs::create_dir_all(root.join("child")).unwrap();
    fs::create_dir(dir.path().join("Root2")).unwrap();
    (dir, root)
}

#[cfg(windows)]
#[test]
fn same_location_sees_through_spelling_prefixes_loopback_shares_and_junctions() {
    let (dir, root) = tree();
    let spelled = root.to_str().unwrap();
    let mut aliases = vec![
        root.clone(),
        PathBuf::from(spelled.to_uppercase()),
        PathBuf::from(spelled.replace('\\', "/")),
        PathBuf::from(format!(r"\\?\{spelled}")),
    ];
    aliases.extend(loopback(&root));
    let link = dir.path().join("link");
    junction(&link, &root);
    aliases.push(link.clone());
    for alias in &aliases {
        assert!(same_location(alias, &root).unwrap(), "{}", alias.display());
    }
    // Missing paths compare by their nearest existing ancestor plus the rest, without case.
    assert!(
        same_location(
            &root.join("missing").join("Deep"),
            &link.join("MISSING").join("deep")
        )
        .unwrap()
    );
    assert!(!same_location(&root.join("missing"), &root.join("other")).unwrap());
    assert!(!same_location(&root, &root.join("child")).unwrap());
    assert!(!same_location(&root, &dir.path().join("Root2")).unwrap());
}

#[cfg(windows)]
#[test]
fn is_within_resolves_both_sides_and_takes_missing_children() {
    let (dir, root) = tree();
    let link = dir.path().join("link");
    junction(&link, &root);
    for (path, inside) in [
        (root.join("child"), true),
        (root.clone(), true),
        (root.join("a").join("b").join("c"), true),
        (link.join("child"), true),
        (link.join("x").join("y"), true),
        (dir.path().join("Root2"), false),
        (dir.path().join("Root2").join("x"), false),
        (dir.path().to_path_buf(), false),
    ] {
        assert_eq!(
            is_within(&path, &root).unwrap(),
            inside,
            "{}",
            path.display()
        );
    }
    for alias in loopback(&root.join("deep").join("missing")) {
        assert!(is_within(&alias, &root).unwrap(), "{}", alias.display());
    }
    assert!(is_within(&root.join("child"), &link).unwrap());
    assert!(!is_within(&root, &root.join("child")).unwrap());
    // A missing root: only its own missing descendants are inside it.
    let gone = root.join("gone");
    assert!(is_within(&link.join("GONE").join("x"), &gone).unwrap());
    assert!(!is_within(&root.join("child"), &gone).unwrap());
}

#[cfg(windows)]
#[test]
fn subst_drives_and_volume_guid_paths_reach_the_same_folder() {
    let (_dir, root) = tree();
    // Volume GUID spelling of the same folder.
    let text = root.to_str().unwrap();
    let mut volume = [0u16; 64];
    // SAFETY: the buffer is local and sized.
    unsafe { GetVolumeNameForVolumeMountPointW(&HSTRING::from(&text[..3]), &mut volume) }.unwrap();
    let volume = String::from_utf16_lossy(&volume[..volume.iter().position(|c| *c == 0).unwrap()]);
    let by_guid = PathBuf::from(format!("{volume}{}", &text[3..]));
    assert!(
        same_location(&by_guid, &root).unwrap(),
        "{}",
        by_guid.display()
    );
    assert!(is_within(&by_guid.join("child"), &root).unwrap());

    // A `subst` drive letter for the folder, on a free letter, removed again afterwards.
    let letter = ('J'..='Y')
        .rev()
        .find(|l| !Path::new(&format!("{l}:\\")).exists())
        .expect("a free drive letter");
    let drive = format!("{letter}:");
    let made = spawn::command("subst")
        .arg(&drive)
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "subst: {}",
        String::from_utf8_lossy(&made.stdout)
    );
    let checks = std::panic::catch_unwind(|| {
        let mapped = PathBuf::from(format!("{drive}\\"));
        assert!(same_location(&mapped, &root).unwrap());
        assert!(is_within(&mapped.join("child"), &root).unwrap());
        assert!(is_within(&mapped.join("missing").join("x"), &root).unwrap());
    });
    let removed = spawn::command("subst")
        .arg(&drive)
        .arg("/d")
        .output()
        .unwrap();
    assert!(removed.status.success());
    if let Err(panic) = checks {
        std::panic::resume_unwind(panic);
    }
}

#[cfg(windows)]
#[test]
fn real_path_drops_the_verbatim_prefix_and_resolves_links() {
    let (dir, root) = tree();
    let link = dir.path().join("link");
    junction(&link, &root);
    let real = daemon::fsid::real_path(&link.join("child")).unwrap();
    assert!(
        !real.to_string_lossy().starts_with(r"\\?\"),
        "{}",
        real.display()
    );
    assert!(
        real.to_string_lossy()
            .to_lowercase()
            .ends_with(r"root\child"),
        "{}",
        real.display()
    );
    for alias in loopback(&root) {
        let real = daemon::fsid::real_path(&alias).unwrap();
        assert!(
            !real.to_string_lossy().starts_with(r"\\?\"),
            "{}",
            real.display()
        );
    }
    assert!(daemon::fsid::real_path(&root.join("missing")).is_err());
}

#[cfg(windows)]
#[test]
fn is_open_file_names_the_held_file_through_aliases_and_refuses_a_lookalike_or_a_missing_path() {
    let (dir, root) = tree();
    let held = root.join("held.bin");
    fs::write(&held, b"synthetic").unwrap();
    let open = fs::File::open(&held).unwrap();
    let link = dir.path().join("link");
    junction(&link, &root);
    assert!(is_open_file(&open, &held).unwrap());
    assert!(is_open_file(&open, &link.join("HELD.bin")).unwrap());
    // The same bytes in another file are another file.
    let lookalike = root.join("lookalike.bin");
    fs::write(&lookalike, b"synthetic").unwrap();
    assert!(!is_open_file(&open, &lookalike).unwrap());
    // After a rename, the old name is nothing and the new name is the held file.
    let moved = root.join("moved.bin");
    fs::rename(&held, &moved).unwrap();
    assert!(!is_open_file(&open, &held).unwrap());
    assert!(is_open_file(&open, &moved).unwrap());
}

/// A tree under a canonical temp root (`/var` is `/private/var` on a Mac): `Root/child`, `Root2`, and `Outside`.
/// The `TempDir` keeps the unresolved spelling, so a test can name one place both ways.
#[cfg(unix)]
fn unix_tree() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap().join("Root");
    fs::create_dir_all(root.join("child")).unwrap();
    fs::create_dir(dir.path().join("Root2")).unwrap();
    fs::create_dir(dir.path().join("Outside")).unwrap();
    (dir, root)
}

#[cfg(unix)]
#[test]
fn same_location_sees_through_symlinks_the_temp_folders_own_link_and_dot_segments() {
    let (dir, root) = unix_tree();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    // The same folder by its unresolved temp spelling, a symlink, and `.` and `..` segments.
    for alias in [
        dir.path().join("Root"),
        link.clone(),
        root.join("."),
        root.join("child").join(".."),
    ] {
        assert!(same_location(&alias, &root).unwrap(), "{}", alias.display());
    }
    // Missing paths compare by their nearest existing ancestor plus the rest, without case.
    assert!(
        same_location(
            &root.join("missing").join("Deep"),
            &link.join("MISSING").join("deep")
        )
        .unwrap()
    );
    assert!(!same_location(&root.join("missing"), &root.join("other")).unwrap());
    assert!(!same_location(&root, &root.join("child")).unwrap());
    assert!(!same_location(&root, &dir.path().join("Root2")).unwrap());
}

#[cfg(unix)]
#[test]
fn is_within_resolves_both_sides_and_takes_missing_children() {
    let (dir, root) = unix_tree();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    for (path, inside) in [
        (root.join("child"), true),
        (root.clone(), true),
        (root.join("a").join("b").join("c"), true),
        (link.join("child"), true),
        (link.join("x").join("y"), true),
        (dir.path().join("Root").join("child"), true),
        (dir.path().join("Root2"), false),
        (dir.path().join("Root2").join("x"), false),
        (dir.path().to_path_buf(), false),
    ] {
        assert_eq!(
            is_within(&path, &root).unwrap(),
            inside,
            "{}",
            path.display()
        );
    }
    assert!(is_within(&root.join("child"), &link).unwrap());
    assert!(!is_within(&root, &root.join("child")).unwrap());
    // A missing root: only its own missing descendants are inside it.
    let gone = root.join("gone");
    assert!(is_within(&link.join("GONE").join("x"), &gone).unwrap());
    assert!(!is_within(&root.join("child"), &gone).unwrap());
}

#[cfg(unix)]
#[test]
fn a_symlink_out_of_the_root_is_not_inside_it_and_a_dangling_one_is_refused() {
    let (dir, root) = unix_tree();
    let outside = dir.path().join("Outside");
    fs::write(outside.join("secret.txt"), b"synthetic").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("escape")).unwrap();
    assert!(!is_within(&root.join("escape"), &root).unwrap());
    assert!(!is_within(&root.join("escape").join("secret.txt"), &root).unwrap());
    assert!(!is_within(&root.join("escape").join("new").join("file"), &root).unwrap());
    assert!(is_within(&root.join("escape").join("secret.txt"), &outside).unwrap());
    // A link to nowhere names no place that can be compared, so every question about it is refused.
    let dangling = root.join("dangling");
    std::os::unix::fs::symlink(outside.join("absent"), &dangling).unwrap();
    assert!(is_within(&dangling, &root).is_err());
    assert!(is_within(&dangling.join("x"), &root).is_err());
    assert!(same_location(&dangling, &root).is_err());
}

#[cfg(unix)]
#[test]
fn a_name_under_a_regular_file_counts_as_missing_under_that_file() {
    let (_dir, root) = unix_tree();
    let file = root.join("plain.txt");
    fs::write(&file, b"synthetic").unwrap();
    assert!(same_location(&file.join("child"), &file.join("Child")).unwrap());
    assert!(is_within(&file.join("child"), &root).unwrap());
    assert!(!is_within(&file.join("child"), &root.join("child")).unwrap());
}

#[cfg(unix)]
#[test]
fn real_path_resolves_links_and_the_temp_folders_own_link_and_refuses_a_missing_path() {
    let (dir, root) = unix_tree();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    assert_eq!(
        daemon::fsid::real_path(&link.join("child")).unwrap(),
        root.join("child")
    );
    assert_eq!(
        daemon::fsid::real_path(&dir.path().join("Root")).unwrap(),
        root
    );
    assert!(daemon::fsid::real_path(&root.join("missing")).is_err());
}

#[cfg(unix)]
#[test]
fn is_open_file_names_the_held_file_through_aliases_and_refuses_a_lookalike_a_swap_or_a_missing_path()
 {
    let (dir, root) = unix_tree();
    let held = root.join("held.bin");
    fs::write(&held, b"synthetic").unwrap();
    let open = fs::File::open(&held).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    assert!(is_open_file(&open, &held).unwrap());
    assert!(is_open_file(&open, &link.join("held.bin")).unwrap());
    assert!(!is_open_file(&open, &root.join("missing.bin")).unwrap());
    // The same bytes in another file are another file.
    let lookalike = root.join("lookalike.bin");
    fs::write(&lookalike, b"synthetic").unwrap();
    assert!(!is_open_file(&open, &lookalike).unwrap());
    // After a rename, the old name is nothing and the new name is the held file.
    let moved = root.join("moved.bin");
    fs::rename(&held, &moved).unwrap();
    assert!(!is_open_file(&open, &held).unwrap());
    assert!(is_open_file(&open, &moved).unwrap());
    // A swapped file: the same name and the same bytes, but a new inode.
    fs::write(&held, b"synthetic").unwrap();
    assert!(!is_open_file(&open, &held).unwrap());
}
