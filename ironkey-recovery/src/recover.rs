//! File recovery / carving wrappers around `ddrescue`, `testdisk`, `photorec`
//! and `foremost`.
//!
//! Each tool is driven via `std::process::Command`. Where a tool emits
//! machine-parseable progress (notably `ddrescue`), we parse it and surface a
//! [`RecoverProgress`] to a caller-supplied closure; the others report
//! coarse-grained "running / done" progress since they do not emit a stable
//! percentage on stdout.

use crate::evidence::{hash_file, Hashes};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

// ──────────────────────────────────────────────────────────────────────────────
// Public types
// ──────────────────────────────────────────────────────────────────────────────

/// Which carving / imaging tool to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CarveTool {
    /// GNU ddrescue — fault-tolerant block imaging of a failing device.
    Ddrescue,
    /// photorec — signature-based file carving.
    Photorec,
    /// testdisk — partition table / filesystem recovery.
    Testdisk,
    /// foremost — header/footer based file carving.
    Foremost,
}

impl CarveTool {
    /// The external binary this tool invokes.
    pub fn binary(&self) -> &'static str {
        match self {
            CarveTool::Ddrescue => "ddrescue",
            CarveTool::Photorec => "photorec",
            CarveTool::Testdisk => "testdisk",
            CarveTool::Foremost => "foremost",
        }
    }

    /// Human-readable label.
    pub fn display_name(&self) -> &'static str {
        match self {
            CarveTool::Ddrescue => "ddrescue (disk image)",
            CarveTool::Photorec => "photorec (file carve)",
            CarveTool::Testdisk => "testdisk (partition recovery)",
            CarveTool::Foremost => "foremost (file carve)",
        }
    }

    /// Whether this tool emits parseable byte-level progress on stdout.
    pub fn has_byte_progress(&self) -> bool {
        matches!(self, CarveTool::Ddrescue)
    }
}

/// Progress update for a recovery operation.
#[derive(Debug, Clone)]
pub struct RecoverProgress {
    /// Fraction complete, 0.0–1.0. 0.0 when unknown / indeterminate.
    pub fraction: f32,
    /// Bytes recovered so far (0 if the tool does not report it).
    pub bytes_done: u64,
    /// Total bytes expected (0 if unknown).
    pub bytes_total: u64,
    /// Latest status line from the tool.
    pub message: String,
}

/// Outcome of [`run_carve_verified`].
#[derive(Debug, Clone, Default)]
pub struct CarveReport {
    /// The image file written (ddrescue only).
    pub image: Option<PathBuf>,
    /// Hashes of the acquired image (ddrescue only).
    pub image_hashes: Option<Hashes>,
    /// Hashes of the source device/file, if it was re-read after acquisition.
    pub source_hashes: Option<Hashes>,
    /// Why the source was not hashed (skipped, unreadable, ...).
    pub source_hash_note: Option<String>,
    /// `<image>.hashes.txt` report path (ddrescue only).
    pub hashes_path: Option<PathBuf>,
    /// `true` if both source and image were hashed and agree.
    pub verified: bool,
    /// Bytes of the source ddrescue could not read. They are zeros in the image.
    pub unread_bytes: u64,
}

// ──────────────────────────────────────────────────────────────────────────────
// Argument builders (pure)
// ──────────────────────────────────────────────────────────────────────────────

/// Build ddrescue args: copy `source` to `dest`, recording progress in `mapfile`.
/// ddrescue copies the healthy areas first and only then works through the bad
/// ones sector by sector. `-f` allows writing to a device.
///
/// Callers must not pass a mapfile left over from another disk: ddrescue trusts
/// it and skips whatever it marks as done.
pub fn build_ddrescue_args(source: &Path, dest: &Path, mapfile: &Path) -> Vec<String> {
    vec![
        "-f".to_string(),
        source.to_string_lossy().into_owned(),
        dest.to_string_lossy().into_owned(),
        mapfile.to_string_lossy().into_owned(),
    ]
}

/// Build photorec args for fully non-interactive carving of `source` into the
/// `dest` directory, recovering every supported file type.
pub fn build_photorec_args(source: &Path, dest: &Path) -> Vec<String> {
    vec![
        "/d".to_string(),
        dest.join("photorec").to_string_lossy().into_owned(),
        "/cmd".to_string(),
        source.to_string_lossy().into_owned(),
        "wholespace,fileopt,everything,enable,search".to_string(),
    ]
}

/// Build foremost args: carve `source` into `<dest>/foremost_<timestamp>` (`-T`
/// appends the timestamp to the `-o` name, so repeated runs do not collide and
/// the results stay inside `dest`).
pub fn build_foremost_args(source: &Path, dest: &Path) -> Vec<String> {
    vec![
        "-i".to_string(),
        source.to_string_lossy().into_owned(),
        "-o".to_string(),
        dest.join("foremost").to_string_lossy().into_owned(),
        "-T".to_string(),
    ]
}

/// Build testdisk args for an unattended, read-only scan of `source` (a whole
/// disk): `analyze` searches for lost partitions, `list` lists their files,
/// deleted ones included. Without `/cmd`, testdisk waits for a keyboard forever.
/// The result is `testdisk.log` in the working directory, which
/// [`run_carve_verified`] sets to the destination.
pub fn build_testdisk_args(source: &Path) -> Vec<String> {
    vec![
        "/log".to_string(),
        "/cmd".to_string(),
        source.to_string_lossy().into_owned(),
        "analyze,list".to_string(),
    ]
}

/// Resolve ddrescue's image + mapfile paths from the user-supplied `dest`.
///
/// * If `dest` is an existing directory (or ends in a path separator), the
///   image is `dest/<source-name>.img` (e.g. `/out/sdb1.img`).
/// * Otherwise `dest` is taken as the image file path itself.
///
/// The mapfile is always `<image>.map`.
pub fn resolve_ddrescue_paths(source: &Path, dest: &Path) -> (PathBuf, PathBuf) {
    let dest_str = dest.to_string_lossy();
    let is_dir = dest.is_dir() || dest_str.ends_with('/') || dest_str.ends_with('\\');
    let image = if is_dir {
        let name = source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "image".to_string());
        dest.join(format!("{name}.img"))
    } else {
        dest.to_path_buf()
    };
    let mut map = image.clone().into_os_string();
    map.push(".map");
    (image, PathBuf::from(map))
}

/// `image`, or `<stem>-2.<ext>`, `-3`… if it or its mapfile exists. Two disks can
/// get the same device name, and resuming from the first one's mapfile would
/// leave the second one's image wrong without any error.
fn free_image_path(image: &Path) -> PathBuf {
    let taken = |p: &Path| p.exists() || resolve_ddrescue_paths(p, p).1.exists();
    if !taken(image) {
        return image.to_path_buf();
    }
    let stem = image.file_stem().unwrap_or_default().to_string_lossy();
    let ext = image
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|n| image.with_file_name(format!("{stem}-{n}{ext}")))
        .find(|p| !taken(p))
        .expect("an unused number")
}

/// Bytes a ddrescue mapfile doesn't mark as rescued (`+`). 0 if it is unreadable.
pub fn unread_bytes(mapfile: &Path) -> u64 {
    std::fs::read_to_string(mapfile)
        .map(|text| parse_unread_bytes(&text))
        .unwrap_or(0)
}

/// Mapfile layout: `#` comments, one status line, then `position size status`.
fn parse_unread_bytes(map: &str) -> u64 {
    map.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .skip(1)
        .filter_map(|l| {
            let mut it = l.split_whitespace().skip(1);
            let size = it.next()?.strip_prefix("0x")?;
            (it.next()? != "+").then(|| u64::from_str_radix(size, 16).ok())?
        })
        .sum()
}

/// Path of the human-readable hash report written next to an image:
/// `<image>.hashes.txt`.
pub fn hashes_report_path(image: &Path) -> PathBuf {
    let mut p = image.as_os_str().to_owned();
    p.push(".hashes.txt");
    PathBuf::from(p)
}

/// Render the `<image>.hashes.txt` acquisition report.
pub fn format_hashes_report(
    tool: CarveTool,
    source: &Path,
    image: &Path,
    acquired_utc: &str,
    image_hashes: &Hashes,
    source_hashes: Option<&Hashes>,
    source_note: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str("# IronKey acquisition hash report\n");
    out.push_str(&format!("acquired_utc:  {acquired_utc}\n"));
    out.push_str(&format!("tool:          {}\n", tool.binary()));
    out.push_str(&format!("source:        {}\n", source.display()));
    out.push_str(&format!("image:         {}\n", image.display()));
    out.push_str(&format!("image_bytes:   {}\n", image_hashes.bytes));
    out.push_str(&format!("image_sha256:  {}\n", image_hashes.sha256));
    out.push_str(&format!("image_md5:     {}\n", image_hashes.md5));
    match source_hashes {
        Some(h) => {
            out.push_str(&format!("source_bytes:  {}\n", h.bytes));
            out.push_str(&format!("source_sha256: {}\n", h.sha256));
            out.push_str(&format!("source_md5:    {}\n", h.md5));
            let verdict = if h.sha256 == image_hashes.sha256 && h.md5 == image_hashes.md5 {
                "MATCH"
            } else {
                "MISMATCH (bad sectors, a changing source, or an incomplete image)"
            };
            out.push_str(&format!("verification:  {verdict}\n"));
        }
        None => {
            out.push_str(&format!(
                "source_hash:   not computed ({})\n",
                source_note.unwrap_or("skipped")
            ));
        }
    }
    out
}

/// Return the correct argument vector for `tool`.
pub fn build_args(tool: CarveTool, source: &Path, dest: &Path) -> Vec<String> {
    match tool {
        CarveTool::Ddrescue => {
            let (image, mapfile) = resolve_ddrescue_paths(source, dest);
            build_ddrescue_args(source, &image, &mapfile)
        }
        CarveTool::Photorec => build_photorec_args(source, dest),
        CarveTool::Foremost => build_foremost_args(source, dest),
        CarveTool::Testdisk => build_testdisk_args(source),
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Progress parsing (pure)
// ──────────────────────────────────────────────────────────────────────────────

/// Parse a human-readable size with a unit, e.g. `"1024 MB"`, `"3.5 GiB"`,
/// `"512 B"`, into bytes. ddrescue uses SI (1000) prefixes.
pub fn parse_size_with_unit(s: &str) -> Option<u64> {
    let s = s.trim();
    // Split numeric prefix from unit suffix.
    let split = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
    let (num_part, unit_part) = s.split_at(split);
    let value: f64 = num_part.trim().replace(',', "").parse().ok()?;
    let unit = unit_part.trim();
    let mult: f64 = match unit {
        "" | "B" => 1.0,
        "kB" | "KB" => 1_000.0,
        "MB" => 1_000_000.0,
        "GB" => 1_000_000_000.0,
        "TB" => 1_000_000_000_000.0,
        "KiB" => 1_024.0,
        "MiB" => 1_048_576.0,
        "GiB" => 1_073_741_824.0,
        "TiB" => 1_099_511_627_776.0,
        _ => return None,
    };
    Some((value * mult) as u64)
}

/// Parse a ddrescue status line, returning recovered bytes if present.
///
/// ddrescue prints lines such as:
/// ```text
/// rescued:    1024 MB,  errsize:    0 B,  current rate:   10 MB/s
/// ```
/// The `pct` field of [`RecoverProgress`] is derived from `total_bytes` when a
/// non-zero total is supplied.
pub fn parse_ddrescue_progress(line: &str, total_bytes: u64) -> Option<RecoverProgress> {
    let lower = line.to_ascii_lowercase();
    let idx = lower.find("rescued:")?;
    // Take everything after "rescued:" up to the next comma.
    let after = &line[idx + "rescued:".len()..];
    let value_str = after.split(',').next()?.trim();
    let bytes_done = parse_size_with_unit(value_str)?;
    let fraction = if total_bytes > 0 {
        (bytes_done as f64 / total_bytes as f64).min(1.0) as f32
    } else {
        0.0
    };
    Some(RecoverProgress {
        fraction,
        bytes_done,
        bytes_total: total_bytes,
        message: line.trim().to_string(),
    })
}

// ──────────────────────────────────────────────────────────────────────────────
// Runner
// ──────────────────────────────────────────────────────────────────────────────

/// Run a carving / imaging `tool`, recovering from `source` into `dest`.
///
/// `dest` must be a directory for the carving tools (photorec / foremost /
/// testdisk). For ddrescue it may be a directory (image becomes
/// `dest/<source-name>.img`) or an image file path; see
/// [`resolve_ddrescue_paths`]. The destination directory is created if missing.
///
/// `on_progress` is invoked for each status line. For ddrescue the progress is
/// byte-accurate (pass the source size as `source_size_bytes`); other tools
/// report indeterminate progress (`fraction == 0.0`) plus their latest line.
///
/// This is [`run_carve_verified`] with `hash_source = true`: ddrescue images
/// get a `<image>.hashes.txt` report and every run is audit-logged.
pub fn run_carve<F>(
    tool: CarveTool,
    source: &Path,
    dest: &Path,
    source_size_bytes: u64,
    on_progress: F,
) -> Result<()>
where
    F: FnMut(RecoverProgress),
{
    run_carve_verified(tool, source, dest, source_size_bytes, true, on_progress).map(|_| ())
}

/// Run `tool` like [`run_carve`] and return integrity details.
///
/// For ddrescue, after a successful run the image is hashed (SHA-256 + MD5)
/// and, when `hash_source` is set, the source is re-read and hashed too (set
/// it to `false` for a failing drive you do not want to stress with a second
/// full read). The results are written to `<image>.hashes.txt` and audit
/// events `carve_start` / `carve_complete` (or `carve_failed`) are recorded.
#[cfg(target_os = "linux")]
pub fn run_carve_verified<F>(
    tool: CarveTool,
    source: &Path,
    dest: &Path,
    source_size_bytes: u64,
    hash_source: bool,
    mut on_progress: F,
) -> Result<CarveReport>
where
    F: FnMut(RecoverProgress),
{
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    if let Some(parent) = dest_dir_for(tool, source, dest) {
        std::fs::create_dir_all(&parent)
            .with_context(|| format!("Creating destination {}", parent.display()))?;
    }
    let free_image;
    let dest = if tool == CarveTool::Ddrescue {
        free_image = free_image_path(&resolve_ddrescue_paths(source, dest).0);
        &free_image
    } else {
        dest
    };

    let args = build_args(tool, source, dest);
    log::info!("Running {} {:?}", tool.binary(), args);
    crate::audit::record_default(
        "carve_start",
        serde_json::json!({
            "tool": tool.binary(),
            "source": source.display().to_string(),
            "dest": dest.display().to_string(),
            "args": args,
        }),
    );

    let mut command = Command::new(tool.binary());
    if tool == CarveTool::Testdisk {
        // testdisk writes its log to the working directory and needs a TERM.
        command.current_dir(dest).env("TERM", "xterm");
    }
    // No keyboard, so a tool that prompts fails instead of hanging. stderr goes
    // to the journal: nothing reads it here, and a full pipe would block.
    let mut child = command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .with_context(|| format!("Failed to spawn {} (is it installed?)", tool.binary()))?;

    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            let line = match line {
                Ok(l) => l,
                Err(_) => break,
            };
            if tool.has_byte_progress() {
                if let Some(p) = parse_ddrescue_progress(&line, source_size_bytes) {
                    on_progress(p);
                    continue;
                }
            }
            on_progress(RecoverProgress {
                fraction: 0.0,
                bytes_done: 0,
                bytes_total: source_size_bytes,
                message: line,
            });
        }
    }

    let status = child.wait().context("Waiting for recovery tool")?;
    if !status.success() {
        crate::audit::record_default(
            "carve_failed",
            serde_json::json!({
                "tool": tool.binary(),
                "source": source.display().to_string(),
                "dest": dest.display().to_string(),
                "status": status.to_string(),
            }),
        );
        bail!("{} exited with {}", tool.binary(), status);
    }

    let mut report = CarveReport::default();
    if tool == CarveTool::Ddrescue {
        let (image, map) = resolve_ddrescue_paths(source, dest);
        report.unread_bytes = unread_bytes(&map);
        on_progress(RecoverProgress {
            fraction: 1.0,
            bytes_done: source_size_bytes,
            bytes_total: source_size_bytes,
            message: format!("Hashing image {}", image.display()),
        });
        let image_hashes = hash_file(&image)?;
        if report.unread_bytes > 0 {
            // It can't match, and a failing drive shouldn't be read again.
            report.source_hash_note = Some(format!(
                "{} bytes of the source could not be read",
                report.unread_bytes
            ));
        } else if hash_source {
            on_progress(RecoverProgress {
                fraction: 1.0,
                bytes_done: source_size_bytes,
                bytes_total: source_size_bytes,
                message: format!("Hashing source {}", source.display()),
            });
            match hash_file(source) {
                Ok(h) => report.source_hashes = Some(h),
                Err(e) => report.source_hash_note = Some(format!("unreadable: {e:#}")),
            }
        } else {
            report.source_hash_note = Some("skipped by caller".to_string());
        }
        report.verified = report
            .source_hashes
            .as_ref()
            .is_some_and(|s| s.sha256 == image_hashes.sha256 && s.md5 == image_hashes.md5);

        let hashes_path = hashes_report_path(&image);
        let text = format_hashes_report(
            tool,
            source,
            &image,
            &crate::audit::utc_now_rfc3339(),
            &image_hashes,
            report.source_hashes.as_ref(),
            report.source_hash_note.as_deref(),
        );
        std::fs::write(&hashes_path, text)
            .with_context(|| format!("Writing {}", hashes_path.display()))?;

        report.image = Some(image);
        report.image_hashes = Some(image_hashes);
        report.hashes_path = Some(hashes_path);
    }

    crate::audit::record_default(
        "carve_complete",
        serde_json::json!({
            "tool": tool.binary(),
            "source": source.display().to_string(),
            "dest": dest.display().to_string(),
            "image": report.image.as_ref().map(|p| p.display().to_string()),
            "image_hashes": report.image_hashes,
            "source_hashes": report.source_hashes,
            "source_hash_note": report.source_hash_note,
            "hashes_report": report.hashes_path.as_ref().map(|p| p.display().to_string()),
            "verified": report.verified,
            "unread_bytes": report.unread_bytes,
        }),
    );
    Ok(report)
}

#[cfg(target_os = "linux")]
fn dest_dir_for(tool: CarveTool, source: &Path, dest: &Path) -> Option<PathBuf> {
    match tool {
        // ddrescue writes an image file; ensure its parent exists.
        CarveTool::Ddrescue => resolve_ddrescue_paths(source, dest)
            .0
            .parent()
            .map(|p| p.to_path_buf()),
        // the carvers write into a directory.
        _ => Some(dest.to_path_buf()),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run_carve_verified<F>(
    _tool: CarveTool,
    _source: &Path,
    _dest: &Path,
    _source_size_bytes: u64,
    _hash_source: bool,
    _on_progress: F,
) -> Result<CarveReport>
where
    F: FnMut(RecoverProgress),
{
    bail!("Recovery tooling is only supported on Linux");
}

// ──────────────────────────────────────────────────────────────────────────────
// Tests
// ──────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn size_parsing() {
        assert_eq!(parse_size_with_unit("512 B"), Some(512));
        assert_eq!(parse_size_with_unit("1024 B"), Some(1024));
        assert_eq!(parse_size_with_unit("1 kB"), Some(1_000));
        assert_eq!(parse_size_with_unit("1 MB"), Some(1_000_000));
        assert_eq!(parse_size_with_unit("1 MiB"), Some(1_048_576));
        assert_eq!(parse_size_with_unit("2 GB"), Some(2_000_000_000));
        assert_eq!(parse_size_with_unit("garbage"), None);
    }

    #[test]
    fn ddrescue_progress_parses() {
        let line = "rescued:    1024 MB,  errsize:    0 B,  current rate:   10 MB/s";
        let p = parse_ddrescue_progress(line, 2_000_000_000).unwrap();
        assert_eq!(p.bytes_done, 1_024_000_000);
        assert!((p.fraction - 0.512).abs() < 1e-3);
    }

    #[test]
    fn ddrescue_progress_unknown_total() {
        let line = "rescued:    500 MB,  errsize:    0 B";
        let p = parse_ddrescue_progress(line, 0).unwrap();
        assert_eq!(p.bytes_done, 500_000_000);
        assert_eq!(p.fraction, 0.0);
    }

    #[test]
    fn ddrescue_progress_none_on_other_lines() {
        assert!(parse_ddrescue_progress("GNU ddrescue 1.27", 1000).is_none());
    }

    #[test]
    fn ddrescue_args_include_mapfile() {
        let args = build_ddrescue_args(
            &PathBuf::from("/dev/sdb"),
            &PathBuf::from("/out/img.dd"),
            &PathBuf::from("/out/img.map"),
        );
        assert_eq!(args, ["-f", "/dev/sdb", "/out/img.dd", "/out/img.map"]);
    }

    #[test]
    fn a_new_image_never_reuses_an_old_mapfile() {
        let dir = std::env::temp_dir().join(format!("ik-free-image-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let image = dir.join("sdb.img");
        assert_eq!(free_image_path(&image), image);
        // The map alone is enough: it is what makes ddrescue skip data.
        std::fs::write(dir.join("sdb.img.map"), "old").unwrap();
        assert_eq!(free_image_path(&image), dir.join("sdb-2.img"));
        std::fs::write(dir.join("sdb-2.img"), "x").unwrap();
        assert_eq!(free_image_path(&image), dir.join("sdb-3.img"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unread_bytes_from_a_mapfile() {
        let map = "# Mapfile. Created by GNU ddrescue\n# current_pos  status  pass\n\
                   0x00927E00     +               1\n#      pos        size  status\n\
                   0x00000000  0x00927000  +\n0x00927000  0x00000200  -\n\
                   0x00927200  0x00000C00  /\n0x00927E00  0x00000200  -\n\
                   0x00928000  0x026D8000  +\n";
        assert_eq!(parse_unread_bytes(map), 0x200 + 0xC00 + 0x200);
        assert_eq!(parse_unread_bytes(""), 0);
    }

    #[test]
    fn foremost_args() {
        let args = build_foremost_args(&PathBuf::from("/dev/sdb1"), &PathBuf::from("/out"));
        assert_eq!(args, vec!["-i", "/dev/sdb1", "-o", "/out/foremost", "-T"]);
    }

    #[test]
    fn photorec_args_nonineractive() {
        let args = build_photorec_args(&PathBuf::from("/dev/sdb1"), &PathBuf::from("/out"));
        assert_eq!(args[0], "/d");
        assert_eq!(args[1], "/out/photorec");
        assert!(args.iter().any(|a| a == "/cmd"));
        assert!(args.iter().any(|a| a.contains("search")));
    }

    #[test]
    fn ddrescue_paths_for_file_and_dir() {
        let (img, map) =
            resolve_ddrescue_paths(&PathBuf::from("/dev/sdb"), &PathBuf::from("/out/case1.dd"));
        assert_eq!(img, PathBuf::from("/out/case1.dd"));
        assert_eq!(map, PathBuf::from("/out/case1.dd.map"));

        let dir = std::env::temp_dir();
        let (img, map) = resolve_ddrescue_paths(&PathBuf::from("/dev/sdb1"), &dir);
        assert_eq!(img, dir.join("sdb1.img"));
        assert_eq!(map, dir.join("sdb1.img.map"));

        // A folder that doesn't exist yet, as the Recovery panel passes it.
        let missing = Path::new("/no-such-dir/recovered").join("");
        let (img_new, _) = resolve_ddrescue_paths(Path::new("/dev/sdb1"), &missing);
        assert_eq!(img_new, Path::new("/no-such-dir/recovered/sdb1.img"));

        let args = build_args(CarveTool::Ddrescue, &PathBuf::from("/dev/sdb1"), &dir);
        assert_eq!(args[2], dir.join("sdb1.img").to_string_lossy());
        assert_eq!(args[3], dir.join("sdb1.img.map").to_string_lossy());
        assert_eq!(hashes_report_path(&img), dir.join("sdb1.img.hashes.txt"));
    }

    #[test]
    fn testdisk_args_are_unattended() {
        let args = build_testdisk_args(Path::new("/dev/sdb"));
        assert_eq!(args, vec!["/log", "/cmd", "/dev/sdb", "analyze,list"]);
    }

    #[test]
    fn hashes_report_match_and_missing() {
        let h = Hashes {
            sha256: "aa".into(),
            md5: "bb".into(),
            bytes: 3,
        };
        let src = Path::new("/dev/sdb");
        let img = Path::new("/out/sdb.img");
        let txt = format_hashes_report(CarveTool::Ddrescue, src, img, "T", &h, Some(&h), None);
        assert!(txt.contains("image_sha256:  aa"));
        assert!(txt.contains("source_md5:    bb"));
        assert!(txt.contains("verification:  MATCH"));

        let other = Hashes {
            sha256: "cc".into(),
            ..h.clone()
        };
        let txt = format_hashes_report(CarveTool::Ddrescue, src, img, "T", &h, Some(&other), None);
        assert!(txt.contains("MISMATCH"));

        let txt = format_hashes_report(CarveTool::Ddrescue, src, img, "T", &h, None, Some("busy"));
        assert!(txt.contains("not computed (busy)"));
    }

    #[test]
    fn tool_metadata() {
        assert_eq!(CarveTool::Ddrescue.binary(), "ddrescue");
        assert!(CarveTool::Ddrescue.has_byte_progress());
        assert!(!CarveTool::Photorec.has_byte_progress());
    }
}
