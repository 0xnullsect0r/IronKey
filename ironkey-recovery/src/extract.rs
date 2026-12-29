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
    /// Files and folders that could not be copied.
    pub failed: u64,
    /// Symbolic links, which are listed in the report but not recreated.
    pub links: u64,
}

/// Lists what was not copied, and why. Written only when there is something.
pub const NOT_COPIED: &str = "NOT-COPIED.txt";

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
    /// Where the files are: the requested folder, or a new `extract-N` inside
    /// it if that already holds an earlier extraction.
    pub dest: PathBuf,
}

/// Pick a folder that doesn't mix two extractions: the default destination is
/// the same for every disk, so a second one would replace the first one's files.
fn free_dest(dest: &Path) -> PathBuf {
    let used = |d: &Path| d.join(MANIFEST_SHA256).exists() || d.join(NOT_COPIED).exists();
    if !used(dest) {
        return dest.to_path_buf();
    }
    (2..)
        .map(|n| dest.join(format!("extract-{n}")))
        .find(|d| !d.exists())
        .expect("an unused number")
}

/// Would every further file fail the same way (destination full or read-only)?
fn dest_is_unusable(e: &anyhow::Error) -> bool {
    use std::io::ErrorKind::{QuotaExceeded, ReadOnlyFilesystem, StorageFull};
    e.chain()
        .filter_map(|c| c.downcast_ref::<std::io::Error>())
        .any(|io| matches!(io.kind(), StorageFull | ReadOnlyFilesystem | QuotaExceeded))
}

/// Copy one file, creating its folder. What could be read of a file that fails
/// part-way is kept as `<name>.partial`, so it can't pass for the whole file.
fn copy_one(abs: &Path, target: &Path) -> Result<Hashes> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Creating {}", parent.display()))?;
    }
    copy_and_hash(abs, target).inspect_err(|_| {
        if target.exists() {
            let mut partial = target.as_os_str().to_os_string();
            partial.push(".partial");
            let _ = std::fs::rename(target, partial);
        }
    })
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
/// A file or folder that can't be read never stops the extraction: it is counted
/// in [`ExtractSummary::failed`] and listed in [`NOT_COPIED`], and the rest is
/// still copied. Only a destination that is full or read-only ends it early.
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
    std::fs::read_dir(source).with_context(|| format!("Reading {}", source.display()))?;
    if dest.starts_with(source) {
        anyhow::bail!(
            "The destination {} is inside the source {}",
            dest.display(),
            source.display()
        );
    }
    let totals = scan_source(source)?;
    let dest = &free_dest(dest);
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

    let mut not_copied: Vec<String> = Vec::new();
    let (mut failed, mut links) = (0u64, 0u64);

    for entry in WalkDir::new(source).follow_links(false) {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                failed += 1;
                let path = e.path().unwrap_or(source).display().to_string();
                not_copied.push(format!("FAILED  {path}: {e}"));
                continue;
            }
        };
        let abs = entry.path();
        let Ok(rel) = abs.strip_prefix(source) else {
            continue;
        };
        if entry.path_is_symlink() {
            links += 1;
            let to = std::fs::read_link(abs).unwrap_or_default();
            not_copied.push(format!("LINK    {} -> {}", rel.display(), to.display()));
            continue;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let hashes = match copy_one(abs, &dest.join(rel)) {
            Ok(h) => h,
            Err(e) if dest_is_unusable(&e) => {
                return Err(e.context(format!(
                    "Stopped after {files_copied} of {} files",
                    totals.total_files
                )));
            }
            Err(e) => {
                failed += 1;
                not_copied.push(format!("FAILED  {}: {e:#}", rel.display()));
                continue;
            }
        };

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
    if !not_copied.is_empty() {
        let text = format!(
            "Not copied from {}: {failed} failed, {links} symbolic links.\n\
             What could be read of a failed file is saved as <name>.partial.\n\
             For a failing drive, make an image with ddrescue and extract from that.\n\n{}\n",
            source.display(),
            not_copied.join("\n")
        );
        std::fs::write(dest.join(NOT_COPIED), text)
            .with_context(|| format!("Writing {NOT_COPIED}"))?;
    }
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
            "failed": failed,
            "links_not_copied": links,
            "manifest": manifest_path.display().to_string(),
            "manifest_sha256": manifest_sha256,
        }),
    );

    Ok(ExtractReport {
        summary: ExtractSummary {
            total_files: files_copied,
            total_bytes: bytes_copied,
            failed,
            links,
        },
        manifest_path,
        md5_manifest_path,
        dest: dest.clone(),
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

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_copied_does_not_stop_the_rest() {
        let src = temp_dir("bad-src");
        let dst = temp_dir("bad-dst");
        write_file(&src.join("a.txt"), b"first");
        write_file(&src.join("m/blocked.txt"), b"middle");
        write_file(&src.join("z.txt"), b"last");
        std::os::unix::fs::symlink("a.txt", src.join("link")).unwrap();
        // A file where the folder `m` must go makes just that copy fail, and
        // unlike permissions it does so for root too.
        write_file(&dst.join("m"), b"in the way");

        let r = extract_all_verified(&src, &dst, |_| {}).unwrap();
        assert_eq!((r.summary.total_files, r.summary.failed), (2, 1));
        assert_eq!(r.summary.links, 1);
        assert_eq!(std::fs::read(dst.join("z.txt")).unwrap(), b"last");
        let list = std::fs::read_to_string(dst.join(NOT_COPIED)).unwrap();
        assert!(list.contains("FAILED  m/blocked.txt"), "{list}");
        assert!(list.contains("LINK    link -> a.txt"), "{list}");
        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&dst).ok();
    }

    #[test]
    fn a_second_extraction_keeps_the_first() {
        let (one, two, dst) = (temp_dir("one"), temp_dir("two"), temp_dir("both"));
        write_file(&one.join("a.txt"), b"disk one");
        write_file(&two.join("a.txt"), b"disk two");
        extract_all(&one, &dst, |_| {}).unwrap();
        let r = extract_all_verified(&two, &dst, |_| {}).unwrap();
        assert_eq!(r.dest, dst.join("extract-2"));
        assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(), b"disk one");
        assert_eq!(std::fs::read(r.dest.join("a.txt")).unwrap(), b"disk two");
        for d in [&one, &two, &dst] {
            std::fs::remove_dir_all(d).ok();
        }
    }

    #[test]
    fn missing_source_or_nested_destination_is_an_error() {
        let src = temp_dir("nested");
        write_file(&src.join("a.txt"), b"x");
        assert!(extract_all(&src, &src.join("out"), |_| {}).is_err());
        assert!(extract_all(&src.join("nope"), &temp_dir("unused"), |_| {}).is_err());
        std::fs::remove_dir_all(&src).ok();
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
