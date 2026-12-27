//! Detect operating systems installed on the machine's disks and boot a chosen
//! one.
//!
//! Detection uses `os-prober`, whose output is a stable colon-separated format.
//! Booting a detected Linux install is attempted via `kexec`: we locate a
//! kernel + initrd (either from os-prober's partition hint mounted under
//! `/boot`, or supplied explicitly) and `kexec -l` + `kexec -e` into it.
//!
//! Full automatic kexec of *arbitrary* installs is inherently best-effort (the
//! correct kernel command line and microcode vary per distro); Windows / macOS
//! cannot be kexec'd and must be chainloaded by firmware. See the TODOs on
//! [`kexec_boot`].

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

// ──────────────────────────────────────────────────────────────────────────────
// Public types
// ──────────────────────────────────────────────────────────────────────────────

/// Broad class of a detected operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OsKind {
    Linux,
    Windows,
    MacOs,
    Unknown,
}

impl OsKind {
    /// Classify from os-prober's short "type"/boot field (e.g. `linux`,
    /// `chain`, `macosx`) or long name.
    pub fn classify(boot_type: &str, long_name: &str) -> OsKind {
        let b = boot_type.to_ascii_lowercase();
        let n = long_name.to_ascii_lowercase();
        if b.contains("linux") || n.contains("linux") || n.contains("gnu") {
            OsKind::Linux
        } else if b.contains("macos") || b.contains("osx") || n.contains("mac os") {
            OsKind::MacOs
        } else if b.contains("chain") || n.contains("windows") {
            // os-prober reports Windows as a `chain` loader.
            OsKind::Windows
        } else {
            OsKind::Unknown
        }
    }

    /// Whether this OS can, in principle, be booted via kexec.
    pub fn kexec_capable(&self) -> bool {
        matches!(self, OsKind::Linux)
    }
}

/// An operating system discovered on a local disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedOs {
    /// Partition device holding the OS, e.g. `/dev/sda2`.
    pub device: String,
    /// Human-readable name reported by os-prober, e.g. `Windows 10` / `Ubuntu`.
    pub name: String,
    /// Broad OS class.
    pub kind: OsKind,
    /// Kernel image path (set once a kernel has been located for kexec).
    pub kernel: Option<PathBuf>,
    /// Initrd / initramfs path (set alongside `kernel`).
    pub initrd: Option<PathBuf>,
}

// ──────────────────────────────────────────────────────────────────────────────
// os-prober parsing (pure)
// ──────────────────────────────────────────────────────────────────────────────

/// Parse the output of `os-prober`.
///
/// Each line is colon-separated:
/// ```text
/// <partition>:<long name>:<short label>:<boot type>
/// ```
/// e.g.
/// ```text
/// /dev/sda1:Windows 10 (loader):Windows:chain
/// /dev/sdb2:Ubuntu 22.04 LTS:Ubuntu:linux
/// ```
pub fn parse_os_prober(output: &str) -> Vec<DetectedOs> {
    let mut result = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() < 2 {
            continue;
        }
        let device = fields[0].trim().to_string();
        if device.is_empty() {
            continue;
        }
        let long_name = fields.get(1).map(|s| s.trim()).unwrap_or("");
        let boot_type = fields.get(3).map(|s| s.trim()).unwrap_or("");
        let name = if long_name.is_empty() {
            device.clone()
        } else {
            long_name.to_string()
        };
        result.push(DetectedOs {
            device,
            name,
            kind: OsKind::classify(boot_type, long_name),
            kernel: None,
            initrd: None,
        });
    }
    result
}

/// From a directory listing of a `/boot` directory, pick the best (newest-named)
/// kernel + matching initrd. Pure so it is testable without a real `/boot`.
///
/// `entries` is the list of filenames present in the boot directory.
pub fn pick_kernel_initrd(entries: &[String]) -> Option<(String, String)> {
    let mut kernels: Vec<&String> = entries
        .iter()
        .filter(|e| e.starts_with("vmlinuz") || e.starts_with("vmlinux"))
        .collect();
    // Prefer the lexicographically greatest (usually the highest version).
    kernels.sort();
    let kernel = kernels.last()?;

    // Derive the version suffix (everything after the first '-').
    let version = kernel.split_once('-').map(|x| x.1);

    // Find an initrd/initramfs, preferring one that shares the version suffix.
    let mut best_initrd: Option<&String> = None;
    for e in entries {
        if e.starts_with("initrd") || e.starts_with("initramfs") {
            match version {
                Some(v) if e.contains(v) => return Some(((*kernel).clone(), e.clone())),
                _ => {
                    if best_initrd.is_none() {
                        best_initrd = Some(e);
                    }
                }
            }
        }
    }
    best_initrd.map(|i| ((*kernel).clone(), i.clone()))
}

// ──────────────────────────────────────────────────────────────────────────────
// kexec argument builders (pure)
// ──────────────────────────────────────────────────────────────────────────────

/// Build the `kexec -l` (load) argument vector.
pub fn build_kexec_load_args(kernel: &Path, initrd: &Path, cmdline: &str) -> Vec<String> {
    vec![
        "-l".to_string(),
        kernel.to_string_lossy().into_owned(),
        format!("--initrd={}", initrd.to_string_lossy()),
        format!("--command-line={}", cmdline),
    ]
}

/// Build the `kexec -e` (execute / reboot into loaded kernel) argument vector.
pub fn build_kexec_exec_args() -> Vec<String> {
    vec!["-e".to_string()]
}

// ──────────────────────────────────────────────────────────────────────────────
// Detection + boot (Linux-gated)
// ──────────────────────────────────────────────────────────────────────────────

/// Detect operating systems installed on local disks by running `os-prober`.
///
/// Requires root (os-prober mounts candidate partitions read-only).
#[cfg(target_os = "linux")]
pub fn detect_installed_oses() -> Result<Vec<DetectedOs>> {
    use std::process::Command;

    let output = Command::new("os-prober")
        .output()
        .context("Failed to execute os-prober (is it installed?)")?;
    if !output.status.success() {
        bail!(
            "os-prober failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(parse_os_prober(&String::from_utf8_lossy(&output.stdout)))
}

#[cfg(not(target_os = "linux"))]
pub fn detect_installed_oses() -> Result<Vec<DetectedOs>> {
    bail!("OS detection is only supported on Linux");
}

/// Locate a kernel + initrd for a Linux install mounted at `root_mount`.
///
/// Scans `<root_mount>/boot` (and falls back to `<root_mount>` itself) for
/// `vmlinuz*` / `initrd*|initramfs*`, returning absolute paths.
#[cfg(target_os = "linux")]
pub fn find_kernel_initrd(root_mount: &Path) -> Option<(PathBuf, PathBuf)> {
    for sub in ["boot", "."] {
        let dir = root_mount.join(sub);
        let entries: Vec<String> = match std::fs::read_dir(&dir) {
            Ok(rd) => rd
                .filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .collect(),
            Err(_) => continue,
        };
        if let Some((k, i)) = pick_kernel_initrd(&entries) {
            return Some((dir.join(k), dir.join(i)));
        }
    }
    None
}

/// Best-effort boot of a detected Linux install via kexec.
///
/// The caller must populate `os.kernel` and `os.initrd` (use
/// [`find_kernel_initrd`] after mounting `os.device`). `cmdline` is the kernel
/// command line (typically `root=<device> ro`).
///
/// This loads the kernel with `kexec -l` and then jumps into it with
/// `kexec -e`, which replaces the running system. It therefore does not return
/// on success.
///
/// Use [`derive_kernel_cmdline`] to build `cmdline` from the installed system's
/// own boot configuration. CPU microcode is not loaded separately (most distros
/// bundle it into the initramfs). Windows / macOS are not kexec-capable and
/// must be chainloaded by firmware (GRUB "Boot an installed OS" menu).
#[cfg(target_os = "linux")]
pub fn kexec_boot(os: &DetectedOs, cmdline: &str) -> Result<()> {
    use std::process::Command;

    if !os.kind.kexec_capable() {
        bail!(
            "{:?} ({}) cannot be booted via kexec; chainload via firmware instead",
            os.kind,
            os.name
        );
    }
    let kernel = os
        .kernel
        .as_ref()
        .context("No kernel path set on DetectedOs (call find_kernel_initrd first)")?;
    let initrd = os
        .initrd
        .as_ref()
        .context("No initrd path set on DetectedOs")?;

    let load_args = build_kexec_load_args(kernel, initrd, cmdline);
    log::info!("kexec {:?}", load_args);
    let load = Command::new("kexec")
        .args(&load_args)
        .status()
        .context("Failed to run kexec -l (is kexec-tools installed?)")?;
    if !load.success() {
        bail!("kexec -l failed with {}", load);
    }

    let exec = Command::new("kexec")
        .args(build_kexec_exec_args())
        .status()
        .context("Failed to run kexec -e")?;
    if !exec.success() {
        bail!("kexec -e failed with {}", exec);
    }
    Ok(())
}

// ──────────────────────────────────────────────────────────────────────────────
// Kernel command line
// ──────────────────────────────────────────────────────────────────────────────

/// Drop tokens that only mean something to the original bootloader
/// (`BOOT_IMAGE=`, `initrd=`) or that reference unexpanded GRUB/BLS variables.
fn clean_cmdline_tokens<'a>(tokens: impl Iterator<Item = &'a str>) -> Vec<String> {
    tokens
        .filter(|t| !t.is_empty())
        .filter(|t| !t.starts_with("BOOT_IMAGE=") && !t.starts_with("initrd="))
        .filter(|t| !t.contains('$'))
        .map(str::to_string)
        .collect()
}

/// Kernel arguments from the first `linux`/`linuxefi` line of a grub.cfg
/// (everything after the kernel path).
pub fn cmdline_from_grub_cfg(cfg: &str) -> Option<Vec<String>> {
    cfg.lines().map(str::trim).find_map(|l| {
        let mut it = l.split_whitespace();
        match it.next() {
            Some("linux") | Some("linuxefi") | Some("linux16") => {
                it.next()?; // kernel path
                Some(clean_cmdline_tokens(it))
            }
            _ => None,
        }
    })
}

/// Kernel arguments from a Boot Loader Specification entry (`options …`).
pub fn cmdline_from_bls_entry(entry: &str) -> Option<Vec<String>> {
    entry.lines().map(str::trim).find_map(|l| {
        l.strip_prefix("options")
            .filter(|r| r.starts_with(char::is_whitespace))
            .map(|r| clean_cmdline_tokens(r.split_whitespace()))
    })
}

/// `GRUB_CMDLINE_LINUX` + `GRUB_CMDLINE_LINUX_DEFAULT` from /etc/default/grub.
pub fn cmdline_from_default_grub(text: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut found = false;
    for key in ["GRUB_CMDLINE_LINUX", "GRUB_CMDLINE_LINUX_DEFAULT"] {
        let prefix = format!("{key}=");
        if let Some(v) = text
            .lines()
            .map(str::trim)
            .find_map(|l| l.strip_prefix(&prefix))
        {
            found = true;
            let v = v.trim().trim_matches(|c| c == '"' || c == '\'');
            out.extend(clean_cmdline_tokens(v.split_whitespace()));
        }
    }
    found.then_some(out)
}

/// Make sure the command line names the root filesystem and a mount mode.
///
/// `root` is what to use when no `root=` is present: `UUID=…` when known,
/// otherwise the device path.
pub fn finalize_cmdline(mut args: Vec<String>, root: &str) -> String {
    if !args.iter().any(|a| a.starts_with("root=")) {
        args.insert(0, format!("root={root}"));
    }
    if !args.iter().any(|a| a == "ro" || a == "rw") {
        args.insert(1, "ro".to_string());
    }
    args.join(" ")
}

/// Build the kernel command line for kexec from the installed system mounted
/// at `root_mount`, in order of preference: `/etc/kernel/cmdline`
/// (kernel-install / systemd-boot), the first BLS entry under
/// `/boot/loader/entries`, the first `linux` line of grub.cfg, then
/// `/etc/default/grub`. `root` (`UUID=…` or a device path) is added when the
/// configuration does not name a root filesystem itself.
pub fn derive_kernel_cmdline(root_mount: &Path, root: &str) -> String {
    derive_kernel_cmdline_in(root_mount, &root_mount.join("boot"), root)
}

/// Like [`derive_kernel_cmdline`], but with the boot files (BLS entries,
/// grub.cfg) under `boot_dir`, for systems whose `/boot` is a separate
/// partition mounted elsewhere.
pub fn derive_kernel_cmdline_in(root_mount: &Path, boot_dir: &Path, root: &str) -> String {
    let read = |rel: &str| std::fs::read_to_string(root_mount.join(rel)).ok();
    let read_boot = |rel: &str| std::fs::read_to_string(boot_dir.join(rel)).ok();
    let from_kernel_cmdline = || {
        read("etc/kernel/cmdline")
            .map(|t| clean_cmdline_tokens(t.split_whitespace()))
            .filter(|v| !v.is_empty())
    };
    let from_bls = || {
        let dir = boot_dir.join("loader/entries");
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "conf"))
            .collect();
        entries.sort();
        // Newest kernel's entry sorts last.
        entries.iter().rev().find_map(|p| {
            std::fs::read_to_string(p)
                .ok()
                .and_then(|t| cmdline_from_bls_entry(&t))
        })
    };
    let from_grub_cfg = || {
        ["grub/grub.cfg", "grub2/grub.cfg"]
            .iter()
            .find_map(|p| read_boot(p).and_then(|t| cmdline_from_grub_cfg(&t)))
    };
    let from_default = || read("etc/default/grub").and_then(|t| cmdline_from_default_grub(&t));

    let args = from_kernel_cmdline()
        .or_else(from_bls)
        .or_else(from_grub_cfg)
        .or_else(from_default)
        .unwrap_or_default();
    finalize_cmdline(args, root)
}

/// The device spec (`UUID=…`, `PARTUUID=…`, `LABEL=…` or a path) that an
/// installed system's /etc/fstab mounts at `/boot`, if `/boot` is separate.
pub fn fstab_boot_spec(fstab: &str) -> Option<String> {
    fstab.lines().find_map(|l| {
        let l = l.trim();
        if l.starts_with('#') {
            return None;
        }
        let mut it = l.split_whitespace();
        let (spec, mp) = (it.next()?, it.next()?);
        (mp == "/boot").then(|| spec.to_string())
    })
}

/// Resolve an fstab device spec to a device path via /dev/disk/by-*.
pub fn resolve_fstab_spec(spec: &str) -> Option<PathBuf> {
    let by = |dir: &str, v: &str| {
        let p = Path::new("/dev/disk").join(dir).join(v.trim_matches('"'));
        std::fs::canonicalize(p).ok()
    };
    if let Some(v) = spec.strip_prefix("UUID=") {
        by("by-uuid", v)
    } else if let Some(v) = spec.strip_prefix("PARTUUID=") {
        by("by-partuuid", v)
    } else if let Some(v) = spec.strip_prefix("LABEL=") {
        by("by-label", v)
    } else if spec.starts_with('/') {
        Some(PathBuf::from(spec))
    } else {
        None
    }
}

#[cfg(not(target_os = "linux"))]
pub fn find_kernel_initrd(_root_mount: &Path) -> Option<(PathBuf, PathBuf)> {
    None
}

#[cfg(not(target_os = "linux"))]
pub fn kexec_boot(_os: &DetectedOs, _cmdline: &str) -> Result<()> {
    bail!("kexec boot is only supported on Linux");
}

// ──────────────────────────────────────────────────────────────────────────────
// Tests
// ──────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fstab_boot_spec_finds_separate_boot_only() {
        let fstab = "# /etc/fstab\nUUID=aaa / ext4 defaults 0 1\nUUID=bbb /boot ext4 defaults 0 2\nUUID=ccc /boot/efi vfat umask=0077 0 1\n";
        assert_eq!(fstab_boot_spec(fstab).as_deref(), Some("UUID=bbb"));
        assert_eq!(
            fstab_boot_spec("UUID=aaa / ext4 defaults 0 1\n#UUID=x /boot ext4 d 0 0"),
            None
        );
    }

    #[test]
    fn cmdline_read_from_separate_boot_dir() {
        let base = std::env::temp_dir().join(format!("ik-sepboot-{}", std::process::id()));
        let (root, boot) = (base.join("root"), base.join("boot"));
        std::fs::create_dir_all(root.join("etc")).unwrap();
        std::fs::create_dir_all(boot.join("grub")).unwrap();
        std::fs::write(
            boot.join("grub/grub.cfg"),
            "menuentry x {\n linux /vmlinuz-6 root=/dev/mapper/vg-root ro quiet\n}\n",
        )
        .unwrap();
        assert_eq!(
            derive_kernel_cmdline_in(&root, &boot, "UUID=u"),
            "root=/dev/mapper/vg-root ro quiet"
        );
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn grub_cfg_cmdline_skips_boot_image_and_vars() {
        let cfg = "menuentry 'Debian' {\n\tlinux\t/boot/vmlinuz-6.1.0 BOOT_IMAGE=/vmlinuz root=UUID=abcd ro quiet $vt_handoff\n\tinitrd /boot/initrd.img\n}";
        assert_eq!(
            cmdline_from_grub_cfg(cfg).unwrap(),
            vec!["root=UUID=abcd", "ro", "quiet"]
        );
    }

    #[test]
    fn bls_entry_options() {
        let e = "title Fedora\nlinux /vmlinuz-6.8\noptions root=UUID=1234 ro rhgb quiet\n";
        assert_eq!(
            cmdline_from_bls_entry(e).unwrap(),
            vec!["root=UUID=1234", "ro", "rhgb", "quiet"]
        );
        assert!(cmdline_from_bls_entry("optionsfoo bar").is_none());
    }

    #[test]
    fn default_grub_combines_both_keys() {
        let t = "GRUB_DEFAULT=0\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\nGRUB_CMDLINE_LINUX=\"resume=UUID=ff\"\n";
        assert_eq!(
            cmdline_from_default_grub(t).unwrap(),
            vec!["resume=UUID=ff", "quiet", "splash"]
        );
        assert!(cmdline_from_default_grub("GRUB_DEFAULT=0").is_none());
    }

    #[test]
    fn finalize_adds_root_and_ro_only_when_missing() {
        assert_eq!(finalize_cmdline(vec![], "UUID=x"), "root=UUID=x ro");
        assert_eq!(
            finalize_cmdline(vec!["quiet".into()], "/dev/sda2"),
            "root=/dev/sda2 ro quiet"
        );
        assert_eq!(
            finalize_cmdline(vec!["root=/dev/vg/root".into(), "rw".into()], "UUID=x"),
            "root=/dev/vg/root rw"
        );
    }

    #[test]
    fn derive_prefers_etc_kernel_cmdline_then_falls_back() {
        let dir = std::env::temp_dir().join(format!("ik-cmdline-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("etc/default")).unwrap();
        std::fs::write(
            dir.join("etc/default/grub"),
            "GRUB_CMDLINE_LINUX=\"quiet\"\n",
        )
        .unwrap();
        assert_eq!(
            derive_kernel_cmdline(&dir, "UUID=u"),
            "root=UUID=u ro quiet"
        );
        std::fs::create_dir_all(dir.join("etc/kernel")).unwrap();
        std::fs::write(dir.join("etc/kernel/cmdline"), "root=UUID=k rw\n").unwrap();
        assert_eq!(derive_kernel_cmdline(&dir, "UUID=u"), "root=UUID=k rw");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parse_mixed_os_prober() {
        let out = "\
/dev/sda1:Windows 10 (loader):Windows:chain
/dev/sdb2:Ubuntu 22.04 LTS:Ubuntu:linux
/dev/sdc1:Mac OS X:macosx:macosx
";
        let oses = parse_os_prober(out);
        assert_eq!(oses.len(), 3);

        assert_eq!(oses[0].device, "/dev/sda1");
        assert_eq!(oses[0].name, "Windows 10 (loader)");
        assert_eq!(oses[0].kind, OsKind::Windows);
        assert!(!oses[0].kind.kexec_capable());

        assert_eq!(oses[1].device, "/dev/sdb2");
        assert_eq!(oses[1].kind, OsKind::Linux);
        assert!(oses[1].kind.kexec_capable());

        assert_eq!(oses[2].kind, OsKind::MacOs);
    }

    #[test]
    fn parse_ignores_blank_and_malformed() {
        let out = "\n#comment\nnotcolons\n/dev/sda1:Debian:Debian:linux\n";
        let oses = parse_os_prober(out);
        assert_eq!(oses.len(), 1);
        assert_eq!(oses[0].name, "Debian");
    }

    #[test]
    fn classify_variants() {
        assert_eq!(OsKind::classify("linux", "Fedora Linux"), OsKind::Linux);
        assert_eq!(OsKind::classify("chain", "Windows 11"), OsKind::Windows);
        assert_eq!(OsKind::classify("macosx", "Mac OS X"), OsKind::MacOs);
        assert_eq!(OsKind::classify("weird", "Something"), OsKind::Unknown);
    }

    #[test]
    fn pick_kernel_matches_version() {
        let entries = vec![
            "vmlinuz-6.1.0-18-amd64".to_string(),
            "vmlinuz-5.10.0-26-amd64".to_string(),
            "initrd.img-6.1.0-18-amd64".to_string(),
            "initrd.img-5.10.0-26-amd64".to_string(),
            "config-6.1.0-18-amd64".to_string(),
        ];
        let (k, i) = pick_kernel_initrd(&entries).unwrap();
        assert_eq!(k, "vmlinuz-6.1.0-18-amd64");
        assert_eq!(i, "initrd.img-6.1.0-18-amd64");
    }

    #[test]
    fn pick_kernel_none_when_absent() {
        let entries = vec!["config-6.1".to_string(), "System.map".to_string()];
        assert!(pick_kernel_initrd(&entries).is_none());
    }

    #[test]
    fn kexec_load_args_shape() {
        let args = build_kexec_load_args(
            Path::new("/boot/vmlinuz"),
            Path::new("/boot/initrd.img"),
            "root=/dev/sda2 ro",
        );
        assert_eq!(args[0], "-l");
        assert_eq!(args[1], "/boot/vmlinuz");
        assert_eq!(args[2], "--initrd=/boot/initrd.img");
        assert_eq!(args[3], "--command-line=root=/dev/sda2 ro");
    }
}
