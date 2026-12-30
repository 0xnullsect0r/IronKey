//! Unlocks real encrypted images. Needs root, loop devices and dm-crypt:
//!
//! ```text
//! CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER=sudo \
//!     cargo test -p ironkey-mount --test unlock -- --ignored
//! ```
#![cfg(target_os = "linux")]

use ironkey_mount::{unlock, unmount, MountOptions, Unlocked};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PASSPHRASE: &str = "correct horse battery staple";

fn run(program: &str, args: &[&str], stdin: &str) -> String {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{program} {args:?} failed");
    String::from_utf8(out.stdout).unwrap()
}

/// A LUKS image on a loop device, holding an ext4 filesystem with one file.
struct LuksDisk {
    dir: PathBuf,
    device: String,
}

impl LuksDisk {
    fn new(version: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ik-{version}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("files")).unwrap();
        std::fs::write(dir.join("files/hello.txt"), "recovered\n").unwrap();
        let image = dir.join("disk.img");
        std::fs::File::create(&image)
            .unwrap()
            .set_len(48 << 20)
            .unwrap();
        let image = image.to_str().unwrap();

        // A cheap key derivation: this tests unlocking, not its strength.
        let format = ["luksFormat", "--batch-mode", "--pbkdf-force-iterations"];
        let format = [&format[..], &["1000", "--pbkdf", "pbkdf2", "--type"]].concat();
        run(
            "cryptsetup",
            &[&format[..], &[version, image]].concat(),
            PASSPHRASE,
        );
        let device = run("losetup", &["--find", "--show", image], "");
        let device = device.trim().to_string();
        let name = format!("ik-setup-{version}");
        run("cryptsetup", &["open", &device, &name], PASSPHRASE);
        let mapper = format!("/dev/mapper/{name}");
        let files = dir.join("files");
        run(
            "mkfs.ext4",
            &["-q", "-d", files.to_str().unwrap(), &mapper],
            "",
        );
        run("cryptsetup", &["close", &name], "");
        Self { dir, device }
    }

    fn unlock(&self, key: &str, read_only: bool) -> anyhow::Result<PathBuf> {
        let opts = MountOptions {
            read_only,
            mount_point: Some(self.dir.join("mnt")),
        };
        match unlock(Path::new(&self.device), key, &opts)? {
            Unlocked::Mounted(handle) => Ok(handle.mount_point),
            Unlocked::Lvm => panic!("not an LVM disk"),
        }
    }

    fn is_unlocked(&self) -> bool {
        let name = Path::new(&self.device).file_name().unwrap();
        Path::new("/dev/mapper")
            .join(format!("ironkey_{}", name.to_str().unwrap()))
            .exists()
    }

    fn checksum(&self) -> String {
        run(
            "sha256sum",
            &[self.dir.join("disk.img").to_str().unwrap()],
            "",
        )
    }
}

impl Drop for LuksDisk {
    fn drop(&mut self) {
        unmount(&self.dir.join("mnt")).ok();
        run("losetup", &["--detach", &self.device], "");
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

fn unlocks_reads_and_locks_again(version: &str) {
    let disk = LuksDisk::new(version);
    let before = disk.checksum();

    let error = disk.unlock("wrong", true).unwrap_err();
    assert_eq!(format!("{error:#}"), "Wrong passphrase or recovery key");
    assert!(!disk.is_unlocked());

    // Twice: locking must leave nothing behind that blocks the next unlock.
    for _ in 0..2 {
        let mount = disk.unlock(PASSPHRASE, true).unwrap();
        let text = std::fs::read_to_string(mount.join("hello.txt")).unwrap();
        assert_eq!(text, "recovered\n");
        assert!(std::fs::write(mount.join("new.txt"), "x").is_err());
        unmount(&mount).unwrap();
        assert!(!disk.is_unlocked());
    }
    assert_eq!(
        disk.checksum(),
        before,
        "a read-only unlock wrote to the disk"
    );

    let mount = disk.unlock(PASSPHRASE, false).unwrap();
    std::fs::write(mount.join("new.txt"), "x").unwrap();
    unmount(&mount).unwrap();
}

#[test]
#[ignore = "needs root"]
fn luks1() {
    unlocks_reads_and_locks_again("luks1");
}

#[test]
#[ignore = "needs root"]
fn luks2() {
    unlocks_reads_and_locks_again("luks2");
}
