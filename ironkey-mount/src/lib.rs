//! ironkey-mount — Unified filesystem mount abstraction.
//!
//! Wraps kernel native mounts (ext4, btrfs, xfs, vfat, exfat, ntfs3, hfsplus)
//! and userspace drivers (APFS, NTFS) behind a single `mount()` / `unmount()` API.
//! Encrypted volumes (LUKS, BitLocker) are opened with [`unlock`] instead.

pub mod apfs;
pub mod detect;
pub mod encrypted;
pub mod generic;
pub mod ntfs;

pub use detect::{detect_filesystem, FsType};
pub use encrypted::{unlock, Unlocked};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

// ──────────────────────────────────────────────────────────────────────────────
// Public types
// ──────────────────────────────────────────────────────────────────────────────

/// Mount options common to all filesystems.
///
/// # Forensic soundness
///
/// `read_only` defaults to `true`. IronKey is a forensics OS, so mounts are
/// read-only unless the caller *explicitly* opts into read-write by setting
/// `read_only: false`. This fails safe: `MountOptions::default()` will never
/// mutate evidence.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MountOptions {
    /// Mount read-only. Defaults to `true` (see type-level docs).
    pub read_only: bool,
    /// Mount point override; if `None`, uses `/mnt/ironkey/<label|devname>`
    pub mount_point: Option<PathBuf>,
}

impl Default for MountOptions {
    fn default() -> Self {
        Self {
            // Forensically safe default: never write to the evidence device
            // unless the caller deliberately asks for it.
            read_only: true,
            mount_point: None,
        }
    }
}

/// A handle to an active mount. Dropping this does NOT unmount automatically
/// (unmounting requires root and must be explicit).
#[derive(Debug, Clone)]
pub struct MountHandle {
    /// The device that was mounted
    pub device: PathBuf,
    /// The effective mount point
    pub mount_point: PathBuf,
    /// The filesystem type used for the mount
    pub fs_type: FsType,
}

impl MountHandle {
    /// Unmount this filesystem.
    pub fn unmount(&self) -> Result<()> {
        unmount(&self.mount_point)
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Core API
// ──────────────────────────────────────────────────────────────────────────────

/// Mount `device` to the given (or auto-generated) mount point.
///
/// Detects the filesystem type automatically if `fs_type` is `FsType::Auto`.
pub fn mount(device: &Path, fs_type: FsType, opts: MountOptions) -> Result<MountHandle> {
    let effective_fs_type = if fs_type == FsType::Auto {
        detect_filesystem(device)?
    } else {
        fs_type
    };

    let mount_point = derive_mount_point(device, &opts);

    // Ensure mount point directory exists
    std::fs::create_dir_all(&mount_point)?;

    mount_fs(device, effective_fs_type, &mount_point, &opts)?;

    Ok(MountHandle {
        device: device.to_path_buf(),
        mount_point,
        fs_type: effective_fs_type,
    })
}

/// Mount `device` with the driver for `fs_type`.
fn mount_fs(device: &Path, fs_type: FsType, mount_point: &Path, opts: &MountOptions) -> Result<()> {
    match fs_type {
        FsType::Luks | FsType::BitLocker => {
            anyhow::bail!("{} is encrypted; unlock it first", device.display())
        }
        FsType::Apfs => apfs::mount_apfs(device, mount_point, opts),
        FsType::Ntfs => ntfs::mount_ntfs(device, mount_point, opts),
        _ => generic::mount_generic(device, &fs_type, mount_point, opts),
    }
}

/// Derive the effective mount point for `device`.
///
/// Uses `opts.mount_point` if set, otherwise `/mnt/ironkey/<device basename>`,
/// falling back to `/mnt/ironkey/disk` when the device path has no basename.
fn derive_mount_point(device: &Path, opts: &MountOptions) -> PathBuf {
    opts.mount_point.clone().unwrap_or_else(|| {
        let name = device
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "disk".to_string());
        PathBuf::from(format!("/mnt/ironkey/{}", name))
    })
}

/// Unmount the filesystem at `mount_point`. An encrypted volume opened with
/// [`unlock`] is locked again.
pub fn unmount(mount_point: &Path) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        use nix::mount::umount2;
        use nix::mount::MntFlags;
        let source = mount_source(mount_point);
        umount2(mount_point, MntFlags::MNT_DETACH)
            .map_err(|e| anyhow::anyhow!("umount2 failed: {}", e))?;
        if let Some(source) = source.filter(|s| encrypted::is_unlocked_volume(s)) {
            encrypted::close(&source)?;
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = mount_point;
        anyhow::bail!("unmount is only supported on Linux");
    }
    Ok(())
}

/// The device mounted at `mount_point`.
#[cfg(target_os = "linux")]
fn mount_source(mount_point: &Path) -> Option<PathBuf> {
    let mounts = std::fs::read_to_string("/proc/mounts").ok()?;
    mounts.lines().rev().find_map(|line| {
        let mut fields = line.split_whitespace();
        let source = fields.next()?;
        (Path::new(fields.next()?) == mount_point).then(|| source.into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_read_only() {
        // Forensic soundness: the default must never be writable.
        assert!(MountOptions::default().read_only);
    }

    #[test]
    fn mount_point_override_wins() {
        let opts = MountOptions {
            mount_point: Some(PathBuf::from("/tmp/custom")),
            ..Default::default()
        };
        let mp = derive_mount_point(Path::new("/dev/sda1"), &opts);
        assert_eq!(mp, PathBuf::from("/tmp/custom"));
    }

    #[test]
    fn mount_point_derived_from_basename() {
        let mp = derive_mount_point(Path::new("/dev/sdb2"), &MountOptions::default());
        assert_eq!(mp, PathBuf::from("/mnt/ironkey/sdb2"));
    }

    #[test]
    fn mount_point_fallback_when_no_basename() {
        // Root path "/" has no file_name component.
        let mp = derive_mount_point(Path::new("/"), &MountOptions::default());
        assert_eq!(mp, PathBuf::from("/mnt/ironkey/disk"));
    }
}
