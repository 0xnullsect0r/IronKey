//! File operations: copy, move, rename, delete.

use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Buffer size used for streaming copies (bounds peak memory per copy).
const COPY_BUF_SIZE: usize = 64 * 1024;

/// Copy `src` to `dst`, preserving permissions where possible.
///
/// Symlinks are copied **as links** (the link itself is recreated at `dst`);
/// the target is never followed, so a copy cannot be tricked into reading or
/// duplicating data outside the intended tree. Regular files are streamed in
/// bounded chunks, so copying a huge file will not exhaust memory, and the copy
/// works across filesystems.
pub fn copy_file(src: &Path, dst: &Path) -> Result<u64> {
    copy_file_with_progress(src, dst, |_copied, _total| {})
}

/// Error out if anything exists at `dst`: overwriting is never silent, and a
/// file pasted into its own directory must not truncate itself.
fn ensure_free(dst: &Path) -> Result<()> {
    if std::fs::symlink_metadata(dst).is_ok() {
        bail!("{} already exists", dst.display());
    }
    Ok(())
}

/// Like [`copy_file`], but invokes `progress(bytes_copied_so_far, total_bytes)`
/// periodically during the copy. `total_bytes` is the source size as reported
/// by `stat` (0 for symlinks). For cross-filesystem copies this reports real
/// progress since the data is streamed rather than renamed.
pub fn copy_file_with_progress<F>(src: &Path, dst: &Path, mut progress: F) -> Result<u64>
where
    F: FnMut(u64, u64),
{
    ensure_free(dst)?;

    // Inspect the source without following symlinks.
    let src_meta =
        std::fs::symlink_metadata(src).with_context(|| format!("Stat {}", src.display()))?;

    if src_meta.is_symlink() {
        let target =
            std::fs::read_link(src).with_context(|| format!("Reading link {}", src.display()))?;
        symlink(&target, dst).with_context(|| {
            format!(
                "Recreating symlink {} -> {}",
                dst.display(),
                target.display()
            )
        })?;
        progress(0, 0);
        return Ok(0);
    }

    if src_meta.is_dir() {
        bail!(
            "{} is a folder; only files can be copied here (use EXTRACT ALL or the terminal)",
            src.display()
        );
    }

    let total = src_meta.len();
    let mut reader =
        std::fs::File::open(src).with_context(|| format!("Opening {}", src.display()))?;
    // create_new: fail rather than truncate if `dst` appeared meanwhile.
    let mut writer =
        std::fs::File::create_new(dst).with_context(|| format!("Creating {}", dst.display()))?;

    let mut buf = vec![0u8; COPY_BUF_SIZE];
    let mut copied: u64 = 0;
    loop {
        let n = reader
            .read(&mut buf)
            .with_context(|| format!("Reading {}", src.display()))?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .with_context(|| format!("Writing {}", dst.display()))?;
        copied += n as u64;
        progress(copied, total);
    }
    writer
        .flush()
        .with_context(|| format!("Flushing {}", dst.display()))?;

    // Best-effort permission preservation (don't fail the copy if this fails).
    let _ = std::fs::set_permissions(dst, src_meta.permissions());

    Ok(copied)
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
fn symlink(_target: &Path, _link: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "symlinks are only supported on Unix",
    ))
}

/// Move (rename) `src` to `dst`. Falls back to copy+delete across filesystems.
///
/// Symlinks are moved as links (never followed). The fallback path surfaces the
/// underlying copy/delete error instead of silently swallowing it.
///
/// An existing `dst` is never replaced.
pub fn move_file(src: &Path, dst: &Path) -> Result<()> {
    ensure_free(dst)?;
    match std::fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => {
            // Cross-device (EXDEV) or similar: copy then delete the source.
            copy_file(src, dst)?;
            delete_file(src).with_context(|| {
                format!("Deleting source {} after cross-device move", src.display())
            })?;
            Ok(())
        }
    }
}

/// Rename `src` to a new name within its current directory.
///
/// `new_name` must be a bare file name: empty names, `.`/`..`, and any name
/// containing a path separator are rejected so a rename cannot move the entry
/// out of its parent directory.
pub fn rename_file(src: &Path, new_name: &str) -> Result<PathBuf> {
    if new_name.is_empty() || new_name == "." || new_name == ".." {
        bail!("Invalid new name: {new_name:?}");
    }
    if new_name.contains('/') || new_name.contains('\\') {
        bail!("New name {new_name:?} must not contain a path separator");
    }

    let parent = src
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .with_context(|| format!("{} has no parent directory", src.display()))?;
    let dst = parent.join(new_name);
    if dst == src {
        return Ok(dst);
    }
    ensure_free(&dst)?;
    std::fs::rename(src, &dst)
        .with_context(|| format!("Renaming {} to {}", src.display(), dst.display()))?;
    Ok(dst)
}

/// Delete a file, symlink, or empty directory.
///
/// For safety, this does NOT recursively delete directories; use
/// [`delete_dir_recursive`] explicitly for that. A symlink is removed as a
/// link — its target (and anything the target points into) is never touched,
/// even if the link points at a directory.
pub fn delete_file(path: &Path) -> Result<()> {
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("Stat {}", path.display()))?;

    if meta.is_symlink() {
        // `remove_file` removes the link itself, not the target.
        std::fs::remove_file(path)
            .with_context(|| format!("Removing symlink {}", path.display()))?;
    } else if meta.is_dir() {
        std::fs::remove_dir(path)
            .with_context(|| format!("Removing directory {} (must be empty)", path.display()))?;
    } else {
        std::fs::remove_file(path).with_context(|| format!("Removing file {}", path.display()))?;
    }
    Ok(())
}

/// Recursively delete a directory and all its contents.
pub fn delete_dir_recursive(path: &Path) -> Result<()> {
    std::fs::remove_dir_all(path)
        .with_context(|| format!("Removing directory tree {}", path.display()))
}

/// Create a new directory at `path`.
pub fn create_directory(path: &Path) -> Result<()> {
    std::fs::create_dir(path).with_context(|| format!("Creating directory {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn copy_streams_contents_and_preserves_size() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src.bin");
        let dst = dir.path().join("dst.bin");
        // Larger than one copy buffer to exercise the streaming loop.
        let data = vec![0xABu8; COPY_BUF_SIZE * 3 + 7];
        std::fs::write(&src, &data).unwrap();

        let bytes = copy_file(&src, &dst).unwrap();
        assert_eq!(bytes as usize, data.len());
        assert_eq!(std::fs::read(&dst).unwrap(), data);
        // Source untouched by a copy.
        assert!(src.exists());
    }

    #[test]
    fn copy_reports_progress() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src.bin");
        let dst = dir.path().join("dst.bin");
        let data = vec![1u8; COPY_BUF_SIZE * 2];
        std::fs::write(&src, &data).unwrap();

        let mut last = 0u64;
        let mut total_seen = 0u64;
        copy_file_with_progress(&src, &dst, |copied, total| {
            assert!(copied >= last);
            last = copied;
            total_seen = total;
        })
        .unwrap();
        assert_eq!(last, data.len() as u64);
        assert_eq!(total_seen, data.len() as u64);
    }

    #[test]
    fn delete_removes_file() {
        let dir = tempdir().unwrap();
        let f = dir.path().join("f.txt");
        std::fs::write(&f, b"x").unwrap();
        delete_file(&f).unwrap();
        assert!(!f.exists());
    }

    #[test]
    fn delete_empty_dir_ok_but_nonempty_errors() {
        let dir = tempdir().unwrap();
        let empty = dir.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        delete_file(&empty).unwrap();
        assert!(!empty.exists());

        let full = dir.path().join("full");
        std::fs::create_dir(&full).unwrap();
        std::fs::write(full.join("child"), b"x").unwrap();
        // Non-recursive delete must refuse a non-empty directory.
        assert!(delete_file(&full).is_err());
        assert!(full.exists());
    }

    #[test]
    fn delete_missing_is_error_not_panic() {
        let dir = tempdir().unwrap();
        assert!(delete_file(&dir.path().join("nope")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn delete_symlink_removes_link_not_target() {
        let dir = tempdir().unwrap();
        let target_dir = dir.path().join("target_dir");
        std::fs::create_dir(&target_dir).unwrap();
        let payload = target_dir.join("important.txt");
        std::fs::write(&payload, b"keep me").unwrap();

        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target_dir, &link).unwrap();

        delete_file(&link).unwrap();
        // The link is gone; the target directory and its contents survive.
        assert!(!link.exists());
        assert!(target_dir.exists());
        assert!(payload.exists());
    }

    #[cfg(unix)]
    #[test]
    fn copy_symlink_recreates_link_without_following() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("target.txt");
        std::fs::write(&target, b"secret").unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let dst = dir.path().join("copied_link");
        copy_file(&link, &dst).unwrap();

        let meta = std::fs::symlink_metadata(&dst).unwrap();
        assert!(meta.is_symlink(), "copy of a symlink must stay a symlink");
        assert_eq!(std::fs::read_link(&dst).unwrap(), target);
    }

    #[test]
    fn rename_moves_within_parent() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("old.txt");
        std::fs::write(&src, b"data").unwrap();

        let new_path = rename_file(&src, "new.txt").unwrap();
        assert_eq!(new_path, dir.path().join("new.txt"));
        assert!(new_path.exists());
        assert!(!src.exists());
    }

    #[test]
    fn rename_rejects_path_traversal() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("f.txt");
        std::fs::write(&src, b"data").unwrap();

        for bad in ["../escape.txt", "sub/child.txt", "", ".", ".."] {
            assert!(
                rename_file(&src, bad).is_err(),
                "rename to {bad:?} should be rejected"
            );
        }
        // Original file is untouched after the rejected renames.
        assert!(src.exists());
    }

    #[test]
    fn move_relocates_file() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("a.txt");
        let dst = dir.path().join("sub").join("b.txt");
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(&src, b"payload").unwrap();

        move_file(&src, &dst).unwrap();
        assert!(!src.exists());
        assert_eq!(std::fs::read(&dst).unwrap(), b"payload");
    }

    #[test]
    fn existing_files_are_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("ik-no-clobber-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::write(&a, "aaa").unwrap();
        std::fs::write(&b, "bbb").unwrap();

        // Pasting a file where it already is used to truncate it.
        assert!(copy_file(&a, &a).is_err());
        assert!(copy_file(&a, &b).is_err());
        assert!(move_file(&a, &b).is_err());
        assert!(rename_file(&a, "b").is_err());
        assert!(rename_file(&a, "a").is_ok());

        assert_eq!(std::fs::read_to_string(&a).unwrap(), "aaa");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "bbb");
        std::fs::remove_dir_all(&dir).ok();
    }
}
