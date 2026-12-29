<div align="center">

```
  ⚿ IronKey
```

# IronKey

**A bootable USB forensics and drive-recovery operating system, written entirely in Rust.**

[![License: AGPL v3](https://img.shields.io/badge/license-AGPL--3.0-f97316.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable-orange.svg)](https://www.rust-lang.org)
[![Release](https://img.shields.io/github/v/release/0xnullsect0r/IronKey?color=f97316)](https://github.com/0xnullsect0r/IronKey/releases)
[![Docs](https://img.shields.io/badge/docs-aricummings.com-f97316)](https://www.aricummings.com/ironkey)

</div>

---

IronKey boots directly into a fullscreen, three-panel Rust application. No desktop environment. No login screen. Just a focused tool for working with drives, files, and terminals on bare metal.

It mounts LUKS, NTFS, and BitLocker volumes (and APFS where `apfs-fuse` is available), reads SMART diagnostics, clones and wipes drives, browses and inspects filesystems, recovers and carves deleted files, resets Windows and Linux account passwords, boots operating systems installed on the host, and drops into a fully capable zsh terminal — all from a single USB stick you can build and flash yourself in one command.

> **⚖ Responsible use.** IronKey's forensics, data-recovery, and password-reset tools are intended only for drives and machines you **own** or are **explicitly authorized to access**. Resetting account passwords, carving deleted files, and imaging disks you do not have permission to touch may be illegal. You are responsible for using these capabilities lawfully.

---

## Features

| | |
|---|---|
| **Drives Panel** | Enumerate all physical drives and partitions. Mount/unmount, format, clone, wipe, inspect SMART data, view partition tables. |
| **File Browser** | Navigate any mounted filesystem. Copy, cut, paste, rename, delete, search. Inline hex viewer and text viewer. |
| **Terminal** | Full PTY-backed zsh terminal with ANSI colour, scrollback, and pre-installed Rust-native CLI tools. |
| **Recovery Panel** | One panel for host recovery: reset local-account passwords, recover & carve deleted files, extract everything off a mounted volume, and boot an operating system installed on the machine. |
| **Password reset** | Clear Windows local-account passwords with `chntpw` (operating on the mounted SAM/SYSTEM registry hives); reset Linux passwords via `chroot` + `chpasswd` or by editing `/etc/shadow`. |
| **File recovery & carving** | Error-tolerant imaging with `ddrescue` and signature carving with `photorec`, `foremost`, and `testdisk`; plus extract-all to copy every file off a mounted volume to a destination directory. |
| **Boot an installed OS** | Detect host-installed operating systems with `os-prober`, `kexec` into a detected Linux install, or chainload Windows / other bootloaders from the GRUB rescue submenu. |
| **LUKS 1/2** | Unlock and mount LUKS-encrypted volumes with passphrase. Known issue: not working from the Drives panel yet ([#12](https://github.com/0xnullsect0r/IronKey/issues/12)). |
| **NTFS** | Mounted read-only like every volume; written only for a password reset, via `ntfs-3g`. |
| **APFS** | Read APFS volumes (macOS drives) via `apfs-fuse`. *(Not packaged in Debian bookworm — see the Pre-installed Tools notes; add it to the image yourself for APFS support.)* |
| **BitLocker** | Mount BitLocker volumes via `dislocker`. Not tested yet; probably affected by [#12](https://github.com/0xnullsect0r/IronKey/issues/12). |
| **SMART** | Per-drive SMART attribute table, health status, reallocated sectors, temperature. |
| **Forensics tools** | `ddrescue`, `dcfldd`, `dc3dd`, `testdisk`, `photorec`, `foremost`, `scalpel`, `safecopy`, `extundelete`, `ext4magic`, `sleuthkit`, `binwalk`, and more — all pre-installed. |
| **Rust-native CLI** | `bat`, `fd`, `rg`, `hexyl`, `sd`, `age` from Debian, plus `eza`, `starship`, `btm`, `dust`, `procs`, `ouch`, `xcp` fetched from upstream at build time — modern replacements for standard tools. |
| **Zero install** | Boots on any x86-64 machine. Nothing is installed to the host. Writes are tmpfs-backed and discarded on reboot. |

---

## Architecture

IronKey is a Cargo workspace with eight crates:

```
IronKey/
├── ironkey-app/        # Binary entry point — boots the iced application
├── ironkey-ui/         # iced 0.14 fullscreen UI (pane grid, panels, modals, theme)
│   ├── panels/
│   │   ├── drives.rs   # Drives panel
│   │   ├── browser.rs  # File browser panel
│   │   ├── terminal.rs # Terminal panel
│   │   └── recovery.rs # Recovery panel (password reset, carving, boot installed OS)
│   └── modals/         # Passphrase, format confirm, progress, file viewer, properties
├── ironkey-drives/     # sysfs drive enumeration, SMART, format, clone, wipe
├── ironkey-mount/      # LUKS, NTFS, APFS, BitLocker, generic mount/unmount
├── ironkey-recovery/   # Password reset (chntpw / chroot), file carving, extract-all,
│                       #   OS detection (os-prober) + kexec / chainload boot
├── ironkey-browser/    # Directory listing, file ops, search, hex/text viewer
├── ironkey-terminal/   # PTY management + ANSI renderer
└── xtask/              # Build automation (cargo xtask)

os/
├── build.sh            # Debootstrap → squashfs → GRUB hybrid ISO
├── grub/grub.cfg       # GRUB config (searches by volume label IRONKEY)
├── rootfs/             # Files overlaid into the rootfs
│   └── etc/
│       ├── systemd/system/ironkey.service
│       ├── live/boot.conf
│       └── zsh/
└── tools-manifest.toml # Full list of pre-installed tools
```

The OS layer is a minimal Debian bookworm rootfs built with `debootstrap`, packed into a squashfs, and assembled into a bootable hybrid ISO (BIOS + UEFI) using `grub-mkrescue`. At runtime, `live-boot` mounts the squashfs and sets up a tmpfs overlay. `cage` (Wayland kiosk compositor) launches the IronKey binary as the sole application.

```
GRUB → linux kernel → initramfs (live-boot) → squashfs + overlayfs → systemd → cage → ironkey
```

---

## Quick Start

### One command — build and flash

```bash
git clone https://github.com/0xnullsect0r/IronKey
cd IronKey
sudo ./write-usb.sh --drive /dev/sdX
```

This compiles the Rust binary, builds the ISO inside a Docker container (handles non-Debian hosts like Arch/CachyOS automatically), and writes it directly to your USB drive.

> **⚠ All data on the target drive will be erased.**

### Requirements

| Requirement | Notes |
|---|---|
| x86-64 Linux host | Arch, Debian, Ubuntu, Fedora — all work |
| Rust (stable) | Install via [rustup](https://rustup.rs) |
| Docker | Required on non-Debian hosts (Arch, CachyOS, etc.) |
| `debootstrap`, `squashfs-tools`, `grub-pc-bin`, `grub-efi-amd64-bin`, `xorriso`, `mtools` | Required on Debian/Ubuntu hosts only (auto-used inside Docker otherwise) |
| ~4 GB free disk in `/tmp` | For the build workspace |
| 8 GB+ USB drive | Target for flashing |

### Boot requirements

- x86-64 machine
- UEFI or legacy BIOS
- Secure Boot can stay on (Microsoft-signed shim, Debian-signed GRUB and kernel)
- Set USB as the first boot device in your firmware

---

## `write-usb.sh`

```
Usage: sudo ./write-usb.sh --drive <device> [options]

Options:
  --drive  <dev>    Target block device, e.g. /dev/sdb  (required)
  --skip-build      Skip the build step and flash an existing ISO
  --iso    <file>   ISO to flash when --skip-build is used
  --qemu            Boot the built ISO in QEMU instead of flashing (for testing)
  --yes             Skip the confirmation prompt
  --help            Show help
```

**Examples:**

```bash
# Build from source and write to /dev/sdb
sudo ./write-usb.sh --drive /dev/sdb

# Test in QEMU before flashing (requires qemu-system-x86_64)
sudo ./write-usb.sh --qemu

# Flash an existing ISO without rebuilding
sudo ./write-usb.sh --drive /dev/sdb --skip-build --iso ironkey-v1.0.2.iso

# Non-interactive
sudo ./write-usb.sh --drive /dev/sdb --yes
```

---

## Building manually

### Build the Rust binary

```bash
cargo build -p ironkey-app --release
# Binary: target/release/ironkey
```

### Build the bootable ISO

**Debian/Ubuntu host:**
```bash
sudo apt-get install -y debootstrap squashfs-tools grub-pc-bin grub-efi-amd64-bin xorriso mtools
sudo bash os/build.sh ironkey.iso
```

**Any host (Docker required):**
```bash
# Docker is used automatically on non-Debian systems
sudo bash os/build.sh ironkey.iso
```

The build script accepts an optional `IRONKEY_PREBUILT` environment variable pointing to a pre-compiled binary, skipping the cargo step:

```bash
IRONKEY_PREBUILT=target/release/ironkey sudo bash os/build.sh ironkey.iso
```

### Test in QEMU

```bash
qemu-system-x86_64 \
  -enable-kvm \
  -m 4G \
  -cpu host \
  -vga virtio \
  -cdrom ironkey.iso \
  -boot d
```

Use `-vga virtio`: with QEMU's default std-VGA the GUI can't start and IronKey falls
back to a root shell on tty1. `scripts/qemu-smoke.sh ironkey.iso` runs a headless
BIOS + UEFI boot test.

---

## Development

```bash
# Check the whole workspace
cargo check --workspace

# Run tests
cargo test --workspace

# Build in debug mode
cargo build -p ironkey-app

# Run directly on a Linux desktop (Wayland or X11 via cage)
cargo run -p ironkey-app
```

The application can be run directly on a Linux desktop during development — `iced` handles rendering via wgpu or tiny-skia. Mounting operations require root privileges and appropriate kernel modules.

---

## Pre-installed Tools

The full list is in [`os/tools-manifest.toml`](os/tools-manifest.toml) and browsable on the [project site](https://www.aricummings.com/ironkey). Highlights:

| Category | Tools |
|---|---|
| **Rust-native** | `bat`, `fd`, `rg`, `hexyl`, `sd`, `age` (from Debian); `eza`, `starship`, `btm`, `dust`, `procs`, `ouch`, `xcp` (fetched from upstream at build time — best-effort) |
| **Forensics & recovery** | `ddrescue`, `dcfldd`, `dc3dd`, `testdisk`, `photorec`, `foremost`, `scalpel`, `safecopy`, `extundelete`, `ext4magic`, `ntfsundelete`, `sleuthkit` (`mmls`/`fls`/`icat`/…), `binwalk`, `hexedit`, `hashdeep` |
| **Password reset** | `chntpw` (Windows SAM/SYSTEM hives) |
| **Boot / rescue** | `os-prober`, `kexec-tools` (`kexec`), `grub`, `efibootmgr`, `syslinux` |
| **Partitioning** | `fdisk`, `sfdisk`, `cfdisk` (util-linux), `gdisk`/`sgdisk`/`cgdisk`, `parted`, `gparted` |
| **Filesystems** | `mkfs.*`/`fsck.*` for ext2/3/4, FAT, exFAT, NTFS, btrfs, XFS, F2FS via `e2fsprogs`, `dosfstools`, `exfatprogs`, `ntfs-3g`, `btrfs-progs`, `xfsprogs`, `f2fs-tools` |
| **Imaging** | `partclone`, `rsync`, `pv`, `dd` |
| **Mounting & encryption** | `cryptsetup` (LUKS), `dislocker` (BitLocker), `fuse3`, `bindfs`, `gnupg` |
| **Diagnostics** | `smartctl`, `nvme`, `hdparm`, `sdparm`, `lsscsi`, `lshw`, `hwinfo`, `disktype`, `badblocks`, `iostat`, `iotop` |
| **Editors** | `nano`, `vim`, `micro` |
| **System** | `htop`, `lsof`, `fuser`, `strace`, `lspci`, `lsusb`, `jq`, `awk` |

> **Honest caveats.** A few manifest entries are installed best-effort or not bundled at all:
> - `eza`, `starship`, `btm`, `dust`, `procs`, `ouch`, and `xcp` are not in Debian bookworm, so they are downloaded as prebuilt binaries at build time. If the network is unavailable during the build they are silently skipped, and the shell aliases fall back to their coreutils equivalents.
> - `zfsutils-linux` is installed from `contrib`, but the ZFS kernel module is **not** shipped — the `zpool`/`zfs` CLIs exist but cannot import pools without building `zfs-dkms`.
> - `apfs-fuse` and `veracrypt` are **not** packaged in Debian bookworm, so APFS and VeraCrypt support are not bundled; add those tools to the image yourself if you need them.

---

## Project Structure

```
.
├── Cargo.toml              # Workspace manifest
├── Cargo.lock
├── write-usb.sh            # Build-and-flash utility
├── os/
│   ├── build.sh            # ISO build script
│   ├── grub/grub.cfg       # GRUB boot config (incl. "boot an installed OS" submenu)
│   ├── rootfs/             # Files overlaid into the rootfs
│   └── tools-manifest.toml
├── ironkey-app/
├── ironkey-ui/
├── ironkey-drives/
├── ironkey-mount/
├── ironkey-recovery/
├── ironkey-browser/
├── ironkey-terminal/
└── xtask/
```

---

## Documentation

Full documentation is available at **[www.aricummings.com/ironkey](https://www.aricummings.com/ironkey)**.

---

## Releases

Pre-built ISOs are published on the [Releases page](https://github.com/0xnullsect0r/IronKey/releases) for every version tag. Each release includes:

- `ironkey-vX.Y.Z.iso` — bootable hybrid ISO (BIOS + UEFI)
- `ironkey-vX.Y.Z.iso.sha256` — SHA-256 checksum

Verify before flashing:
```bash
sha256sum -c ironkey-vX.Y.Z.iso.sha256
```

---

## Contributing

1. Fork the repo
2. Create a branch: `git checkout -b feat/my-feature`
3. Make changes, run `cargo check --workspace` and `cargo test --workspace`
4. Open a pull request

---

## License

GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later) — see [LICENSE](LICENSE).
