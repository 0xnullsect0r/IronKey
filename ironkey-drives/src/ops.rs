//! Disk partition operations: format, clone, and wipe.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

// ──────────────────────────────────────────────────────────────────────────────
// Public types
// ──────────────────────────────────────────────────────────────────────────────

/// Options for formatting a partition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormatOpts {
    /// Target filesystem type
    pub fs_type: FormatFsType,
    /// Optional filesystem label
    pub label: Option<String>,
}

/// Filesystem types supported for formatting.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum FormatFsType {
    Ext4,
    Fat32,
    ExFat,
    Ntfs,
    Btrfs,
    Xfs,
}

impl FormatFsType {
    pub fn mkfs_binary(&self) -> &'static str {
        match self {
            Self::Ext4 => "mkfs.ext4",
            Self::Fat32 => "mkfs.fat",
            Self::ExFat => "mkfs.exfat",
            Self::Ntfs => "mkfs.ntfs",
            Self::Btrfs => "mkfs.btrfs",
            Self::Xfs => "mkfs.xfs",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Ext4 => "ext4",
            Self::Fat32 => "FAT32",
            Self::ExFat => "exFAT",
            Self::Ntfs => "NTFS",
            Self::Btrfs => "btrfs",
            Self::Xfs => "XFS",
        }
    }
}

/// Progress update for a long-running disk operation.
#[derive(Debug, Clone)]
pub struct CloneProgress {
    /// Bytes transferred so far
    pub bytes_done: u64,
    /// Total bytes to transfer (0 if unknown)
    pub bytes_total: u64,
    /// Current transfer rate in bytes per second
    pub rate_bps: u64,
    /// Estimated seconds remaining (None if unknown)
    pub eta_secs: Option<u64>,
}

impl CloneProgress {
    /// Returns a fraction 0.0–1.0, or 0.0 if total is unknown.
    pub fn fraction(&self) -> f32 {
        if self.bytes_total == 0 {
            0.0
        } else {
            (self.bytes_done as f64 / self.bytes_total as f64) as f32
        }
    }
}

/// Secure wipe mode.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum WipeMode {
    /// Single-pass zero fill (fast)
    Zeros,
    /// Single-pass random data (better for HDDs)
    Random,
    /// DoD 5220.22-M three-pass wipe
    Dod3Pass,
}

// ──────────────────────────────────────────────────────────────────────────────
// Safety validation
// ──────────────────────────────────────────────────────────────────────────────

/// Pure, side-effect-free check that `path` has the *shape* of a legitimate
/// device node path. This does NOT touch the filesystem, so it is safe to unit
/// test. It rejects:
///   * paths that are not valid UTF-8 (all real device nodes are ASCII)
///   * anything not rooted at `/dev/`
///   * the bare `/dev/` directory itself
///   * path traversal (`..`) and interior NUL bytes
///   * any leading `-` on the node name (which could be mistaken for an option
///     by the tools we shell out to)
fn is_valid_device_path(path: &Path) -> bool {
    let s = match path.to_str() {
        Some(s) => s,
        None => return false,
    };
    if !s.starts_with("/dev/") {
        return false;
    }
    // Must have an actual node name after the prefix.
    let rest = &s[5..];
    if rest.is_empty() {
        return false;
    }
    if s.contains('\0') || s.split('/').any(|c| c == "..") {
        return false;
    }
    // The final component must not look like a command-line option.
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        if name.starts_with('-') || name.is_empty() {
            return false;
        }
    } else {
        return false;
    }
    true
}

/// Validate that `path` is a real block device under `/dev/` before any
/// destructive operation. Returns a descriptive error instead of proceeding
/// against a regular file, directory, or non-existent path.
fn validate_block_device(path: &Path) -> Result<()> {
    if !is_valid_device_path(path) {
        anyhow::bail!(
            "Refusing to operate on {:?}: not a valid /dev block device path",
            path
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        let md = std::fs::metadata(path)
            .with_context(|| format!("Cannot stat device {}", path.display()))?;
        if !md.file_type().is_block_device() {
            anyhow::bail!(
                "Refusing to operate on {}: not a block device",
                path.display()
            );
        }
    }
    Ok(())
}

/// Is `path` on the disk IronKey booted from? The other partitions of that disk
/// aren't in use, but erasing one can leave the stick unbootable.
fn is_own_stick(path: &Path) -> bool {
    let class = Path::new("/sys/class/block");
    let Some(medium) = std::fs::read_to_string("/proc/mounts").ok().and_then(|m| {
        m.lines().find_map(|l| {
            let mut it = l.split_whitespace();
            let dev = it.next()?;
            (it.next()? == "/run/live/medium").then(|| dev.to_string())
        })
    }) else {
        return false;
    };
    let name = |p: &Path| {
        let real = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        real.file_name().map(|n| n.to_string_lossy().into_owned())
    };
    let (Some(medium), Some(target)) = (name(Path::new(&medium)), name(path)) else {
        return false;
    };
    let own = backing_disks(class, &medium);
    backing_disks(class, &target)
        .iter()
        .any(|d| own.contains(d))
}

/// Whole disks behind block device `name`: a partition's disk, or, for a
/// device-mapper node (LVM, or an ISO started by Ventoy), those of its slaves.
fn backing_disks(class: &Path, name: &str) -> Vec<String> {
    let Ok(sys) = std::fs::canonicalize(class.join(name)) else {
        return vec![name.to_string()];
    };
    if sys.join("partition").exists() {
        let disk = sys.parent().and_then(|p| p.file_name());
        return disk
            .map(|d| d.to_string_lossy().into_owned())
            .into_iter()
            .collect();
    }
    let slaves: Vec<String> = std::fs::read_dir(sys.join("slaves"))
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|e| backing_disks(class, &e.file_name().to_string_lossy()))
        .collect();
    if slaves.is_empty() {
        vec![name.to_string()]
    } else {
        slaves
    }
}

/// Refuse if `path` is in use: mounted, holding a mounted partition, or part of
/// an active LVM, RAID or unlocked encrypted volume. Every destructive operation goes through this.
pub fn ensure_not_in_use(path: &Path) -> Result<()> {
    let dev = path.to_string_lossy();
    if is_own_stick(path) {
        anyhow::bail!("{} is the stick IronKey is running from", path.display());
    }
    if let Ok(content) = std::fs::read_to_string("/proc/mounts") {
        for line in content.lines() {
            let mut parts = line.split_whitespace();
            if parts.next() == Some(dev.as_ref()) {
                let mp = parts.next().unwrap_or("<unknown>");
                anyhow::bail!("{} is mounted at {}; unmount it first", path.display(), mp);
            }
        }
    }
    // An exclusive open of a block device fails with EBUSY while the kernel
    // uses it or, for a whole disk, any of its partitions.
    #[cfg(target_os = "linux")]
    {
        use nix::errno::Errno;
        use nix::fcntl::OFlag;
        use std::os::unix::fs::OpenOptionsExt;
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(OFlag::O_EXCL.bits())
            .open(path);
        if let Err(e) = opened {
            if e.raw_os_error() == Some(Errno::EBUSY as i32) {
                anyhow::bail!(
                    "{} is in use: a partition on it is mounted, or it is unlocked or belongs \
                     to an active LVM or RAID volume",
                    path.display()
                );
            }
        }
    }
    Ok(())
}

/// Build the argument vector (everything after the `mkfs.*` binary itself) for
/// a format operation. Kept as a pure function so argv construction can be unit
/// tested and so no user-controlled string is ever interpolated into a shell.
fn build_format_argv(fs_type: &FormatFsType, label: Option<&str>, device: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();

    if let Some(label) = label {
        match fs_type {
            FormatFsType::Ext4 | FormatFsType::Btrfs | FormatFsType::Xfs | FormatFsType::Ntfs => {
                args.push("-L".into());
                args.push(label.into());
            }
            FormatFsType::Fat32 | FormatFsType::ExFat => {
                args.push("-n".into());
                args.push(label.into());
            }
        }
    }

    // Force / suppress interactive prompts.
    match fs_type {
        FormatFsType::Ext4 => args.push("-F".into()),
        // -Q: quick format. -F: mkntfs refuses a whole disk (no partition
        // table) without it.
        FormatFsType::Ntfs => args.extend(["-Q".into(), "-F".into()]),
        FormatFsType::Btrfs | FormatFsType::Xfs => args.push("-f".into()),
        // -F 32: mkfs.fat otherwise picks FAT12/16 on small volumes.
        // -I: allow a whole disk.
        FormatFsType::Fat32 => args.extend(["-F".into(), "32".into(), "-I".into()]),
        FormatFsType::ExFat => {}
    }

    args.push(device.as_os_str().to_os_string());
    args
}

// ──────────────────────────────────────────────────────────────────────────────
// Operations
// ──────────────────────────────────────────────────────────────────────────────

/// Format `device_path` with the given filesystem options.
///
/// Requires root. The device **must** be unmounted before calling; this is
/// enforced defensively. `device_path` is validated to be a real `/dev` block
/// device before anything destructive happens.
pub fn format_partition(device_path: &Path, opts: &FormatOpts) -> Result<()> {
    validate_block_device(device_path)?;
    ensure_not_in_use(device_path)?;

    let binary = opts.fs_type.mkfs_binary();
    let mut cmd = Command::new(binary);
    cmd.args(build_format_argv(
        &opts.fs_type,
        opts.label.as_deref(),
        device_path,
    ));

    log::info!("Running: {:?}", cmd);
    let output = cmd
        .output()
        .with_context(|| format!("Failed to run {}", binary))?;

    if !output.status.success() {
        // Show the tool's own reason (e.g. "too small") if it gave one.
        let stderr = String::from_utf8_lossy(&output.stderr);
        let reason = stderr
            .lines()
            .map(str::trim)
            .find(|l| l.to_ascii_lowercase().contains("error"))
            .or_else(|| stderr.lines().map(str::trim).rfind(|l| !l.is_empty()))
            .unwrap_or("no reason given");
        anyhow::bail!("{} ({}): {}", binary, output.status, reason);
    }
    Ok(())
}

/// Clone `source` partition to `destination` using block-level copy.
///
/// Calls a closure with progress updates. Both devices must be accessible;
/// the destination must be at least as large as the source.
pub fn clone_partition<F>(source: &Path, dest: &Path, mut on_progress: F) -> Result<()>
where
    F: FnMut(CloneProgress),
{
    use std::io::{Read, Write};
    use std::time::Instant;

    validate_block_device(source)?;
    validate_block_device(dest)?;
    ensure_not_in_use(dest)?;

    // Never allow a clone to target its own source — that would silently
    // destroy the data being copied.
    let same = match (std::fs::canonicalize(source), std::fs::canonicalize(dest)) {
        (Ok(a), Ok(b)) => a == b,
        _ => source == dest,
    };
    if same {
        anyhow::bail!(
            "Source and destination are the same device ({})",
            source.display()
        );
    }

    // Refuse to clone onto a destination that is smaller than the source; doing
    // so would truncate the image and produce a corrupt copy.
    let source_size_opt = get_block_device_size(source);
    if let (Some(s), Some(d)) = (source_size_opt, get_block_device_size(dest)) {
        if d < s {
            anyhow::bail!(
                "Destination {} ({} bytes) is smaller than source {} ({} bytes)",
                dest.display(),
                d,
                source.display(),
                s
            );
        }
    }
    let source_size = source_size_opt.unwrap_or(0);

    let mut src = std::fs::File::open(source)
        .with_context(|| format!("Opening source {}", source.display()))?;
    let mut dst = std::fs::OpenOptions::new()
        .write(true)
        .open(dest)
        .with_context(|| format!("Opening destination {}", dest.display()))?;

    const BUF_SIZE: usize = 4 * 1024 * 1024; // 4 MiB blocks
    let mut buf = vec![0u8; BUF_SIZE];
    let mut bytes_done: u64 = 0;
    let start = Instant::now();

    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
        bytes_done += n as u64;

        let elapsed = start.elapsed().as_secs_f64().max(0.001);
        let rate_bps = (bytes_done as f64 / elapsed) as u64;
        let eta_secs = if rate_bps > 0 && source_size > bytes_done {
            Some((source_size - bytes_done) / rate_bps)
        } else {
            None
        };

        on_progress(CloneProgress {
            bytes_done,
            bytes_total: source_size,
            rate_bps,
            eta_secs,
        });
    }

    dst.flush()?;
    // Ensure the copied data is actually on the destination medium, not just in
    // the kernel page cache — essential for a forensic clone.
    dst.sync_all()
        .with_context(|| format!("Syncing destination {}", dest.display()))?;
    Ok(())
}

/// Securely wipe `device_path` using the given `WipeMode`.
///
/// `device_path` is validated to be a real `/dev` block device and must not be
/// mounted.
pub fn wipe_partition<F>(device_path: &Path, mode: WipeMode, mut on_progress: F) -> Result<()>
where
    F: FnMut(CloneProgress),
{
    validate_block_device(device_path)?;
    ensure_not_in_use(device_path)?;
    match mode {
        WipeMode::Zeros => wipe_with_fill(device_path, 0x00, &mut on_progress),
        WipeMode::Random => wipe_with_random(device_path, &mut on_progress),
        WipeMode::Dod3Pass => {
            wipe_with_fill(device_path, 0x00, &mut on_progress)?;
            wipe_with_fill(device_path, 0xFF, &mut on_progress)?;
            wipe_with_random(device_path, &mut on_progress)
        }
    }
}

fn wipe_with_fill<F>(device_path: &Path, byte: u8, on_progress: &mut F) -> Result<()>
where
    F: FnMut(CloneProgress),
{
    use std::io::Write;
    use std::time::Instant;

    // Refuse to "wipe" a device whose size we cannot determine — otherwise the
    // loop below would exit immediately and silently report success without
    // overwriting anything.
    let device_size = get_block_device_size(device_path).with_context(|| {
        format!(
            "Cannot determine size of {}; refusing to wipe",
            device_path.display()
        )
    })?;
    if device_size == 0 {
        anyhow::bail!(
            "Device {} reports zero size; refusing to wipe",
            device_path.display()
        );
    }
    let mut dst = std::fs::OpenOptions::new()
        .write(true)
        .open(device_path)
        .with_context(|| format!("Opening {} for wipe", device_path.display()))?;

    const BUF_SIZE: usize = 4 * 1024 * 1024;
    let buf = vec![byte; BUF_SIZE];
    let mut bytes_done: u64 = 0;
    let start = Instant::now();

    loop {
        let remaining = device_size.saturating_sub(bytes_done);
        if remaining == 0 {
            break;
        }
        let to_write = (remaining as usize).min(BUF_SIZE);
        match dst.write(&buf[..to_write]) {
            Ok(0) => break,
            Ok(n) => bytes_done += n as u64,
            Err(e) if e.kind() == std::io::ErrorKind::WriteZero => break,
            Err(e) => return Err(e.into()),
        }

        let elapsed = start.elapsed().as_secs_f64().max(0.001);
        let rate_bps = (bytes_done as f64 / elapsed) as u64;
        on_progress(CloneProgress {
            bytes_done,
            bytes_total: device_size,
            rate_bps,
            eta_secs: remaining.checked_div(rate_bps),
        });
    }
    dst.flush()?;
    dst.sync_all()
        .with_context(|| format!("Syncing {} after wipe", device_path.display()))?;
    Ok(())
}

fn wipe_with_random<F>(device_path: &Path, on_progress: &mut F) -> Result<()>
where
    F: FnMut(CloneProgress),
{
    use std::io::{Read, Write};
    use std::time::Instant;

    let device_size = get_block_device_size(device_path).with_context(|| {
        format!(
            "Cannot determine size of {}; refusing to wipe",
            device_path.display()
        )
    })?;
    if device_size == 0 {
        anyhow::bail!(
            "Device {} reports zero size; refusing to wipe",
            device_path.display()
        );
    }
    let mut urandom =
        std::fs::File::open("/dev/urandom").context("Opening /dev/urandom for random wipe")?;
    let mut dst = std::fs::OpenOptions::new()
        .write(true)
        .open(device_path)
        .with_context(|| format!("Opening {} for random wipe", device_path.display()))?;

    const BUF_SIZE: usize = 4 * 1024 * 1024;
    let mut buf = vec![0u8; BUF_SIZE];
    let mut bytes_done: u64 = 0;
    let start = Instant::now();

    loop {
        let remaining = device_size.saturating_sub(bytes_done);
        if remaining == 0 {
            break;
        }
        let to_read = (remaining as usize).min(BUF_SIZE);
        urandom.read_exact(&mut buf[..to_read])?;
        match dst.write(&buf[..to_read]) {
            Ok(0) => break,
            Ok(n) => bytes_done += n as u64,
            Err(e) if e.kind() == std::io::ErrorKind::WriteZero => break,
            Err(e) => return Err(e.into()),
        }

        let elapsed = start.elapsed().as_secs_f64().max(0.001);
        let rate_bps = (bytes_done as f64 / elapsed) as u64;
        on_progress(CloneProgress {
            bytes_done,
            bytes_total: device_size,
            rate_bps,
            eta_secs: remaining.checked_div(rate_bps),
        });
    }
    dst.flush()?;
    dst.sync_all()
        .with_context(|| format!("Syncing {} after random wipe", device_path.display()))?;
    Ok(())
}

/// Read block device size from `/sys/block/<name>/size` (in 512-byte sectors).
fn get_block_device_size(device_path: &Path) -> Option<u64> {
    // Try sysfs first
    let name = device_path.file_name()?.to_string_lossy().to_string();
    let sysfs_size = Path::new("/sys/block").join(&name).join("size");
    if let Some(s) = std::fs::read_to_string(&sysfs_size)
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
    {
        return Some(s * 512);
    }

    // Fall back to BLKGETSIZE64 ioctl
    #[cfg(target_os = "linux")]
    {
        use std::fs::File;
        use std::os::unix::io::AsRawFd;
        const BLKGETSIZE64: u64 = 0x80081272;
        let file = File::open(device_path).ok()?;
        let fd = file.as_raw_fd();
        let mut size: u64 = 0;
        let ret =
            unsafe { libc_ioctl_u64(fd, BLKGETSIZE64, &mut size as *mut u64 as *mut LibcCVoid) };
        if ret == 0 {
            Some(size)
        } else {
            None
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
unsafe fn libc_ioctl_u64(fd: std::os::unix::io::RawFd, request: u64, arg: *mut LibcCVoid) -> i32 {
    extern "C" {
        fn ioctl(fd: std::ffi::c_int, request: u64, ...) -> std::ffi::c_int;
    }
    ioctl(fd, request, arg)
}

#[cfg(target_os = "linux")]
type LibcCVoid = std::ffi::c_void;

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn backing_disk_of_partitions_and_mapped_devices() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("ik-sysfs-{}", std::process::id()));
        let (dev, class) = (root.join("devices"), root.join("class"));
        for d in ["sdb/sdb1", "sdb/sdb2", "dm-0/slaves", "sda"] {
            std::fs::create_dir_all(dev.join(d)).unwrap();
        }
        std::fs::write(dev.join("sdb/sdb1/partition"), "1").unwrap();
        std::fs::write(dev.join("sdb/sdb2/partition"), "2").unwrap();
        std::fs::create_dir_all(&class).unwrap();
        for (n, d) in [
            ("sda", "sda"),
            ("sdb", "sdb"),
            ("sdb1", "sdb/sdb1"),
            ("sdb2", "sdb/sdb2"),
            ("dm-0", "dm-0"),
        ] {
            symlink(dev.join(d), class.join(n)).unwrap();
        }
        symlink(dev.join("sdb/sdb1"), dev.join("dm-0/slaves/sdb1")).unwrap();

        assert_eq!(backing_disks(&class, "sdb2"), ["sdb"]);
        assert_eq!(backing_disks(&class, "sda"), ["sda"]);
        // Ventoy maps the ISO file on sdb1 to dm-0: the stick is still sdb.
        assert_eq!(backing_disks(&class, "dm-0"), ["sdb"]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn format_opts_display() {
        let opts = FormatOpts {
            fs_type: FormatFsType::Ext4,
            label: Some("test".to_string()),
        };
        assert_eq!(opts.fs_type.display_name(), "ext4");
        assert_eq!(opts.fs_type.mkfs_binary(), "mkfs.ext4");
    }

    #[test]
    fn clone_progress_fraction() {
        let p = CloneProgress {
            bytes_done: 512,
            bytes_total: 1024,
            rate_bps: 100,
            eta_secs: Some(5),
        };
        assert!((p.fraction() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn clone_progress_fraction_zero_total() {
        let p = CloneProgress {
            bytes_done: 0,
            bytes_total: 0,
            rate_bps: 0,
            eta_secs: None,
        };
        assert_eq!(p.fraction(), 0.0);
    }

    // ── Device-path validation (pure, no filesystem access) ──────────────────

    #[test]
    fn valid_device_paths_accepted() {
        assert!(is_valid_device_path(Path::new("/dev/sda")));
        assert!(is_valid_device_path(Path::new("/dev/sda1")));
        assert!(is_valid_device_path(Path::new("/dev/nvme0n1p3")));
        assert!(is_valid_device_path(Path::new("/dev/mmcblk0")));
        assert!(is_valid_device_path(Path::new("/dev/mapper/cryptroot")));
        assert!(is_valid_device_path(Path::new("/dev/disk/by-id/usb-foo")));
    }

    #[test]
    fn invalid_device_paths_rejected() {
        // Not under /dev
        assert!(!is_valid_device_path(Path::new("/home/user/file.img")));
        assert!(!is_valid_device_path(Path::new("sda")));
        assert!(!is_valid_device_path(Path::new("")));
        // Bare /dev directory
        assert!(!is_valid_device_path(Path::new("/dev/")));
        assert!(!is_valid_device_path(Path::new("/dev")));
        // Path traversal
        assert!(!is_valid_device_path(Path::new("/dev/../etc/passwd")));
        assert!(!is_valid_device_path(Path::new(
            "/dev/disk/../../etc/shadow"
        )));
        // Leading dash on the node name (option-injection guard)
        assert!(!is_valid_device_path(Path::new("/dev/-rf")));
    }

    // ── mkfs argv builder (no shell, no interpolation) ───────────────────────

    #[test]
    fn format_argv_ext4_with_label() {
        let argv = build_format_argv(&FormatFsType::Ext4, Some("DATA"), Path::new("/dev/sdb1"));
        let expect: Vec<OsString> = ["-L", "DATA", "-F", "/dev/sdb1"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(argv, expect);
    }

    #[test]
    fn format_argv_fat32_uses_n_flag() {
        let argv = build_format_argv(&FormatFsType::Fat32, Some("BOOT"), Path::new("/dev/sdc1"));
        let expect: Vec<OsString> = ["-n", "BOOT", "-F", "32", "-I", "/dev/sdc1"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(argv, expect);
    }

    #[test]
    fn format_argv_no_label() {
        let argv = build_format_argv(&FormatFsType::Xfs, None, Path::new("/dev/sdd1"));
        let expect: Vec<OsString> = ["-f", "/dev/sdd1"].iter().map(OsString::from).collect();
        assert_eq!(argv, expect);
    }

    #[test]
    fn format_argv_ntfs_quick() {
        let argv = build_format_argv(&FormatFsType::Ntfs, None, Path::new("/dev/sde1"));
        let expect: Vec<OsString> = ["-Q", "-F", "/dev/sde1"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(argv, expect);
    }

    #[test]
    fn format_argv_treats_label_as_single_arg() {
        // A malicious label must never be split into multiple arguments or be
        // interpreted as an option: it is always exactly one argv element right
        // after the flag.
        let argv = build_format_argv(
            &FormatFsType::Ext4,
            Some("-F /dev/sda ; rm -rf /"),
            Path::new("/dev/sdf1"),
        );
        assert_eq!(argv[0], OsString::from("-L"));
        assert_eq!(argv[1], OsString::from("-F /dev/sda ; rm -rf /"));
        // Device is still the last element and unchanged.
        assert_eq!(argv.last().unwrap(), &OsString::from("/dev/sdf1"));
    }

    // ── Destructive ops reject bogus targets without touching real hardware ──

    #[test]
    fn format_rejects_non_dev_path() {
        let opts = FormatOpts {
            fs_type: FormatFsType::Ext4,
            label: None,
        };
        let err = format_partition(Path::new("/tmp/not-a-device"), &opts).unwrap_err();
        assert!(err.to_string().contains("not a valid /dev"));
    }

    #[test]
    fn wipe_rejects_non_dev_path() {
        let err =
            wipe_partition(Path::new("/tmp/not-a-device"), WipeMode::Zeros, |_| {}).unwrap_err();
        assert!(err.to_string().contains("not a valid /dev"));
    }

    #[test]
    fn clone_rejects_non_dev_paths() {
        let err = clone_partition(Path::new("/tmp/src.img"), Path::new("/tmp/dst.img"), |_| {})
            .unwrap_err();
        assert!(err.to_string().contains("not a valid /dev"));
    }
}
