//! LUKS encrypted volume mounting via `cryptsetup`.

use crate::MountOptions;
use anyhow::{Context, Result};
use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};

/// Build the argv for `cryptsetup open` (everything after the program name).
///
/// Pure/testable. The passphrase is **not** included here: it is fed via stdin
/// so it never appears in `ps`/argv. `--readonly` is added for forensic
/// read-only opens so the device-mapper target itself refuses writes.
fn luks_open_args(device: &Path, mapper_name: &str, read_only: bool) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["open".into(), "--type".into(), "luks".into()];
    if read_only {
        args.push("--readonly".into());
    }
    args.push(device.as_os_str().to_os_string());
    args.push(mapper_name.into());
    args
}

/// Open and mount a LUKS encrypted partition.
///
/// The passphrase is read from `opts.passphrase`. The unlocked device is
/// mapped as `/dev/mapper/ironkey_<device_name>` and then mounted.
pub fn mount_luks(device: &Path, mount_point: &Path, opts: &MountOptions) -> Result<()> {
    let passphrase = opts
        .passphrase
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("LUKS passphrase required"))?;

    let device_name = device
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "ironkey_luks".to_string());

    let mapper_name = format!("ironkey_{}", device_name);
    let mapper_path = format!("/dev/mapper/{}", mapper_name);

    // Step 1: open the LUKS container. The passphrase is written to stdin so it
    // never lands in argv (visible via `ps`) or in any error string.
    let mut child = Command::new("cryptsetup")
        .args(luks_open_args(device, &mapper_name, opts.read_only))
        .stdin(Stdio::piped())
        .spawn()
        .with_context(|| "Failed to spawn cryptsetup")?;

    // Write passphrase to stdin, then drop the handle so cryptsetup sees EOF.
    {
        use std::io::Write;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow::anyhow!("cryptsetup stdin unavailable"))?;
        stdin
            .write_all(passphrase.as_bytes())
            .with_context(|| "Writing passphrase to cryptsetup stdin")?;
    }

    let status = child.wait()?;
    if !status.success() {
        anyhow::bail!("cryptsetup open failed (exit: {})", status);
    }

    // Step 2: detect filesystem and mount via generic handler
    let mapper = std::path::PathBuf::from(&mapper_path);
    let fs_type = crate::detect::detect_filesystem(&mapper)?;
    crate::generic::mount_generic(&mapper, &fs_type, mount_point, opts)
        .with_context(|| format!("Mounting unlocked LUKS device {}", mapper_path))
}

/// Close a LUKS device mapped as `mapper_name`.
pub fn close_luks(mapper_name: &str) -> Result<()> {
    let status = Command::new("cryptsetup")
        .args(["close", mapper_name])
        .status()
        .with_context(|| "Failed to run cryptsetup close")?;
    if !status.success() {
        anyhow::bail!("cryptsetup close {} failed (exit: {})", mapper_name, status);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_args_read_only_includes_readonly_flag() {
        let args = luks_open_args(Path::new("/dev/sda2"), "ironkey_sda2", true);
        assert!(args.iter().any(|a| a == "--readonly"));
        // device and mapper name are the last two arguments
        assert_eq!(args[args.len() - 2], OsString::from("/dev/sda2"));
        assert_eq!(args[args.len() - 1], OsString::from("ironkey_sda2"));
    }

    #[test]
    fn open_args_read_write_omits_readonly_flag() {
        let args = luks_open_args(Path::new("/dev/sda2"), "ironkey_sda2", false);
        assert!(!args.iter().any(|a| a == "--readonly"));
    }

    #[test]
    fn open_args_never_contain_passphrase() {
        // The builder has no passphrase parameter by construction; assert the
        // produced argv is exactly the open invocation.
        let args = luks_open_args(Path::new("/dev/sda2"), "m", true);
        assert_eq!(
            args,
            vec![
                OsString::from("open"),
                OsString::from("--type"),
                OsString::from("luks"),
                OsString::from("--readonly"),
                OsString::from("/dev/sda2"),
                OsString::from("m"),
            ]
        );
    }
}
