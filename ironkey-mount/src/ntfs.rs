//! NTFS mounting via the `ntfs3` kernel module (preferred) or `ntfs-3g` FUSE fallback.

use crate::MountOptions;
use anyhow::{Context, Result};
use std::ffi::OsString;
use std::path::Path;

/// Build the argv for the `ntfs-3g` FUSE fallback (after the program name).
///
/// Pure/testable. Honors read-only by appending `-o ro`.
fn ntfs3g_args(device: &Path, mount_point: &Path, read_only: bool) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        device.as_os_str().to_os_string(),
        mount_point.as_os_str().to_os_string(),
    ];
    if read_only {
        args.push("-o".into());
        args.push("ro".into());
    }
    args
}

/// Mount an NTFS partition.
///
/// Tries the `ntfs3` kernel driver first (read-write, no FUSE overhead).
/// Falls back to the `ntfs-3g` FUSE binary if ntfs3 is unavailable.
pub fn mount_ntfs(device: &Path, mount_point: &Path, opts: &MountOptions) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        use nix::mount::mount;

        let flags = crate::generic::mount_flags(opts.read_only);

        // Try ntfs3 (upstream kernel driver, Linux 5.15+)
        let result = mount(
            Some(device),
            mount_point,
            Some("ntfs3"),
            flags,
            Some("nls=utf8"),
        );

        if result.is_ok() {
            log::info!("Mounted {} via ntfs3", device.display());
            return Ok(());
        }

        log::warn!(
            "ntfs3 failed for {}: {:?} — falling back to ntfs-3g",
            device.display(),
            result
        );
    }

    // FUSE fallback: ntfs-3g
    mount_ntfs_fuse(device, mount_point, opts)
}

fn mount_ntfs_fuse(device: &Path, mount_point: &Path, opts: &MountOptions) -> Result<()> {
    let status = std::process::Command::new("ntfs-3g")
        .args(ntfs3g_args(device, mount_point, opts.read_only))
        .status()
        .with_context(|| "Failed to run ntfs-3g")?;
    if !status.success() {
        anyhow::bail!(
            "ntfs-3g failed for {} (exit: {})",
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
    fn ntfs3g_args_read_only_appends_ro() {
        let args = ntfs3g_args(Path::new("/dev/sdb1"), Path::new("/mnt/x"), true);
        assert_eq!(
            args,
            vec![
                OsString::from("/dev/sdb1"),
                OsString::from("/mnt/x"),
                OsString::from("-o"),
                OsString::from("ro"),
            ]
        );
    }

    #[test]
    fn ntfs3g_args_read_write_has_no_ro() {
        let args = ntfs3g_args(Path::new("/dev/sdb1"), Path::new("/mnt/x"), false);
        assert!(!args.iter().any(|a| a == "ro"));
        assert_eq!(args.len(), 2);
    }
}
