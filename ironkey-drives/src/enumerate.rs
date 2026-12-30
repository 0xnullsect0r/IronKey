//! Drive and partition enumeration via `/sys/block/` and `/proc/mounts`.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// High-level information about a physical block device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveInfo {
    /// Kernel name, e.g. "sda", "nvme0n1", "mmcblk0"
    pub device: String,
    /// Full device path, e.g. "/dev/sda"
    pub device_path: PathBuf,
    /// Total size in bytes
    pub size_bytes: u64,
    /// Whether this device is removable (USB, SD card, …)
    pub removable: bool,
    /// Whether this is a spinning-disk (true) or SSD/NVMe (false)
    pub rotational: bool,
    /// Drive model string from sysfs
    pub model: Option<String>,
    /// Drive serial number from sysfs
    pub serial: Option<String>,
    /// Partitions on this drive (sorted by device name)
    pub partitions: Vec<PartitionInfo>,
    /// Overall drive health status
    pub status: DriveStatus,
}

/// Information about a single partition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartitionInfo {
    /// Kernel name, e.g. "sda1", "nvme0n1p1"
    pub device: String,
    /// Full device path, e.g. "/dev/sda1"
    pub device_path: PathBuf,
    /// Partition size in bytes
    pub size_bytes: u64,
    /// Filesystem type, from `/proc/mounts` if mounted and otherwise from udev.
    /// An encrypted volume is `LUKS` or `BitLocker`, with the type of the
    /// filesystem inside once it is unlocked and mounted: `LUKS (ext4)`.
    pub filesystem: Option<String>,
    /// Filesystem label (from `/dev/disk/by-label/`)
    pub label: Option<String>,
    /// Partition UUID (from `/dev/disk/by-uuid/`)
    pub uuid: Option<String>,
    /// Current mount point if mounted
    pub mount_point: Option<PathBuf>,
    /// Mount / encryption status
    pub status: PartitionStatus,
    /// Starting sector (from sysfs)
    pub start_sector: Option<u64>,
    /// Ending sector (start + size)
    pub end_sector: Option<u64>,
}

/// Drive health summary.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum DriveStatus {
    /// SMART reports no issues
    Healthy,
    /// SMART reports a problem or device is unreachable
    Error(String),
}

/// Partition mount / encryption state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum PartitionStatus {
    /// Partition is mounted at the given path
    Mounted(PathBuf),
    /// Partition is known but not mounted
    Unmounted,
    /// Partition is encrypted (LUKS or BitLocker detected)
    Encrypted,
    /// Partition has no recognised filesystem
    Unformatted,
    /// Cannot read partition information
    Error(String),
}

/// Enumerate all block devices found in `/sys/block/`.
///
/// Returns an empty `Vec` on non-Linux targets so library users
/// can compile and test on macOS / Windows.
pub fn enumerate_drives() -> Result<Vec<DriveInfo>> {
    #[cfg(not(target_os = "linux"))]
    {
        Ok(Vec::new())
    }
    #[cfg(target_os = "linux")]
    {
        enumerate_drives_linux()
    }
}

#[cfg(target_os = "linux")]
fn enumerate_drives_linux() -> Result<Vec<DriveInfo>> {
    let mut drives = Vec::new();
    let sys_block = Path::new("/sys/block");

    if !sys_block.exists() {
        return Ok(drives);
    }

    for entry in fs::read_dir(sys_block).context("reading /sys/block")? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();

        let sys_path = entry.path();
        // LVM logical volumes are device-mapper nodes (dm-N); list them so the
        // volumes of LVM installs (Fedora, RHEL, Ubuntu "LVM" layout) can be
        // mounted. Other dm devices (LUKS mappings IronKey opens itself) stay
        // hidden.
        let lvm_name = name
            .starts_with("dm-")
            .then(|| lvm_volume_name(&sys_path))
            .flatten();
        if should_skip_device(&name) && lvm_name.is_none() {
            continue;
        }

        let device_path = PathBuf::from(format!("/dev/{}", name));

        match read_drive_info(&name, &sys_path, &device_path) {
            Ok(mut drive) => {
                if let Some(lv) = lvm_name {
                    drive.model = Some(format!("LVM {lv}"));
                }
                drives.push(drive)
            }
            Err(e) => log::warn!("Failed to read drive {}: {}", name, e),
        }
    }

    drives.sort_by(|a, b| a.device.cmp(&b.device));
    Ok(drives)
}

/// The device-mapper name (e.g. `fedora-root`) if `sys_path` is an LVM
/// logical volume (its dm UUID starts with `LVM-`).
fn lvm_volume_name(sys_path: &Path) -> Option<String> {
    let uuid = read_sys_str(&sys_path.join("dm/uuid"))?;
    is_lvm_dm_uuid(&uuid).then(|| read_sys_str(&sys_path.join("dm/name")))?
}

/// LVM logical volumes have device-mapper UUIDs of the form `LVM-<vg><lv>`
/// (snapshots/thin pools add a `-suffix`); LUKS mappings use `CRYPT-…`.
fn is_lvm_dm_uuid(uuid: &str) -> bool {
    uuid.starts_with("LVM-")
}

fn should_skip_device(name: &str) -> bool {
    name.starts_with("loop")
        || name.starts_with("ram")
        || name.starts_with("zram")
        || name.starts_with("dm-")
        || name.starts_with("sr")
        || name.starts_with("fd")
}

/// Parse a sysfs flag. They read `0` or `1`, which `str::parse::<bool>` rejects.
fn parse_sys_flag(s: &str) -> Option<bool> {
    match s {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

fn read_sys_str(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(target_os = "linux")]
fn read_drive_info(name: &str, sys_path: &Path, device_path: &Path) -> Result<DriveInfo> {
    let size_sectors: u64 = read_sys_str(&sys_path.join("size"))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let size_bytes = size_sectors.saturating_mul(512);

    let removable: bool = read_sys_str(&sys_path.join("removable"))
        .and_then(|s| parse_sys_flag(&s))
        .unwrap_or(false);

    let rotational: bool = read_sys_str(&sys_path.join("queue/rotational"))
        .and_then(|s| parse_sys_flag(&s))
        .unwrap_or(true);

    let model = read_sys_str(&sys_path.join("device/model"));
    let serial = read_sys_str(&sys_path.join("device/serial"));

    let mut partitions = enumerate_partitions(name, sys_path)?;
    // No partition entries: a filesystem written straight onto the device
    // ("superfloppy" USB sticks, dd'd images), a blank disk, or a damaged one
    // whose table is gone. List the device itself so it can be selected, whether
    // to mount, format, image or recover it.
    if partitions.is_empty() && size_bytes > 0 {
        partitions.push(read_partition_info(name, sys_path, device_path)?);
    }

    Ok(DriveInfo {
        device: name.to_string(),
        device_path: device_path.to_path_buf(),
        size_bytes,
        removable,
        rotational,
        model,
        serial,
        partitions,
        status: DriveStatus::Healthy,
    })
}

#[cfg(target_os = "linux")]
fn enumerate_partitions(drive_name: &str, sys_path: &Path) -> Result<Vec<PartitionInfo>> {
    let mut partitions = Vec::new();

    let entries = match fs::read_dir(sys_path) {
        Ok(e) => e,
        Err(_) => return Ok(partitions),
    };

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        // Partition entries start with the drive name and have a digit suffix
        if !name.starts_with(drive_name) || name == drive_name {
            continue;
        }
        // Must have something after the drive name prefix
        let suffix = &name[drive_name.len()..];
        if suffix.is_empty() || !suffix.chars().any(|c| c.is_ascii_digit()) {
            continue;
        }

        let part_sys_path = entry.path();
        let device_path = PathBuf::from(format!("/dev/{}", name));

        match read_partition_info(&name, &part_sys_path, &device_path) {
            Ok(p) => partitions.push(p),
            Err(e) => log::warn!("Failed to read partition {}: {}", name, e),
        }
    }

    partitions.sort_by(|a, b| a.device.cmp(&b.device));
    Ok(partitions)
}

#[cfg(target_os = "linux")]
fn read_partition_info(name: &str, sys_path: &Path, device_path: &Path) -> Result<PartitionInfo> {
    let size_sectors: u64 = read_sys_str(&sys_path.join("size"))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let size_bytes = size_sectors.saturating_mul(512);

    let start_sector: Option<u64> =
        read_sys_str(&sys_path.join("start")).and_then(|s| s.parse().ok());

    let (filesystem, mount_point) = volume_type_and_mount(
        udev_property(sys_path, "ID_FS_TYPE"),
        get_mount_info(device_path),
        || get_mount_info(Path::new(&format!("/dev/mapper/ironkey_{name}"))),
    );
    let uuid = fs_uuid(sys_path, device_path);
    let label = udev_property(sys_path, "ID_FS_LABEL_ENC")
        .or_else(|| lookup_symlink_dir("/dev/disk/by-label", device_path));

    let status = if let Some(ref mp) = mount_point {
        PartitionStatus::Mounted(mp.clone())
    } else if matches!(filesystem.as_deref(), Some("LUKS" | "BitLocker")) {
        PartitionStatus::Encrypted
    } else if filesystem.is_none() && uuid.is_none() {
        // A UUID means there is a filesystem, even of an unknown type. Never
        // call such a volume unformatted.
        PartitionStatus::Unformatted
    } else {
        PartitionStatus::Unmounted
    };

    let end_sector = start_sector.map(|s| s.saturating_add(size_sectors));

    Ok(PartitionInfo {
        device: name.to_string(),
        device_path: device_path.to_path_buf(),
        size_bytes,
        filesystem,
        label,
        uuid,
        mount_point,
        status,
        start_sector,
        end_sector,
    })
}

/// Combine udev's type of a volume with what is mounted from it.
///
/// An encrypted volume isn't mounted itself: `unlocked` looks up the mount of its
/// unlocked contents.
fn volume_type_and_mount(
    udev_type: Option<String>,
    mounted: (Option<String>, Option<PathBuf>),
    unlocked: impl FnOnce() -> (Option<String>, Option<PathBuf>),
) -> (Option<String>, Option<PathBuf>) {
    let encryption = match udev_type.as_deref() {
        Some("crypto_LUKS") => "LUKS",
        Some("BitLocker") => "BitLocker",
        _ => return (mounted.0.or(udev_type), mounted.1),
    };
    match unlocked() {
        (Some(inner), mount_point) => (Some(format!("{encryption} ({inner})")), mount_point),
        _ => (Some(encryption.to_string()), None),
    }
}

/// Parse `/proc/mounts` to find the filesystem type and mount point for `device_path`.
fn get_mount_info(device_path: &Path) -> (Option<String>, Option<PathBuf>) {
    let device_str = device_path.to_string_lossy();
    match fs::read_to_string("/proc/mounts") {
        Ok(content) => parse_proc_mounts(&content, &device_str),
        Err(_) => (None, None),
    }
}

/// Decode the octal escapes (`\040`, `\011`, `\012`, `\134`) that the kernel
/// uses in `/proc/mounts` for spaces, tabs, newlines and backslashes.
fn unescape_mount_field(field: &str) -> String {
    if !field.contains('\\') {
        return field.to_string();
    }
    let mut out = String::with_capacity(field.len());
    let bytes = field.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() {
            let octal = &field[i + 1..i + 4];
            if let Ok(code) = u8::from_str_radix(octal, 8) {
                if octal.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
                    out.push(code as char);
                    i += 4;
                    continue;
                }
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

/// Pure parser for `/proc/mounts` content: returns the `(filesystem, mount_point)`
/// of the first line whose device field matches `device_str`.
fn parse_proc_mounts(content: &str, device_str: &str) -> (Option<String>, Option<PathBuf>) {
    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let dev = parts.next().unwrap_or("");
        let mp = parts.next().unwrap_or("");
        let fs = parts.next().unwrap_or("");
        if unescape_mount_field(dev) == device_str {
            return (
                Some(fs.to_string()),
                Some(PathBuf::from(unescape_mount_field(mp))),
            );
        }
    }
    (None, None)
}

/// Filesystem UUID of a block device.
///
/// udev's per-device record comes first: `/dev/disk/by-uuid` has one link per
/// UUID, so after cloning a disk only one of the two copies owns it and the
/// other would look as if it had no filesystem.
#[cfg(target_os = "linux")]
fn fs_uuid(sys_path: &Path, device_path: &Path) -> Option<String> {
    udev_property(sys_path, "ID_FS_UUID_ENC")
        .or_else(|| lookup_symlink_dir("/dev/disk/by-uuid", device_path))
}

/// Property `key` from udev's record of the block device at `sys_path`.
#[cfg(target_os = "linux")]
fn udev_property(sys_path: &Path, key: &str) -> Option<String> {
    let dev = read_sys_str(&sys_path.join("dev"))?;
    let record = fs::read_to_string(format!("/run/udev/data/b{dev}")).ok()?;
    parse_udev_property(&record, key)
}

/// Find `E:<key>=<value>` in a udev database record.
fn parse_udev_property(record: &str, key: &str) -> Option<String> {
    record
        .lines()
        .filter_map(|l| l.strip_prefix("E:")?.split_once('='))
        .find(|(k, v)| *k == key && !v.is_empty())
        .map(|(_, v)| v.to_string())
}

/// Resolve symlinks in `dir` to find the entry pointing at `target_device`.
/// Returns the entry filename (UUID or label) if found.
fn lookup_symlink_dir(dir: &str, target_device: &Path) -> Option<String> {
    let base = Path::new(dir);
    if !base.exists() {
        return None;
    }
    let target_canon = fs::canonicalize(target_device).ok()?;
    for entry in fs::read_dir(base).ok()?.flatten() {
        if let Ok(link_target) = fs::read_link(entry.path()) {
            // Symlinks are relative: resolve against the base dir
            let resolved = base.join(link_target);
            if fs::canonicalize(resolved).ok() == Some(target_canon.clone()) {
                return Some(entry.file_name().to_string_lossy().to_string());
            }
        }
    }
    None
}

/// Format a byte count into a human-readable string (e.g. "465.8 GB").
pub fn format_size(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB", "PB"];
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_size_bytes() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(512), "512 B");
    }

    #[test]
    fn format_size_kilobytes() {
        assert_eq!(format_size(1024), "1.0 KB");
    }

    #[test]
    fn format_size_gigabytes() {
        assert_eq!(format_size(500 * 1024 * 1024 * 1024), "500.0 GB");
    }

    #[test]
    fn lvm_dm_uuid_detection() {
        assert!(is_lvm_dm_uuid(
            "LVM-abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMN"
        ));
        assert!(!is_lvm_dm_uuid("CRYPT-LUKS2-0123-luks-sda2"));
        assert!(!is_lvm_dm_uuid(""));
    }

    #[test]
    fn sysfs_flags_are_zero_or_one() {
        assert_eq!(parse_sys_flag("0"), Some(false));
        assert_eq!(parse_sys_flag("1"), Some(true));
        assert_eq!(parse_sys_flag(""), None);
    }

    #[test]
    fn volume_types() {
        let some = |s: &str| Some(s.to_string());
        let at = |fs: &str| (some(fs), Some(PathBuf::from("/mnt/ironkey/sda2")));
        let none = || (None, None);

        assert_eq!(
            volume_type_and_mount(some("ext4"), (None, None), none),
            (some("ext4"), None)
        );
        assert_eq!(
            volume_type_and_mount(some("ntfs"), at("fuseblk"), none),
            at("fuseblk")
        );
        assert_eq!(
            volume_type_and_mount(some("crypto_LUKS"), (None, None), none),
            (some("LUKS"), None)
        );
        assert_eq!(
            volume_type_and_mount(some("crypto_LUKS"), (None, None), || at("ext4")),
            at("LUKS (ext4)")
        );
        assert_eq!(
            volume_type_and_mount(some("BitLocker"), (None, None), none),
            (some("BitLocker"), None)
        );
    }

    #[test]
    fn udev_property_parsing() {
        let rec = "S:disk/by-uuid/ab-12\nE:ID_FS_UUID=ab-12\nE:ID_FS_UUID_ENC=ab-12\nE:ID_FS_LABEL_ENC=\n";
        assert_eq!(
            parse_udev_property(rec, "ID_FS_UUID_ENC").as_deref(),
            Some("ab-12")
        );
        assert_eq!(parse_udev_property(rec, "ID_FS_LABEL_ENC"), None);
        assert_eq!(parse_udev_property(rec, "ID_FS"), None);
    }

    #[test]
    fn enumerate_drives_returns_vec() {
        // Should not panic; returns empty on non-Linux or when /sys/block missing
        let drives = enumerate_drives().unwrap_or_default();
        // On Linux CI the drives list is expected to be non-empty or empty—just no panic.
        let _ = drives;
    }

    #[test]
    fn skip_loop_devices() {
        assert!(should_skip_device("loop0"));
        assert!(should_skip_device("ram0"));
        assert!(should_skip_device("zram0"));
        assert!(should_skip_device("dm-0"));
        assert!(should_skip_device("sr0"));
        assert!(!should_skip_device("sda"));
        assert!(!should_skip_device("nvme0n1"));
        assert!(!should_skip_device("mmcblk0"));
    }

    #[test]
    fn format_size_additional() {
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(1024 * 1024), "1.0 MB");
        assert_eq!(format_size(1024u64.pow(4)), "1.0 TB");
        assert_eq!(format_size(1024u64.pow(5)), "1.0 PB");
        // Does not panic or overflow near u64::MAX.
        let _ = format_size(u64::MAX);
    }

    #[test]
    fn proc_mounts_basic_match() {
        let content = "\
/dev/sda1 /boot vfat rw,relatime 0 0
/dev/sda2 / ext4 rw,relatime 0 0
proc /proc proc rw 0 0
";
        let (fs, mp) = parse_proc_mounts(content, "/dev/sda2");
        assert_eq!(fs.as_deref(), Some("ext4"));
        assert_eq!(mp, Some(PathBuf::from("/")));
    }

    #[test]
    fn proc_mounts_no_match() {
        let content = "/dev/sda1 /boot vfat rw 0 0\n";
        let (fs, mp) = parse_proc_mounts(content, "/dev/sdb1");
        assert_eq!(fs, None);
        assert_eq!(mp, None);
    }

    #[test]
    fn proc_mounts_decodes_escaped_mountpoint() {
        // Space in a mount point is encoded as \040 by the kernel.
        let content = "/dev/sdc1 /mnt/My\\040Drive exfat rw 0 0\n";
        let (fs, mp) = parse_proc_mounts(content, "/dev/sdc1");
        assert_eq!(fs.as_deref(), Some("exfat"));
        assert_eq!(mp, Some(PathBuf::from("/mnt/My Drive")));
    }

    #[test]
    fn unescape_passthrough_without_backslash() {
        assert_eq!(unescape_mount_field("/dev/sda1"), "/dev/sda1");
        assert_eq!(unescape_mount_field("/mnt/plain"), "/mnt/plain");
    }

    #[test]
    fn unescape_handles_tab_and_backslash() {
        assert_eq!(unescape_mount_field("a\\011b"), "a\tb");
        assert_eq!(unescape_mount_field("a\\134b"), "a\\b");
    }
}
