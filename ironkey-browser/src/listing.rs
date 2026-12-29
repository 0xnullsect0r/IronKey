//! Directory listing and file metadata.

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// The kind of a filesystem entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileKind {
    Directory,
    RegularFile,
    Symlink,
    Other,
}

/// A single entry in a directory listing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    /// File or directory name
    pub name: String,
    /// Full path
    pub path: std::path::PathBuf,
    /// File kind
    pub kind: FileKind,
    /// Size in bytes (0 for directories)
    pub size: u64,
    /// Last modification time
    pub modified: Option<DateTime<Local>>,
    /// File permissions as a Unix octal string, e.g. "rwxr-xr-x"
    pub permissions: String,
    /// Extension (lowercase, without the dot)
    pub extension: Option<String>,
}

impl FileEntry {
    /// Returns true if this entry is a directory.
    pub fn is_dir(&self) -> bool {
        self.kind == FileKind::Directory
    }

    /// Returns a short human-readable size string.
    pub fn size_display(&self) -> String {
        if self.is_dir() {
            return String::new();
        }
        format_size(self.size)
    }
}

/// List the contents of `directory`, sorted: directories first, then files,
/// both groups sorted alphabetically (case-insensitive).
///
/// Only an error opening the directory itself (e.g. permission denied, not a
/// directory) is returned as `Err`. Individual entries that cannot be read
/// (I/O race, EACCES on `stat`) are logged and skipped so that one bad entry
/// does not hide the rest of the listing.
///
/// Symlinks are classified by their own metadata (the link is **not**
/// followed), so a dangling link still lists cleanly and a symlink pointing at
/// a directory is reported as [`FileKind::Symlink`], never as a directory.
pub fn list_directory(directory: &Path) -> Result<Vec<FileEntry>> {
    let mut entries = Vec::new();

    let read_dir = fs::read_dir(directory)
        .with_context(|| format!("Reading directory {}", directory.display()))?;

    for entry in read_dir {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                log::warn!(
                    "Skipping unreadable entry in {}: {}",
                    directory.display(),
                    e
                );
                continue;
            }
        };

        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();

        // `DirEntry::metadata` does NOT traverse symlinks, so the link itself
        // is described. Fall back to `symlink_metadata` on error, and skip the
        // entry entirely only if even that fails.
        let metadata = match entry.metadata() {
            Ok(m) => m,
            Err(_) => match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(e) => {
                    log::warn!("Skipping {} (stat failed): {}", path.display(), e);
                    continue;
                }
            },
        };

        entries.push(file_entry(path, name, &metadata));
    }

    // Sort: directories first, then by name (case-insensitive)
    entries.sort_by(|a, b| match (a.is_dir(), b.is_dir()) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    });

    Ok(entries)
}

/// Describe one entry from its own metadata.
fn file_entry(path: PathBuf, name: String, metadata: &fs::Metadata) -> FileEntry {
    let kind = if metadata.is_symlink() {
        FileKind::Symlink
    } else if metadata.is_dir() {
        FileKind::Directory
    } else if metadata.is_file() {
        FileKind::RegularFile
    } else {
        FileKind::Other
    };
    FileEntry {
        name,
        kind,
        size: if metadata.is_file() {
            metadata.len()
        } else {
            0
        },
        modified: metadata.modified().ok().map(DateTime::<Local>::from),
        permissions: format_permissions(metadata),
        extension: path.extension().map(|e| e.to_string_lossy().to_lowercase()),
        path,
    }
}

/// Entry for a single path, such as a search result. If it can't be read, the
/// name is still listed.
pub fn entry_for_path(path: &Path) -> FileEntry {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    match fs::symlink_metadata(path) {
        Ok(m) => file_entry(path.to_path_buf(), name, &m),
        Err(_) => FileEntry {
            name,
            path: path.to_path_buf(),
            kind: FileKind::Other,
            size: 0,
            modified: None,
            permissions: String::new(),
            extension: None,
        },
    }
}

/// Return the target of a symbolic link without following it, or `None` if
/// `path` is not a symlink or cannot be read. Useful for displaying "link ->
/// target" in a browser without ever traversing the link (so a self-referential
/// or dangling link is safe to inspect).
pub fn read_link_target(path: &Path) -> Option<PathBuf> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() => fs::read_link(path).ok(),
        _ => None,
    }
}

fn format_size(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut idx = 0;
    while size >= 1024.0 && idx < UNITS.len() - 1 {
        size /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{} B", bytes)
    } else {
        format!("{:.1} {}", size, UNITS[idx])
    }
}

fn format_permissions(meta: &fs::Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode();
        let chars = [
            if mode & 0o400 != 0 { 'r' } else { '-' },
            if mode & 0o200 != 0 { 'w' } else { '-' },
            if mode & 0o100 != 0 { 'x' } else { '-' },
            if mode & 0o040 != 0 { 'r' } else { '-' },
            if mode & 0o020 != 0 { 'w' } else { '-' },
            if mode & 0o010 != 0 { 'x' } else { '-' },
            if mode & 0o004 != 0 { 'r' } else { '-' },
            if mode & 0o002 != 0 { 'w' } else { '-' },
            if mode & 0o001 != 0 { 'x' } else { '-' },
        ];
        chars.iter().collect()
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        "---------".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn lists_dirs_first_then_files_sorted() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("zeta_dir")).unwrap();
        fs::create_dir(root.join("Alpha_dir")).unwrap();
        fs::write(root.join("b.txt"), b"x").unwrap();
        fs::write(root.join("A.txt"), b"xy").unwrap();

        let entries = list_directory(root).unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        // Directories (case-insensitive sorted) come first, then files.
        assert_eq!(names, vec!["Alpha_dir", "zeta_dir", "A.txt", "b.txt"]);

        // Kinds and sizes are correct.
        assert!(entries[0].is_dir());
        let b = entries.iter().find(|e| e.name == "b.txt").unwrap();
        assert_eq!(b.kind, FileKind::RegularFile);
        assert_eq!(b.size, 1);
        assert_eq!(b.size_display(), "1 B");
    }

    #[test]
    fn missing_directory_is_error_not_panic() {
        let dir = tempdir().unwrap();
        let missing = dir.path().join("does-not-exist");
        assert!(list_directory(&missing).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_classified_as_symlink_not_followed() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let target_dir = root.join("real_dir");
        fs::create_dir(&target_dir).unwrap();
        let link = root.join("link_to_dir");
        std::os::unix::fs::symlink(&target_dir, &link).unwrap();

        let entries = list_directory(root).unwrap();
        let link_entry = entries.iter().find(|e| e.name == "link_to_dir").unwrap();
        // A symlink to a directory must report as Symlink, never Directory.
        assert_eq!(link_entry.kind, FileKind::Symlink);
        assert!(!link_entry.is_dir());

        assert_eq!(
            read_link_target(&link).as_deref(),
            Some(target_dir.as_path())
        );
    }

    #[cfg(unix)]
    #[test]
    fn dangling_symlink_lists_cleanly() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let link = root.join("dangling");
        std::os::unix::fs::symlink(root.join("nowhere"), &link).unwrap();

        // Must not error out the whole listing just because a link is broken.
        let entries = list_directory(root).unwrap();
        let e = entries.iter().find(|e| e.name == "dangling").unwrap();
        assert_eq!(e.kind, FileKind::Symlink);
    }

    #[test]
    fn read_link_target_none_for_regular_file() {
        let dir = tempdir().unwrap();
        let f = dir.path().join("plain.txt");
        fs::write(&f, b"x").unwrap();
        assert!(read_link_target(&f).is_none());
    }

    #[test]
    fn format_size_cases() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(1024 * 1024), "1.0 MB");
        assert_eq!(format_size(1024 * 1024 * 1024), "1.0 GB");
        assert_eq!(format_size(1024u64.pow(4)), "1.0 TB");
    }

    #[test]
    fn file_entry_size_display_dir() {
        let entry = FileEntry {
            name: "testdir".to_string(),
            path: std::path::PathBuf::from("/tmp/testdir"),
            kind: FileKind::Directory,
            size: 0,
            modified: None,
            permissions: "rwxr-xr-x".to_string(),
            extension: None,
        };
        assert_eq!(entry.size_display(), "");
    }
}
