//! APFS mounting via `apfs-fuse` (read-only, FUSE-based).

use crate::MountOptions;
use anyhow::{Context, Result};
use std::ffi::OsString;
use std::path::Path;

/// Build the argv for `apfs-fuse` (after the program name).
///
/// `apfs-fuse` has no write support, so the mount is always read-only; we also
/// pass `-o ro` explicitly to be unambiguous. Pure/testable.
fn apfs_args(device: &Path, mount_point: &Path) -> Vec<OsString> {
    vec![
        "-o".into(),
        "ro,allow_other".into(),
        device.as_os_str().to_os_string(),
        mount_point.as_os_str().to_os_string(),
    ]
}

/// Mount an APFS container using `apfs-fuse`.
///
/// APFS is **always read-only** on non-Apple systems: `apfs-fuse` cannot write,
/// so this path is forensically safe regardless of `opts.read_only`. If a
/// caller explicitly asked for read-write we log a warning rather than silently
/// implying writes will work. The `apfs-fuse` binary must be installed on the
/// IronKey USB.
pub fn mount_apfs(device: &Path, mount_point: &Path, opts: &MountOptions) -> Result<()> {
    if !opts.read_only {
        log::warn!(
            "apfs-fuse is read-only; ignoring read-write request for {}",
            device.display()
        );
    }

    let status = std::process::Command::new("apfs-fuse")
        .args(apfs_args(device, mount_point))
        .status()
        .with_context(|| "Failed to run apfs-fuse")?;

    if !status.success() {
        anyhow::bail!(
            "apfs-fuse failed for {} (exit: {})",
            device.display(),
            status
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apfs_args_are_read_only() {
        let args = apfs_args(Path::new("/dev/disk0s2"), Path::new("/mnt/apfs"));
        assert_eq!(
            args,
            vec![
                OsString::from("-o"),
                OsString::from("ro,allow_other"),
                OsString::from("/dev/disk0s2"),
                OsString::from("/mnt/apfs"),
            ]
        );
    }
}
