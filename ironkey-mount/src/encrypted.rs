//! LUKS and BitLocker volumes, unlocked by `cryptsetup` with the passphrase or
//! recovery key the user enters.
//!
//! `cryptsetup` handles both formats and reads the key from stdin, so the key
//! never appears in a process list, a log or an error message.

use crate::{detect_filesystem, FsType, MountHandle, MountOptions};
use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Device-mapper names of the volumes IronKey unlocks start with this.
const MAPPER_PREFIX: &str = "ironkey_";

/// What an unlocked volume turned out to hold.
#[derive(Debug, Clone)]
pub enum Unlocked {
    /// A filesystem, now mounted.
    Mounted(MountHandle),
    /// An LVM group (the usual layout of an encrypted Linux install). Its
    /// volumes are active and show up as drives of their own.
    Lvm,
}

/// Unlock the LUKS or BitLocker volume `device` with `key` and mount what is
/// inside. If that fails, the volume is locked again.
pub fn unlock(device: &Path, key: &str, opts: &MountOptions) -> Result<Unlocked> {
    let kind = detect_filesystem(device)?;
    let mapper = open(Path::new("cryptsetup"), device, kind, key, opts.read_only)?;
    let result = mount_unlocked(device, &mapper, opts);
    if result.is_err() {
        if let Err(e) = close(&mapper) {
            log::warn!("Could not lock {} again: {e:#}", device.display());
        }
    }
    result
}

fn mount_unlocked(device: &Path, mapper: &Path, opts: &MountOptions) -> Result<Unlocked> {
    let fs_type = detect_filesystem(mapper)?;
    if fs_type == FsType::Lvm {
        activate_lvm()?;
        return Ok(Unlocked::Lvm);
    }
    // Named after the partition the user picked, not after the mapping.
    let mount_point = crate::derive_mount_point(device, opts);
    std::fs::create_dir_all(&mount_point)?;
    crate::mount_fs(mapper, fs_type, &mount_point, opts)
        .context("Unlocked, but the filesystem inside could not be mounted")?;
    Ok(Unlocked::Mounted(MountHandle {
        device: device.to_path_buf(),
        mount_point,
        fs_type,
    }))
}

/// Run `cryptsetup open` and return the path of the unlocked device.
fn open(
    cryptsetup: &Path,
    device: &Path,
    kind: FsType,
    key: &str,
    read_only: bool,
) -> Result<PathBuf> {
    let mapper = mapper_path(device);
    let mut child = Command::new(cryptsetup)
        .args(open_args(device, kind, read_only)?)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("Could not run cryptsetup")?;
    // cryptsetup reads up to the end of input. If it exits before reading, the
    // write fails and the exit status below says why.
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(normalize_key(kind, key).as_bytes());
    }
    let out = child.wait_with_output()?;
    // Exit codes are documented in cryptsetup(8).
    match out.status.code() {
        Some(0) => Ok(mapper),
        Some(2) => bail!("Wrong passphrase or recovery key"),
        Some(5) => bail!("{} is already unlocked or in use", device.display()),
        // For some BitLocker volumes a wrong key gives a general error and no text.
        _ if out.stderr.is_empty() => bail!("Could not unlock it; check the key"),
        _ => bail!(
            "cryptsetup could not unlock {}: {}",
            device.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    }
}

/// Arguments for `cryptsetup open`. With `--readonly` the unlocked device itself
/// refuses writes.
fn open_args(device: &Path, kind: FsType, read_only: bool) -> Result<Vec<OsString>> {
    let kind = match kind {
        FsType::Luks => "luks",
        FsType::BitLocker => "bitlk",
        _ => bail!("{} is not a LUKS or BitLocker volume", device.display()),
    };
    let mut args: Vec<OsString> = ["open", "--tries", "1", "--type", kind]
        .map(OsString::from)
        .to_vec();
    if read_only {
        args.push("--readonly".into());
    }
    args.push(device.into());
    args.push(mapper_name(device).into());
    Ok(args)
}

/// BitLocker recovery keys are 48 digits, which cryptsetup wants as eight groups
/// of six joined by dashes. Accept them with spaces or without separators too.
fn normalize_key(kind: FsType, key: &str) -> String {
    let digits: String = key.chars().filter(char::is_ascii_digit).collect();
    let only_digits = key
        .chars()
        .all(|c| c.is_ascii_digit() || c == '-' || c.is_whitespace());
    if kind == FsType::BitLocker && only_digits && digits.len() == 48 {
        let groups: Vec<&str> = (0..8).map(|i| &digits[i * 6..i * 6 + 6]).collect();
        return groups.join("-");
    }
    key.to_string()
}

/// Lock the volume behind `mapper` again. If something still has it open, the
/// kernel locks it as soon as that is done.
pub(crate) fn close(mapper: &Path) -> Result<()> {
    let name = mapper.file_name().unwrap_or_default();
    run(Command::new("cryptsetup")
        .args(["close", "--deferred"])
        .arg(name))
}

fn activate_lvm() -> Result<()> {
    run(Command::new("vgchange").args(["--activate", "y"]))
}

fn run(command: &mut Command) -> Result<()> {
    let name = command.get_program().to_string_lossy().into_owned();
    let out = command
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("Could not run {name}"))?;
    if !out.status.success() {
        bail!(
            "{name} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

fn mapper_name(device: &Path) -> String {
    let name = device.file_name().unwrap_or_default().to_string_lossy();
    format!("{MAPPER_PREFIX}{name}")
}

/// Where the unlocked contents of `device` appear.
fn mapper_path(device: &Path) -> PathBuf {
    Path::new("/dev/mapper").join(mapper_name(device))
}

/// Whether `source` (a mount's device) is a volume IronKey unlocked.
pub(crate) fn is_unlocked_volume(source: &Path) -> bool {
    source
        .strip_prefix("/dev/mapper")
        .is_ok_and(|name| name.to_string_lossy().starts_with(MAPPER_PREFIX))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECOVERY_KEY: &str = "111111-222222-333333-444444-555555-666666-777777-888888";

    /// A stand-in for cryptsetup: records its arguments and stdin, and accepts
    /// only `right`.
    struct FakeCryptsetup {
        dir: PathBuf,
    }

    impl FakeCryptsetup {
        fn new(name: &str, right: &str) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("ik-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let bin = dir.join("cryptsetup");
            let d = dir.display();
            std::fs::write(
                &bin,
                format!(
                    "#!/bin/sh\necho \"$@\" > {d}/args\ncat > {d}/stdin\n\
                     [ \"$(cat {d}/stdin)\" = '{right}' ] || exit 2\n"
                ),
            )
            .unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            Self { dir }
        }

        fn open(&self, kind: FsType, key: &str, read_only: bool) -> Result<PathBuf> {
            let bin = self.dir.join("cryptsetup");
            open(&bin, Path::new("/dev/sdb1"), kind, key, read_only)
        }

        fn args(&self) -> String {
            std::fs::read_to_string(self.dir.join("args")).unwrap()
        }
    }

    impl Drop for FakeCryptsetup {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.dir).ok();
        }
    }

    #[test]
    fn bitlocker_opens_with_a_recovery_key_and_keeps_it_out_of_the_arguments() {
        let fake = FakeCryptsetup::new("bitlk", RECOVERY_KEY);
        let typed = RECOVERY_KEY.replace('-', " ");
        let mapper = fake.open(FsType::BitLocker, &typed, true).unwrap();
        assert_eq!(mapper, Path::new("/dev/mapper/ironkey_sdb1"));
        assert_eq!(
            fake.args().trim(),
            "open --tries 1 --type bitlk --readonly /dev/sdb1 ironkey_sdb1"
        );
    }

    #[test]
    fn a_wrong_key_is_reported_without_repeating_it() {
        let fake = FakeCryptsetup::new("wrong", "right");
        let err = fake.open(FsType::BitLocker, "hunter2", true).unwrap_err();
        assert_eq!(format!("{err:#}"), "Wrong passphrase or recovery key");
    }

    #[test]
    fn write_access_is_only_requested_when_asked_for() {
        let fake = FakeCryptsetup::new("rw", "pw");
        fake.open(FsType::Luks, "pw", false).unwrap();
        assert_eq!(
            fake.args().trim(),
            "open --tries 1 --type luks /dev/sdb1 ironkey_sdb1"
        );
    }

    #[test]
    fn unencrypted_volumes_are_refused() {
        assert!(open_args(Path::new("/dev/sdb1"), FsType::Ext4, true).is_err());
    }

    #[test]
    fn only_recovery_keys_are_reformatted() {
        let plain = RECOVERY_KEY.replace('-', "");
        assert_eq!(normalize_key(FsType::BitLocker, &plain), RECOVERY_KEY);
        assert_eq!(normalize_key(FsType::BitLocker, "1234 5678"), "1234 5678");
        assert_eq!(normalize_key(FsType::Luks, &plain), plain);
    }

    #[test]
    fn recognises_its_own_mappings() {
        assert!(is_unlocked_volume(Path::new("/dev/mapper/ironkey_sda2")));
        assert!(!is_unlocked_volume(Path::new("/dev/mapper/fedora-root")));
        assert!(!is_unlocked_volume(Path::new("/dev/sda2")));
    }
}
