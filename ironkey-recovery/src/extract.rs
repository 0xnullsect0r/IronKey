//! Bulk "extract-all": copy every file from a mounted (read-only) source volume
//! into a destination directory, preserving the relative directory layout and
//! reporting byte-level progress.
//!
//! This is pure `std::fs` + `walkdir` — no external tools and no root required —
//! so it is fully unit-testable against temp directories. Every copied file is
//! hashed in-stream and a `sha256sum -c` compatible `MANIFEST.sha256` is
//! written into the destination.

use crate::evidence::{
    copy_and_hash, write_md5_manifest, write_sha256_manifest, Hashes, MANIFEST_MD5, MANIFEST_SHA256,
};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

// ──────────────────────────────────────────────────────────────────────────────
// Public types
// ──────────────────────────────────────────────────────────────────────────────

/// Totals discovered by scanning a source tree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExtractSummary {
    /// Total number of regular files.
    pub total_files: u64,
    /// Total size of all regular files, in bytes.
    pub total_bytes: u64,
}

/// Progress update emitted while extracting.
#[derive(Debug, Clone)]
pub struct ExtractProgress {
    /// Files fully copied so far.
    pub files_copied: u64,
    /// Total files to copy.
    pub files_total: u64,
    /// Bytes copied so far.
    pub bytes_copied: u64,
    /// Total bytes to copy.
    pub bytes_total: u64,
    /// The file currently being copied (relative to the source root).
    pub current: PathBuf,
}

impl ExtractProgress {
    /// Fraction complete by bytes, 0.0–1.0 (0.0 if the total is unknown).
    pub fn fraction(&self) -> f32 {
        if self.bytes_total == 0 {
            0.0
        } else {
            (self.bytes_copied as f64 / self.bytes_total as f64).min(1.0) as f32
        }
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Scan
// ──────────────────────────────────────────────────────────────────────────────

/// Walk `source` and compute the number of files and total bytes to copy.
/// Symlinks are not followed.
pub fn scan_source(source: &Path) -> Result<ExtractSummary> {
    let mut summary = ExtractSummary::default();
    for entry in WalkDir::new(source).follow_links(false) {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue, // skip unreadable entries
        };
        if entry.file_type().is_file() {
            summary.total_files += 1;
            if let Ok(meta) = entry.metadata() {
                summary.total_bytes += meta.len();
            }
        }
    }
    Ok(summary)
}

// ──────────────────────────────────────────────────────────────────────────────
// Extract
// ──────────────────────────────────────────────────────────────────────────────

/// Result of [`extract_all_verified`].
#[derive(Debug, Clone)]
pub struct ExtractReport {
    /// Totals actually copied.
    pub summary: ExtractSummary,
    /// `sha256sum -c` compatible manifest written into `dest`.
    pub manifest_path: PathBuf,
    /// `md5sum -c` compatible companion manifest written into `dest`.
    pub md5_manifest_path: PathBuf,
}

/// Copy every regular file under `source` into `dest`, preserving the relative
/// directory structure. Returns the totals actually copied.
///
/// `on_progress` is called after each file is copied. A `MANIFEST.sha256`
/// (and `MANIFEST.md5`) is written into `dest`; see [`extract_all_verified`].
pub fn extract_all<F>(source: &Path, dest: &Path, on_progress: F) -> Result<ExtractSummary>
where
    F: FnMut(ExtractProgress),
{
    extract_all_verified(source, dest, on_progress).map(|r| r.summary)
}

/// Like [`extract_all`], but hashes each file as it is streamed (SHA-256 +
/// MD5 of the bytes read from the source), writes `MANIFEST.sha256` /
/// `MANIFEST.md5` into `dest` (paths relative to `dest`), and records
/// `extract_start` / `extract_complete` audit events.
///
/// If the source itself contains a top-level `MANIFEST.sha256`, the manifests
/// are named `MANIFEST.ironkey.sha256` / `.md5` to avoid clobbering it.
pub fn extract_all_verified<F>(
    source: &Path,
    dest: &Path,
    mut on_progress: F,
) -> Result<ExtractReport>
where
    F: FnMut(ExtractProgress),
{
    let totals = scan_source(source)?;
    std::fs::create_dir_all(dest)
        .with_context(|| format!("Creating destination {}", dest.display()))?;
    crate::audit::record_default(
        "extract_start",
        serde_json::json!({
            "source": source.display().to_string(),
            "dest": dest.display().to_string(),
            "files_expected": totals.total_files,
            "bytes_expected": totals.total_bytes,
        }),
    );

    let mut files_copied: u64 = 0;
    let mut bytes_copied: u64 = 0;
    let mut entries: Vec<(PathBuf, Hashes)> = Vec::new();

    for entry in WalkDir::new(source).follow_links(false) {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let abs = entry.path();
        let rel = match abs.strip_prefix(source) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let target = dest.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Creating {}", parent.display()))?;
        }
        let hashes = copy_and_hash(abs, &target)
            .with_context(|| format!("Copying {} -> {}", abs.display(), target.display()))?;

        files_copied += 1;
        bytes_copied += hashes.bytes;
        entries.push((rel.to_path_buf(), hashes));
        on_progress(ExtractProgress {
            files_copied,
            files_total: totals.total_files,
            bytes_copied,
            bytes_total: totals.total_bytes,
            current: rel.to_path_buf(),
        });
    }

    let collides = entries
        .iter()
        .any(|(rel, _)| rel == Path::new(MANIFEST_SHA256) || rel == Path::new(MANIFEST_MD5));
    let (sha_name, md5_name) = if collides {
        ("MANIFEST.ironkey.sha256", "MANIFEST.ironkey.md5")
    } else {
        (MANIFEST_SHA256, MANIFEST_MD5)
    };
    let manifest_path = dest.join(sha_name);
    let md5_manifest_path = dest.join(md5_name);
    write_sha256_manifest(&manifest_path, &entries)?;
    write_md5_manifest(&md5_manifest_path, &entries)?;
    let manifest_sha256 = crate::evidence::hash_file(&manifest_path)
        .map(|h| h.sha256)
        .unwrap_or_default();

    crate::audit::record_default(
        "extract_complete",
        serde_json::json!({
            "source": source.display().to_string(),
            "dest": dest.display().to_string(),
            "files_copied": files_copied,
            "bytes_copied": bytes_copied,
            "manifest": manifest_path.display().to_string(),
            "manifest_sha256": manifest_sha256,
        }),
    );

    Ok(ExtractReport {
        summary: ExtractSummary {
            total_files: files_copied,
            total_bytes: bytes_copied,
        },
        manifest_path,
        md5_manifest_path,
    })
}

// ──────────────────────────────────────────────────────────────────────────────
// Tests
// ──────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_dir(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        p.push(format!("ironkey-extract-test-{}-{}", tag, nanos));
        p
    }

    fn write_file(path: &Path, contents: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(contents).unwrap();
    }

    #[test]
    fn scan_counts_files_and_bytes() {
        let src = temp_dir("scan");
        write_file(&src.join("a.txt"), b"hello");
        write_file(&src.join("sub/b.txt"), b"world!!");
        let summary = scan_source(&src).unwrap();
        assert_eq!(summary.total_files, 2);
        assert_eq!(summary.total_bytes, 5 + 7);
        std::fs::remove_dir_all(&src).ok();
    }

    #[test]
    fn extract_copies_tree_with_progress() {
        let src = temp_dir("src");
        let dst = temp_dir("dst");
        write_file(&src.join("a.txt"), b"hello");
        write_file(&src.join("nested/deep/b.bin"), &[0u8; 1000]);

        let mut updates = 0u64;
        let mut last_fraction = 0.0f32;
        let summary = extract_all(&src, &dst, |p| {
            updates += 1;
            last_fraction = p.fraction();
        })
        .unwrap();

        assert_eq!(summary.total_files, 2);
        assert_eq!(summary.total_bytes, 1005);
        assert_eq!(updates, 2);
        assert!((last_fraction - 1.0).abs() < 1e-6);

        // Files really landed in the right relative locations.
        assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(), b"hello");
        assert_eq!(
            std::fs::read(dst.join("nested/deep/b.bin")).unwrap().len(),
            1000
        );

        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&dst).ok();
    }

    #[test]
    fn extract_writes_verifiable_manifest() {
        let src = temp_dir("msrc");
        let dst = temp_dir("mdst");
        write_file(&src.join("abc.txt"), b"abc");
        write_file(&src.join("d/empty"), b"");
        let report = extract_all_verified(&src, &dst, |_| {}).unwrap();
        assert_eq!(report.manifest_path, dst.join(MANIFEST_SHA256));
        let text = std::fs::read_to_string(&report.manifest_path).unwrap();
        assert!(text.contains(
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  abc.txt\n"
        ));
        assert!(text.contains(
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  d/empty\n"
        ));
        let md5 = std::fs::read_to_string(&report.md5_manifest_path).unwrap();
        assert!(md5.contains("900150983cd24fb0d6963f7d28e17f72  abc.txt"));
        assert!(
            crate::evidence::verify_sha256_manifest(&dst, &report.manifest_path)
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&dst).ok();
    }

    #[test]
    fn progress_fraction_zero_total() {
        let p = ExtractProgress {
            files_copied: 0,
            files_total: 0,
            bytes_copied: 0,
            bytes_total: 0,
            current: PathBuf::new(),
        };
        assert_eq!(p.fraction(), 0.0);
    }
}
