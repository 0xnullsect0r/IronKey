//! ironkey-mount — Unified filesystem mount abstraction.
//!
//! Wraps kernel native mounts (ext4, btrfs, xfs, vfat, exfat, ntfs3, hfsplus)
//! and FUSE-based userspace drivers (APFS, LUKS, BitLocker) behind a single
//! `mount()` / `unmount()` API.

pub mod apfs;
pub mod bitlocker;
pub mod detect;
pub mod generic;
pub mod luks;
pub mod ntfs;

pub use detect::{detect_filesystem, FsType};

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
#[derive(Clone, Serialize, Deserialize)]
pub struct MountOptions {
    /// Mount read-only. Defaults to `true` (see type-level docs).
    pub read_only: bool,
    /// Mount point override; if `None`, uses `/mnt/ironkey/<label|devname>`
    pub mount_point: Option<PathBuf>,
    /// Passphrase for encrypted volumes (LUKS / BitLocker)
    pub passphrase: Option<String>,
    /// Recovery key path for BitLocker
    pub recovery_key_path: Option<PathBuf>,
}

// Manual `Debug` that never prints the passphrase, so it cannot leak into logs
// or error chains via `{:?}`.
impl std::fmt::Debug for MountOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MountOptions")
            .field("read_only", &self.read_only)
            .field("mount_point", &self.mount_point)
            .field(
                "passphrase",
                &self.passphrase.as_ref().map(|_| "<redacted>"),
            )
            .field("recovery_key_path", &self.recovery_key_path)
            .finish()
    }
}

impl Default for MountOptions {
    fn default() -> Self {
        Self {
            // Forensically safe default: never write to the evidence device
            // unless the caller deliberately asks for it.
            read_only: true,
            mount_point: None,
            passphrase: None,
            recovery_key_path: None,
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

    match effective_fs_type {
        FsType::Luks => luks::mount_luks(device, &mount_point, &opts)?,
        FsType::BitLocker => bitlocker::mount_bitlocker(device, &mount_point, &opts)?,
        FsType::Apfs => apfs::mount_apfs(device, &mount_point, &opts)?,
        FsType::Ntfs => ntfs::mount_ntfs(device, &mount_point, &opts)?,
        _ => generic::mount_generic(device, &effective_fs_type, &mount_point, &opts)?,
    }

    Ok(MountHandle {
        device: device.to_path_buf(),
        mount_point,
        fs_type: effective_fs_type,
    })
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

/// Unmount the filesystem at `mount_point`.
pub fn unmount(mount_point: &Path) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        use nix::mount::umount2;
        use nix::mount::MntFlags;
        umount2(mount_point, MntFlags::MNT_DETACH)
            .map_err(|e| anyhow::anyhow!("umount2 failed: {}", e))?;
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = mount_point;
        anyhow::bail!("unmount is only supported on Linux");
    }
    Ok(())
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
    fn debug_redacts_passphrase() {
        let opts = MountOptions {
            passphrase: Some("hunter2".to_string()),
            ..Default::default()
        };
        let rendered = format!("{:?}", opts);
        assert!(
            !rendered.contains("hunter2"),
            "passphrase leaked: {rendered}"
        );
        assert!(rendered.contains("<redacted>"));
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
