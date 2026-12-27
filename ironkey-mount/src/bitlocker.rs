//! BitLocker encrypted volume mounting via `dislocker`.

use crate::MountOptions;
use anyhow::{Context, Result};
use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

/// Build the argv for `dislocker-fuse` (after the program name).
///
/// Correctness notes (the previous implementation got these wrong):
/// - The volume is selected with `-V <device>`, not a bare positional.
/// - `-r` / `--readonly` takes **no argument** — it is the read-only flag, not
///   a recovery-key option. It is added when `opts.read_only` so the FUSE layer
///   refuses to write back to the evidence device.
/// - `opts.recovery_key_path` is a *file* path, so it is passed as a BEK
///   startup-key file via `--bekfile`.
/// - `--user-password` is a getopt *optional-argument* option: the value must
///   be attached (`--user-password=VALUE`), otherwise dislocker treats it as a
///   request to prompt interactively and misparses the rest of the argv.
///
/// Passphrase-in-argv caveat: `dislocker` offers no stdin/env channel for the
/// password, so when a passphrase is supplied it necessarily appears in this
/// process's argv (visible via `ps`). This is unavoidable for this tool; the
/// value is never additionally logged or placed in error strings. Prefer a BEK
/// file (`recovery_key_path`) where `ps`-visibility is a concern.
fn dislocker_args(device: &Path, staging_dir: &Path, opts: &MountOptions) -> Result<Vec<OsString>> {
    let mut args: Vec<OsString> = Vec::new();

    if opts.read_only {
        args.push("-r".into());
    }

    args.push("-V".into());
    args.push(device.as_os_str().to_os_string());

    if let Some(pass) = &opts.passphrase {
        // Attached form is mandatory for this optional-argument option.
        let mut arg = OsString::from("--user-password=");
        arg.push(pass);
        args.push(arg);
    } else if let Some(key_path) = &opts.recovery_key_path {
        args.push("--bekfile".into());
        args.push(key_path.as_os_str().to_os_string());
    } else {
        anyhow::bail!("BitLocker requires a passphrase or recovery key");
    }

    args.push("--".into());
    args.push(staging_dir.as_os_str().to_os_string());
    Ok(args)
}

/// Build the argv for the loopback `mount` of the decrypted virtual disk.
fn loop_mount_args(virt_disk: &Path, mount_point: &Path, read_only: bool) -> Vec<OsString> {
    let options = if read_only { "loop,ro" } else { "loop" };
    vec![
        "-o".into(),
        options.into(),
        virt_disk.as_os_str().to_os_string(),
        mount_point.as_os_str().to_os_string(),
    ]
}

/// Mount a BitLocker encrypted partition using `dislocker-fuse`.
///
/// Supports:
/// - User passphrase (`opts.passphrase`)
/// - Recovery BEK key file (`opts.recovery_key_path`)
pub fn mount_bitlocker(device: &Path, mount_point: &Path, opts: &MountOptions) -> Result<()> {
    // dislocker mounts to a FUSE staging directory, then we loop-mount the
    // contained virtual disk image.
    let staging_dir = mount_point.with_extension("_dislocker");
    std::fs::create_dir_all(&staging_dir)?;

    let status = Command::new("dislocker-fuse")
        .args(dislocker_args(device, &staging_dir, opts)?)
        .status()
        .with_context(|| "Failed to run dislocker-fuse")?;

    if !status.success() {
        anyhow::bail!(
            "dislocker-fuse failed for {} (exit: {})",
            device.display(),
            status
        );
    }

    // The dislocker-fuse staging dir contains "dislocker-file" — mount that.
    let virt_disk = staging_dir.join("dislocker-file");

    #[cfg(target_os = "linux")]
    {
        // The decrypted image is loop-mounted. `loop,ro` makes the loop device
        // itself read-only so no writes can reach the dislocker virtual file
        // (and therefore the evidence device). nix lacks an MS_LOOP equivalent,
        // so the `mount` command is used to set up the loop device.
        let status = std::process::Command::new("mount")
            .args(loop_mount_args(&virt_disk, mount_point, opts.read_only))
            .status()
            .with_context(|| {
                format!(
                    "Mounting BitLocker virtual disk {} at {}",
                    virt_disk.display(),
                    mount_point.display()
                )
            })?;
        if !status.success() {
            anyhow::bail!(
                "mount loop failed for {} (exit: {})",
                virt_disk.display(),
                status
            );
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = virt_disk;
        anyhow::bail!("BitLocker mounting is only supported on Linux");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn opts(read_only: bool, pass: Option<&str>, key: Option<&str>) -> MountOptions {
        MountOptions {
            read_only,
            mount_point: None,
            passphrase: pass.map(|s| s.to_string()),
            recovery_key_path: key.map(PathBuf::from),
        }
    }

    #[test]
    fn dislocker_args_passphrase_read_only() {
        let o = opts(true, Some("s3cret"), None);
        let args =
            dislocker_args(Path::new("/dev/sdc1"), Path::new("/mnt/x_dislocker"), &o).unwrap();
        // read-only flag present with no argument
        assert!(args.iter().any(|a| a == "-r"));
        // volume via -V
        let vpos = args.iter().position(|a| a == "-V").unwrap();
        assert_eq!(args[vpos + 1], OsString::from("/dev/sdc1"));
        // password only in attached form, bare secret never its own argv entry
        assert!(args.iter().any(|a| a == "--user-password=s3cret"));
        assert!(!args.iter().any(|a| a == "s3cret"));
        // staging dir after the `--` separator
        let sep = args.iter().position(|a| a == "--").unwrap();
        assert_eq!(args[sep + 1], OsString::from("/mnt/x_dislocker"));
    }

    #[test]
    fn dislocker_args_read_write_has_no_readonly_flag() {
        let o = opts(false, Some("pw"), None);
        let args = dislocker_args(Path::new("/dev/sdc1"), Path::new("/s"), &o).unwrap();
        assert!(!args.iter().any(|a| a == "-r"));
    }

    #[test]
    fn dislocker_args_bekfile_for_recovery_key() {
        let o = opts(true, None, Some("/keys/vol.bek"));
        let args = dislocker_args(Path::new("/dev/sdc1"), Path::new("/s"), &o).unwrap();
        let pos = args.iter().position(|a| a == "--bekfile").unwrap();
        assert_eq!(args[pos + 1], OsString::from("/keys/vol.bek"));
    }

    #[test]
    fn dislocker_args_require_credential() {
        let o = opts(true, None, None);
        assert!(dislocker_args(Path::new("/dev/sdc1"), Path::new("/s"), &o).is_err());
    }

    #[test]
    fn loop_mount_args_honor_read_only() {
        let ro = loop_mount_args(Path::new("/s/dislocker-file"), Path::new("/mnt/x"), true);
        assert_eq!(ro[0], OsString::from("-o"));
        assert_eq!(ro[1], OsString::from("loop,ro"));

        let rw = loop_mount_args(Path::new("/s/dislocker-file"), Path::new("/mnt/x"), false);
        assert_eq!(rw[1], OsString::from("loop"));
    }
}
