//! IronKey build automation.
//!
//! Run via the workspace alias (if configured in the repo's `.cargo/config.toml`):
//!   cargo xtask <command>
//! or always, without any alias:
//!   cargo run -p xtask -- <command>
//!
//! Commands:
//!   build-app [--release]        Compile the `ironkey` binary (crate: ironkey-app)
//!   build-rootfs                 Show how the live rootfs is assembled (informational)
//!   build-iso [--output FILE]    Build the bootable ISO by invoking os/build.sh
//!   qemu [--iso FILE] [--memory] Boot a built ISO in QEMU (mirrors write-usb.sh --qemu)
//!   test                         Run the workspace test suite

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

#[derive(Parser)]
#[command(
    name = "xtask",
    about = "IronKey build automation",
    version = env!("CARGO_PKG_VERSION")
)]
struct Args {
    #[command(subcommand)]
    cmd: SubCmd,
}

#[derive(Subcommand)]
enum SubCmd {
    /// Build the IronKey application binary (crate: ironkey-app, binary: ironkey)
    BuildApp {
        /// Build in release mode
        #[arg(long)]
        release: bool,
    },
    /// Describe how the live rootfs is assembled (informational; the real work
    /// happens inside os/build.sh, which needs root/debootstrap)
    BuildRootfs,
    /// Build a bootable ISO image by invoking os/build.sh
    BuildIso {
        /// Output ISO file path
        #[arg(long, default_value = "ironkey.iso")]
        output: String,
    },
    /// Boot a built ISO in QEMU (mirrors `write-usb.sh --qemu`)
    Qemu {
        /// ISO to boot. Defaults to the newest ironkey-*.iso (then any *.iso) in the repo root.
        #[arg(long)]
        iso: Option<String>,
        /// Guest memory size passed to QEMU's -m flag
        #[arg(long, default_value = "2G")]
        memory: String,
    },
    /// Run the full workspace test suite
    Test,
}

fn main() -> Result<()> {
    let args = Args::parse();
    match args.cmd {
        SubCmd::BuildApp { release } => build_app(release),
        SubCmd::BuildRootfs => build_rootfs(),
        SubCmd::BuildIso { output } => build_iso(&output),
        SubCmd::Qemu { iso, memory } => qemu(iso, &memory),
        SubCmd::Test => run_tests(),
    }
}

/// Absolute path to the repository root.
///
/// The `xtask` crate lives at `<repo>/xtask`, so the repo root is this crate's
/// parent directory. Using `CARGO_MANIFEST_DIR` makes path resolution
/// independent of the caller's current working directory.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Run a `cargo` subcommand from the repo root.
fn cargo(args: &[&str]) -> Result<()> {
    let status = Command::new("cargo")
        .args(args)
        .current_dir(repo_root())
        .status()
        .context("Failed to invoke cargo")?;
    if !status.success() {
        anyhow::bail!("cargo {} failed (exit: {})", args[0], status);
    }
    Ok(())
}

/// Run an external command, mapping spawn/exit failures to a readable error.
fn run(cmd: &mut Command, label: &str) -> Result<()> {
    let status = cmd
        .status()
        .with_context(|| format!("Failed to invoke {label}"))?;
    if !status.success() {
        anyhow::bail!("{label} failed (exit: {status})");
    }
    Ok(())
}

fn build_app(release: bool) -> Result<()> {
    println!("▶ Building ironkey binary…");
    let mut args = vec!["build", "-p", "ironkey-app"];
    if release {
        args.push("--release");
    }
    cargo(&args)?;
    let profile = if release { "release" } else { "debug" };
    let bin = repo_root().join("target").join(profile).join("ironkey");
    println!("✔ Binary at: {}", bin.display());
    Ok(())
}

fn build_rootfs() -> Result<()> {
    let root = repo_root();
    println!("▶ Live rootfs is assembled by os/build.sh (requires root + debootstrap).");
    println!("  This command only reports where the pieces live; it does not build.");

    let rootfs_cfg = root.join("os/rootfs");
    if !rootfs_cfg.exists() {
        anyhow::bail!("os/rootfs directory not found at {}", rootfs_cfg.display());
    }
    println!("  Config overlay : {}", rootfs_cfg.display());
    println!("  Build script   : {}", root.join("os/build.sh").display());
    println!("  Run the full build with: cargo run -p xtask -- build-iso");
    Ok(())
}

fn build_iso(output: &str) -> Result<()> {
    let root = repo_root();
    let script = root.join("os/build.sh");
    if !script.exists() {
        anyhow::bail!("Build script not found: {}", script.display());
    }

    // Build the binary first as the current (unprivileged) user, then hand it to
    // os/build.sh via IRONKEY_PREBUILT. This mirrors write-usb.sh and avoids
    // running cargo as root when the script is invoked with sudo.
    build_app(true)?;
    let prebuilt = root.join("target/release/ironkey");

    println!("▶ Building bootable ISO: {output}");
    println!("  Invoking os/build.sh (needs root on Debian/Ubuntu, or Docker elsewhere)…");

    let mut cmd = Command::new("bash");
    cmd.arg(&script).arg(output).current_dir(&root);
    if prebuilt.exists() {
        cmd.env("IRONKEY_PREBUILT", &prebuilt);
    }
    run(&mut cmd, "os/build.sh")
}

/// OVMF firmware locations to probe, in priority order (matches write-usb.sh).
const OVMF_CANDIDATES: &[&str] = &[
    "/usr/share/ovmf/OVMF.fd",
    "/usr/share/edk2/x64/OVMF.fd",
    "/usr/share/edk2-ovmf/x64/OVMF_CODE.fd",
    "/usr/share/OVMF/OVMF_CODE.fd",
];

fn qemu(iso: Option<String>, memory: &str) -> Result<()> {
    let root = repo_root();
    let iso_path = resolve_iso(&root, iso.as_deref())?;
    println!("▶ Booting ISO in QEMU: {}", iso_path.display());

    let kvm = std::fs::File::open("/dev/kvm").is_ok();
    if kvm {
        println!("  KVM acceleration enabled.");
    } else {
        println!("  /dev/kvm not readable — running without KVM (slow).");
    }

    let ovmf = first_existing(OVMF_CANDIDATES, |p| Path::new(p).exists());
    match ovmf {
        Some(p) => println!("  UEFI firmware: {p}"),
        None => println!("  OVMF not found — booting in legacy BIOS mode (install the 'ovmf'/'edk2-ovmf' package)."),
    }

    let mut cmd = qemu_command(&iso_path, memory, kvm, ovmf);
    run(&mut cmd, "qemu-system-x86_64").context(
        "QEMU failed to start (install qemu-system-x86_64 and ensure a display is available)",
    )
}

/// Resolve which ISO to boot: an explicit path, else the newest candidate in `dir`.
fn resolve_iso(dir: &Path, explicit: Option<&str>) -> Result<PathBuf> {
    if let Some(path) = explicit {
        let p = PathBuf::from(path);
        if !p.exists() {
            anyhow::bail!("ISO not found: {}", p.display());
        }
        return Ok(p);
    }

    let mut candidates: Vec<(PathBuf, SystemTime)> = Vec::new();
    let entries = std::fs::read_dir(dir)
        .with_context(|| format!("Failed to read directory {}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("iso") {
            continue;
        }
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        candidates.push((path, mtime));
    }

    select_iso(&candidates).with_context(|| {
        format!(
            "No .iso found in {}. Build one first with: cargo run -p xtask -- build-iso",
            dir.display()
        )
    })
}

/// Pick the ISO to boot from a set of `(path, mtime)` candidates.
///
/// Prefers the newest `ironkey-*.iso`; if none match that pattern, falls back to
/// the newest `*.iso`.
fn select_iso(candidates: &[(PathBuf, SystemTime)]) -> Option<PathBuf> {
    let newest = |pred: &dyn Fn(&str) -> bool| {
        candidates
            .iter()
            .filter(|(p, _)| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(pred)
                    .unwrap_or(false)
            })
            .max_by_key(|(_, t)| *t)
            .map(|(p, _)| p.clone())
    };

    newest(&|n| n.starts_with("ironkey-") && n.ends_with(".iso"))
        .or_else(|| newest(&|n| n.ends_with(".iso")))
}

/// Return the first path for which `exists` is true.
fn first_existing<'a>(paths: &'a [&'a str], exists: impl Fn(&str) -> bool) -> Option<&'a str> {
    paths.iter().copied().find(|p| exists(p))
}

/// Build the QEMU invocation (mirrors the flags used by write-usb.sh --qemu).
fn qemu_command(iso: &Path, memory: &str, kvm: bool, ovmf: Option<&str>) -> Command {
    let mut cmd = Command::new("qemu-system-x86_64");
    if kvm {
        cmd.args(["-enable-kvm", "-cpu", "host"]);
    }
    if let Some(bios) = ovmf {
        cmd.args(["-bios", bios]);
    }
    cmd.args(["-machine", "type=q35", "-m", memory, "-smp", "2"]);
    cmd.arg("-cdrom").arg(iso);
    cmd.args([
        "-boot",
        "d",
        "-device",
        "virtio-gpu",
        "-serial",
        "stdio",
        "-usb",
        "-device",
        "usb-tablet",
        "-no-reboot",
    ]);
    cmd
}

fn run_tests() -> Result<()> {
    println!("▶ Running workspace tests…");
    cargo(&["test", "--workspace"])?;
    println!("✔ All tests passed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use std::time::Duration;

    #[test]
    fn cli_definition_is_valid() {
        Args::command().debug_assert();
    }

    #[test]
    fn repo_root_points_at_workspace() {
        let root = repo_root();
        assert!(
            root.join("os/build.sh").exists(),
            "expected os/build.sh under {}",
            root.display()
        );
        assert!(root.join("Cargo.toml").exists());
        assert!(root.join("xtask").is_dir());
    }

    #[test]
    fn parses_build_app_release() {
        let args = Args::try_parse_from(["xtask", "build-app", "--release"]).unwrap();
        assert!(matches!(args.cmd, SubCmd::BuildApp { release: true }));
    }

    #[test]
    fn parses_build_app_default_debug() {
        let args = Args::try_parse_from(["xtask", "build-app"]).unwrap();
        assert!(matches!(args.cmd, SubCmd::BuildApp { release: false }));
    }

    #[test]
    fn build_iso_default_output() {
        let args = Args::try_parse_from(["xtask", "build-iso"]).unwrap();
        match args.cmd {
            SubCmd::BuildIso { output } => assert_eq!(output, "ironkey.iso"),
            _ => panic!("expected build-iso"),
        }
    }

    #[test]
    fn build_iso_custom_output() {
        let args = Args::try_parse_from(["xtask", "build-iso", "--output", "foo.iso"]).unwrap();
        match args.cmd {
            SubCmd::BuildIso { output } => assert_eq!(output, "foo.iso"),
            _ => panic!("expected build-iso"),
        }
    }

    #[test]
    fn qemu_defaults() {
        let args = Args::try_parse_from(["xtask", "qemu"]).unwrap();
        match args.cmd {
            SubCmd::Qemu { iso, memory } => {
                assert!(iso.is_none());
                assert_eq!(memory, "2G");
            }
            _ => panic!("expected qemu"),
        }
    }

    #[test]
    fn qemu_accepts_iso_and_memory() {
        let args =
            Args::try_parse_from(["xtask", "qemu", "--iso", "a.iso", "--memory", "4G"]).unwrap();
        match args.cmd {
            SubCmd::Qemu { iso, memory } => {
                assert_eq!(iso.as_deref(), Some("a.iso"));
                assert_eq!(memory, "4G");
            }
            _ => panic!("expected qemu"),
        }
    }

    #[test]
    fn unknown_subcommand_is_rejected() {
        assert!(Args::try_parse_from(["xtask", "frobnicate"]).is_err());
    }

    #[test]
    fn select_iso_prefers_newest_ironkey() {
        let t0 = SystemTime::UNIX_EPOCH;
        let t1 = t0 + Duration::from_secs(100);
        let t2 = t0 + Duration::from_secs(200);
        let candidates = vec![
            (PathBuf::from("/x/ironkey-old.iso"), t1),
            (PathBuf::from("/x/ironkey-new.iso"), t2),
            (PathBuf::from("/x/other.iso"), t2 + Duration::from_secs(1)),
        ];
        // Newest ironkey-* wins even though other.iso is strictly newer overall.
        assert_eq!(
            select_iso(&candidates),
            Some(PathBuf::from("/x/ironkey-new.iso"))
        );
    }

    #[test]
    fn select_iso_falls_back_to_any_iso() {
        let t1 = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        let t2 = SystemTime::UNIX_EPOCH + Duration::from_secs(200);
        let candidates = vec![
            (PathBuf::from("/x/foo.iso"), t1),
            (PathBuf::from("/x/bar.iso"), t2),
        ];
        assert_eq!(select_iso(&candidates), Some(PathBuf::from("/x/bar.iso")));
    }

    #[test]
    fn select_iso_empty_is_none() {
        assert_eq!(select_iso(&[]), None);
    }

    #[test]
    fn first_existing_returns_first_match() {
        let found = first_existing(&["/a", "/b", "/c"], |p| p == "/b" || p == "/c");
        assert_eq!(found, Some("/b"));
    }

    #[test]
    fn first_existing_none_when_no_match() {
        assert_eq!(first_existing(&["/a", "/b"], |_| false), None);
    }

    #[test]
    fn qemu_command_includes_kvm_and_ovmf_when_present() {
        let cmd = qemu_command(Path::new("/tmp/x.iso"), "2G", true, Some("/ovmf.fd"));
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(&"-enable-kvm".to_string()));
        assert!(args.windows(2).any(|w| w == ["-bios", "/ovmf.fd"]));
        assert!(args.windows(2).any(|w| w == ["-cdrom", "/tmp/x.iso"]));
        assert!(args.windows(2).any(|w| w == ["-m", "2G"]));
    }

    #[test]
    fn qemu_command_omits_kvm_and_ovmf_when_absent() {
        let cmd = qemu_command(Path::new("/tmp/x.iso"), "1G", false, None);
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(!args.contains(&"-enable-kvm".to_string()));
        assert!(!args.contains(&"-bios".to_string()));
        assert!(args.windows(2).any(|w| w == ["-m", "1G"]));
    }
}
