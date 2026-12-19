// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
//! Reading and writing the files a command names by path.
//!
//! Every such read and write goes through [`read_file`] and [`write_file`], so the automation
//! roots ([`crate::file_access`]) are checked in one place. A command module that called
//! `std::fs` itself would bypass them; a test in `file_access` keeps that from happening.

use crate::i18n::{Message, tr_format};

/// The bytes of the file at `path`, inside the automation read root when there is one.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_file(path: &str) -> Result<Vec<u8>, String> {
    crate::file_access::check_read(path)?;
    let meta = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
    if !meta.is_file() {
        return Err(tr_format(Message::ValueNotARegularFile, &[&path]));
    }
    const MAX_FILE_SIZE: u64 = 2 << 30; // 2 GiB
    if meta.len() > MAX_FILE_SIZE {
        return Err(tr_format(Message::ValueFileSizeValueExceedsGiBLimit, &[&path, &meta.len()]));
    }
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

#[cfg(target_arch = "wasm32")]
pub fn read_file(path: &str) -> Result<Vec<u8>, String> {
    Err(tr_format(Message::ValueFilesAreOpenedThroughTheBrowserOn, &[&path]))
}

/// Write `bytes` to the file at `path`, inside the automation write root when there is one.
///
/// The bytes go to a temporary sibling first and are renamed over `path`, so a failed save never
/// truncates the old file. The sibling is in the same folder, so it is inside the root whenever
/// `path` is.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_file(path: &str, bytes: &[u8]) -> Result<(), String> {
    write_file_inner(path, bytes, true)
}

/// Publish a completed file only if its destination is still free.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_file_new(path: &str, bytes: &[u8]) -> Result<(), String> {
    write_file_inner(path, bytes, false)
}

/// Make `bytes` appear at `target` only if nothing is there yet. `tmp` is the finished temporary
/// copy: it is hard-linked into place, which is atomic and never replaces. Where hard links aren't
/// available (FAT32/exFAT sticks, many network shares) `target` is created exclusively and written
/// directly instead. `link` is the hard-link call, so tests can refuse it.
#[cfg(not(target_arch = "wasm32"))]
fn publish_new(
    tmp: &std::path::Path,
    target: &std::path::Path,
    bytes: &[u8],
    link: impl Fn(&std::path::Path, &std::path::Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::io::Write;
    match link(tmp, target) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        Err(_) => {
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut file = opts.open(target)?;
            if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                drop(file);
                let _ = std::fs::remove_file(target);
                return Err(e);
            }
            Ok(())
        }
    }
}
#[cfg(not(target_arch = "wasm32"))]
fn write_file_inner(path: &str, bytes: &[u8], replace: bool) -> Result<(), String> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    crate::file_access::check_write(path)?;
    let err = |e: std::io::Error| format!("{path}: {e}");

    let target_path = if replace { std::fs::canonicalize(path).unwrap_or_else(|_| path.into()) } else { path.into() };
    let existing_perms = if replace { std::fs::metadata(&target_path).ok().map(|m| m.permissions()) } else { None };
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let mut attempts = 0;
    let (tmp, mut file) = loop {
        // A short fixed-size name: appending to the target's name could exceed the file name limit.
        let tmp_name = format!(".lantern-deck.{}.{}.saving", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed));
        let tmp = target_path.with_file_name(tmp_name);
        // The sibling must pass the same check: when `path` is the write root itself it lands outside.
        crate::file_access::check_write(&tmp.to_string_lossy())?;
        match options.open(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempts < 16 => attempts += 1,
            Err(e) => return Err(err(e)),
        }
    };
    let written = file.write_all(bytes).and_then(|()| {
        if let Some(perms) = existing_perms {
            file.set_permissions(perms)?;
        }
        file.sync_all()
    });
    drop(file);
    let result = written.and_then(|()| {
        if replace {
            std::fs::rename(&tmp, &target_path)
        } else {
            publish_new(&tmp, &target_path, bytes, |a, b| std::fs::hard_link(a, b))
        }
    });
    if !replace || result.is_err() {
        #[cfg(windows)]
        if let Ok(meta) = std::fs::symlink_metadata(&tmp)
            && meta.is_file() && meta.permissions().readonly()
        {
            let mut perms = meta.permissions();
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(&tmp, perms);
        }
        let _ = std::fs::remove_file(&tmp);
    }
    result.map_err(err)?;
    #[cfg(unix)]
    {
        let parent = target_path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| std::path::Path::new("."));
        // Sync the directory after publishing the destination and removing its temporary sibling.
        std::fs::File::open(parent).and_then(|dir| dir.sync_all()).map_err(err)?;
    }
    Ok(())
}

#[cfg(target_arch = "wasm32")]
pub fn write_file(path: &str, _bytes: &[u8]) -> Result<(), String> {
    Err(tr_format(Message::ValueSavingToAPathIsNotAvailable, &[&path]))
}

#[cfg(target_arch = "wasm32")]
pub fn write_file_new(path: &str, bytes: &[u8]) -> Result<(), String> {
    write_file(path, bytes)
}

/// The size in bytes of the file at `path`; `None` when it can't be read (or is outside the
/// automation read root, so File › Info doesn't reveal files the agent may not read).
#[cfg(not(target_arch = "wasm32"))]
pub fn file_len(path: &str) -> Option<u64> {
    crate::file_access::check_read(path).ok()?;
    std::fs::metadata(path).ok().map(|m| m.len())
}

#[cfg(target_arch = "wasm32")]
pub fn file_len(_path: &str) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_file_rejects_directory() {
        let dir = std::env::temp_dir();
        let res = read_file(dir.to_str().unwrap());
        assert!(res.is_err());
    }

    #[test]
    fn write_file_preserves_permissions_and_writes_content() {
        let tmp_dir = std::env::temp_dir().join("lantern_deck_io_test");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let test_file = tmp_dir.join("test_write.txt");
        let path_str = test_file.to_str().unwrap();

        assert!(write_file(path_str, b"hello world").is_ok());
        let read = read_file(path_str).unwrap();
        assert_eq!(read, b"hello world");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o640);
            std::fs::set_permissions(&test_file, perms).unwrap();

            assert!(write_file(path_str, b"updated world").is_ok());
            let new_meta = std::fs::metadata(&test_file).unwrap();
            assert_eq!(new_meta.permissions().mode() & 0o777, 0o640);
        }

        let _ = std::fs::remove_file(&test_file);
        let _ = std::fs::remove_dir(&tmp_dir);
    }

    #[cfg(windows)]
    #[test]
    fn failed_save_to_readonly_target_cleans_up_temporary_file() {
        let dir = std::env::temp_dir().join(format!("lantern-deck-readonly-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("readonly.ldeck");
        std::fs::write(&target, b"original").unwrap();
        let mut perms = std::fs::metadata(&target).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&target, perms.clone()).unwrap();
        let result = write_file(target.to_str().unwrap(), b"replacement");
        let entries = std::fs::read_dir(&dir).unwrap().count();
        let unchanged = std::fs::metadata(&target).unwrap().permissions().readonly();
        let bytes = std::fs::read(&target).unwrap();
        perms.set_readonly(false);
        std::fs::set_permissions(&target, perms).unwrap();
        std::fs::remove_file(&target).unwrap();
        assert!(result.is_err());
        assert_eq!(entries, 1);
        assert!(unchanged);
        assert_eq!(bytes, b"original");
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn write_file_overwrites_file_with_name_near_the_length_limit() {
        let dir = std::env::temp_dir().join("lantern_deck_io_long_name_test");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join(format!("{}.pptx", "a".repeat(250)));
        std::fs::write(&file, b"old").unwrap();
        let path_str = file.to_str().unwrap();

        write_file(path_str, b"new").unwrap();
        assert_eq!(read_file(path_str).unwrap(), b"new");

        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn write_file_new_falls_back_when_hard_links_are_refused() {
        let dir = std::env::temp_dir().join(format!("lantern_deck_io_nolink_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tmp = dir.join("tmp.saving");
        let target = dir.join("new.ldeck");
        std::fs::write(&tmp, b"payload").unwrap();
        // A file system without hard links (FAT32, exFAT, many shares): the destination is created directly.
        let refuse = |_: &std::path::Path, _: &std::path::Path| Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
        publish_new(&tmp, &target, b"payload", refuse).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"payload");
        // An existing destination is still never replaced, with or without hard links.
        let err = publish_new(&tmp, &target, b"other", refuse).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        let err = publish_new(&tmp, &target, b"other", |a, b| std::fs::hard_link(a, b)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&target).unwrap(), b"payload");
        // The ordinary path publishes and leaves no temporary file.
        let fresh = dir.join("fresh.ldeck");
        write_file_new(fresh.to_str().unwrap(), b"abc").unwrap();
        assert_eq!(std::fs::read(&fresh).unwrap(), b"abc");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o077, 0);
        }
        assert!(write_file_new(fresh.to_str().unwrap(), b"zzz").is_err());
        assert_eq!(std::fs::read(&fresh).unwrap(), b"abc");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn write_file_to_the_write_root_itself_creates_no_sibling_outside_it() {
        let base = std::env::temp_dir().join(format!("lantern_deck_io_root_test_{}", std::process::id()));
        let root = base.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let roots = crate::file_access::AutomationRoots::new(&[], std::slice::from_ref(&root)).unwrap().unwrap();
        let res = crate::file_access::confine(Some(&roots), || write_file(root.to_str().unwrap(), b"x"));
        assert!(res.unwrap_err().contains("outside the write root"));
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 1, "only the root is there");
        let _ = std::fs::remove_dir_all(&base);
    }
}
