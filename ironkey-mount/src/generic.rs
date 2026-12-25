//! Generic kernel-native filesystem mounts (ext2/3/4, vfat, exfat, btrfs, xfs, …).

use crate::{FsType, MountOptions};
use anyhow::{Context, Result};
use std::path::Path;

/// Translate the forensic `read_only` option into kernel mount flags.
///
/// Kept as a pure function so read-only propagation can be unit-tested without
/// root or a real device.
#[cfg(target_os = "linux")]
pub(crate) fn mount_flags(read_only: bool) -> nix::mount::MsFlags {
    use nix::mount::MsFlags;
    let mut flags = MsFlags::empty();
    if read_only {
        flags |= MsFlags::MS_RDONLY;
    }
    flags
}

/// Mount a device with a kernel-native filesystem driver.
pub fn mount_generic(
    device: &Path,
    fs_type: &FsType,
    mount_point: &Path,
    opts: &MountOptions,
) -> Result<()> {
    let fs_name = fs_type
        .kernel_name()
        .ok_or_else(|| anyhow::anyhow!("No kernel driver for {:?}", fs_type))?;

    #[cfg(target_os = "linux")]
    {
        use nix::mount::mount;

        let flags = mount_flags(opts.read_only);

        mount(
            Some(device),
            mount_point,
            Some(fs_name),
            flags,
            None::<&str>,
        )
        .with_context(|| {
            format!(
                "mount({}, {}, {})",
                device.display(),
                mount_point.display(),
                fs_name
            )
        })?;
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (device, mount_point, fs_name, opts);
        anyhow::bail!("Kernel mounts are only supported on Linux");
    }

    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use nix::mount::MsFlags;

    #[test]
    fn read_only_sets_rdonly_flag() {
        assert!(mount_flags(true).contains(MsFlags::MS_RDONLY));
    }

    #[test]
    fn read_write_clears_rdonly_flag() {
        assert!(!mount_flags(false).contains(MsFlags::MS_RDONLY));
    }
}
