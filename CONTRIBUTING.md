# Contributing to IronKey

Thanks for your interest in IronKey — a bootable USB forensics and
drive-recovery operating system written in Rust. This document covers how to
build, test, and submit changes.

By contributing, you agree that your contributions are licensed under the
project's license, the **GNU Affero General Public License v3.0 or later
(AGPL-3.0-or-later)**. See [LICENSE](LICENSE). Do not submit code you are not
able to license under these terms.

## Repository layout

IronKey is a Cargo workspace. The members (see the root `Cargo.toml`) are:

| Crate              | Purpose |
|--------------------|---------|
| `ironkey-app`      | Binary entry point (`ironkey`) — boots the iced application. |
| `ironkey-ui`       | iced 0.14 fullscreen UI: pane grid, panels, modals, theme. |
| `ironkey-drives`   | sysfs drive/partition enumeration, SMART, format, clone, wipe. |
| `ironkey-mount`    | LUKS, NTFS, APFS, BitLocker, and generic mount/unmount. |
| `ironkey-browser`  | Directory listing, file ops, search, hex/text viewer. |
| `ironkey-terminal` | PTY management and ANSI/VTE renderer. |
| `ironkey-recovery` | Recovery tooling: password reset (`pwreset`), carving/recovery (`recover`), bulk `extract`, installed-OS detection + kexec (`bootos`). |
| `xtask`            | Build automation helper (`cargo xtask`). |

OS image sources live under `os/` (`build.sh`, `grub/grub.cfg`, `rootfs/`,
`tools-manifest.toml`).

## Building

Requires a stable Rust toolchain (install via [rustup](https://rustup.rs)).

```bash
# Build the whole workspace
cargo build --workspace

# Build just the application binary (release)
cargo build -p ironkey-app --release    # -> target/release/ironkey

# Type-check everything quickly
cargo check --workspace
```

You can run the app on a normal Linux desktop during development; iced renders
via wgpu or tiny-skia. Mounting and most drive/recovery operations require root
and the relevant kernel modules, so some functionality only works when run
privileged (ideally on the live system itself).

```bash
cargo run -p ironkey-app
```

Platform note: the drive/mount/recovery crates gate their OS-touching code
behind `#[cfg(target_os = "linux")]`, so the workspace builds on non-Linux
hosts, but those functions `bail!` there. Pure helpers are always compiled.

## Testing

```bash
cargo test --workspace
```

Favor unit tests on the pure helpers — argument builders, output parsers, and
progress math — which are compiled on every platform. Please keep the suite
green before opening a PR.

## The `cargo xtask` helper

Common build tasks are wrapped in the `xtask` crate:

```bash
cargo xtask build-app [--release]      # build the ironkey binary
cargo xtask build-rootfs               # build the minimal rootfs (root + debootstrap)
cargo xtask build-iso [--output ironkey.iso]
cargo xtask test                       # run the full test suite
```

## Building the OS image

The bootable ISO is assembled by `os/build.sh`: it builds the binary, bootstraps
a minimal Debian bookworm rootfs with `debootstrap`, installs the forensic/
recovery toolset in a chroot, packs it into a zstd squashfs, and produces a
hybrid (BIOS + UEFI) ISO with `grub-mkrescue`.

```bash
# Debian/Ubuntu host (install build deps first):
sudo apt-get install -y debootstrap squashfs-tools grub-pc-bin \
    grub-efi-amd64-bin xorriso mtools dosfstools
sudo bash os/build.sh ironkey.iso

# Any other host (Arch, CachyOS, Fedora, ...): the script auto-re-executes
# itself inside a debian:bookworm Docker container. Docker must be installed.
sudo bash os/build.sh ironkey.iso

# Skip the cargo step by pointing at a prebuilt binary:
sudo IRONKEY_PREBUILT=target-bookworm/release/ironkey bash os/build.sh ironkey.iso
```

`write-usb.sh` wraps the build and flashes (or boots in QEMU with `--qemu`) in
one command — see the README.

## Coding conventions

- **Formatting / lints:** run `cargo fmt` and keep `cargo clippy --workspace`
  clean before submitting.
- **Error handling:** use `anyhow` for application/binary-level results and
  `thiserror` for typed library error enums (both are workspace dependencies).
- **No `unwrap`/`expect`/`panic!` in library code.** Return a `Result` and
  propagate with `?`. Panicking is only acceptable in tests.
- **Shelling out:** IronKey drives external tools (`cryptsetup`, `ddrescue`,
  `chntpw`, `os-prober`, etc.). Always pass arguments as an explicit argv vector
  (e.g. `Command::new("cryptsetup").args([...])`) — never build a shell string
  from untrusted input. Keep argument builders and output parsers as pure,
  unit-tested functions.
- **Platform gating:** guard OS-specific code with `#[cfg(target_os = "linux")]`
  and provide a clear `bail!` fallback elsewhere so the workspace keeps building.
- Destructive operations (format, clone, wipe, password reset, kexec) must stay
  explicit and operator-initiated — never implicit or automatic.

## Pull request flow

1. Fork the repository and create a branch:
   `git checkout -b feat/my-feature`.
2. Make your change; add or update tests.
3. Run `cargo fmt`, `cargo clippy --workspace`, `cargo check --workspace`, and
   `cargo test --workspace`.
4. Commit with a clear message and open a pull request against `main`,
   describing what changed and why.
5. For user-visible changes to drive/recovery behavior, note any safety
   implications in the PR.

If you are planning a large change, consider opening an issue first to discuss
the approach. For security-sensitive reports, follow [SECURITY.md](SECURITY.md)
rather than opening a public issue or PR.
