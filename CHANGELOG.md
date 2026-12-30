# Changelog

All notable changes to IronKey are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project aims to adhere to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.1.23] - 2026-12-29

### Added

- **Encrypted drives open from the Drives panel.** Select a LUKS or BitLocker volume, press
  MOUNT and enter its passphrase or BitLocker recovery key. It is mounted read-only unless you
  tick "Allow changes", and UNMOUNT locks it again. LVM inside LUKS works too (#12).
- The Drives panel shows the filesystem type of volumes that aren't mounted, instead of `?`.

### Changed

- BitLocker is opened with `cryptsetup` instead of `dislocker`, which put the password on the
  command line, visible in the process list.

### Fixed

- With no drive attached, the Drives panel says so instead of "Scanning drives…" forever.
- MANUAL: how to resume an interrupted DDRESCUE image.

## [1.1.22] - 2026-12-29

### Fixed

- **DDRESCUE IMAGE as the first recovery step** wrote the image as a file named like the
  destination folder (`/mnt/ironkey/recovered`) when that folder didn't exist yet, which
  then blocked the other recovery tools. It now creates the folder and writes
  `sdb.img` into it.
- CLONE's message about unreadable data fits in the status bar.

## [1.1.21] - 2026-12-29

### Fixed

- **CLONE could copy nothing and report success.** ddrescue's progress file is named after
  the devices, and an old one was reused: cloning to a second disk that got the same name
  was treated as already done. DDRESCUE IMAGE had the same problem in its destination
  folder. Every run now starts fresh; a second image is named `sdb-2.img`.
- DDRESCUE and CLONE say how much of the disk could not be read. They only said "finished".
- DDRESCUE also works through the bad areas, after the healthy ones are safe, and no longer
  reads a failing disk a second time just to compare checksums.
- CLONE to an image file refuses to overwrite an existing one.

## [1.1.20] - 2026-12-29

### Fixed

- **EXTRACT ALL no longer stops at the first unreadable file.** One bad file ended the whole
  extraction, and unreadable folders were skipped silently. Now everything readable is
  copied, and `NOT-COPIED.txt` lists what isn't, including symbolic links.
- A second extraction no longer overwrites the first: it goes into `extract-2`.
- WIPE, FORMAT, CLONE and NEW TABLE refuse every partition of the stick IronKey is running
  from. Only the mounted one was protected, so its boot partition could be erased.
- Building from source: the app is compiled in a Debian 12 container. Built on a newer
  system it couldn't start on the ISO; such a binary is now refused.
- `write-usb.sh` accepts SD cards and NVMe disks, `--iso` no longer rebuilds over the given
  file, and it no longer asks for Debian packages on other systems.
- README and MANUAL: Secure Boot, build requirements and the feature list are up to date.

## [1.1.19] - 2026-12-28

### Fixed

- Drives show their real type. Every drive was labelled HDD: SSDs and NVMe drives are now
  SSD, and removable drives USB.
- FORMAT, WIPE, CLONE and NEW TABLE refuse a disk that is part of an active LVM or RAID
  volume. Only mounted disks were protected.
- UNMOUNT clears the Recovery panel's source folder, so EXTRACT ALL can't "succeed" on
  the empty mount point.

## [1.1.18] - 2026-12-28

### Fixed

- DETECT INSTALLED OS and LIST WINDOWS ACCOUNTS show an error if they fail. They used to
  report "0 found", as if there were none.
- UNMOUNT reports success or failure, and the file browser leaves the unmounted folder.

## [1.1.17] - 2026-12-28

### Fixed

- **File browser: Copy, Cut, Rename, Delete and Props now work.** A click always opened the
  entry, so nothing could be selected and the buttons stayed disabled. Click once to select,
  again to open.
- Paste and Rename never overwrite an existing file. Pasting a file into its own folder
  would have emptied it.
- Delete asks for confirmation.
- Failures are shown in the browser. They were only logged, and a folder that couldn't be
  read looked empty.
- `/` is listed at startup instead of "(empty directory)", and closing the search brings
  the folder back. Search results show their real type and size.

## [1.1.16] - 2026-12-28

### Fixed

- **The disk buttons no longer move.** MOUNT … INFO slid sideways whenever the status
  text changed, so WIPE could end up where FORMAT had just been. They now stay put.
- INFO no longer calls an unmounted volume "Unformatted" when it has a filesystem.
- FORMAT, WIPE, CLONE and NEW TABLE are recorded in the audit log. They were missing.
- A failed FORMAT shows the reason given by the tool, such as a disk that is too small.

## [1.1.15] - 2026-12-28

### Fixed

- **Damaged and blank disks can be selected.** A disk with neither a partition table nor a
  readable filesystem had nothing to select in the Drives panel, so it couldn't be
  imaged, carved or formatted from the GUI.
- **TESTDISK SCAN hung forever** and left every recovery button disabled until a reboot:
  testdisk was waiting for a keyboard. It now runs unattended, scans the whole disk
  rather than one partition, and writes `testdisk.log` to the destination.
- PHOTOREC and FOREMOST results are now inside the destination folder. They used to land
  beside it (`recovered.1`, `recovered_<date>`). The status line says where results are.
- After cloning a whole disk, the original's volume no longer disappears from the panel.

## [1.1.14] - 2026-12-28

### Added

- The FORMAT dialog lets you choose the filesystem (ext4, FAT32, exFAT, NTFS, btrfs,
  XFS). Before, it always formatted as ext4.

### Fixed

- FORMAT as FAT32 now really makes FAT32 (`mkfs.fat` picks FAT16 on small volumes),
  and FAT32 and NTFS can be written to a whole disk without a partition table.
- MANUAL: it said the WIPE button does nothing and CLONE is informational. **Both are
  real**: WIPE erases the volume and CLONE overwrites its destination. It also still said
  in one place that MOUNT is read-write; it is read-only.

### Known issue

- Encrypted volumes aren't recognised in the Drives panel (issue #12).

## [1.1.13] - 2026-12-28

### Fixed

- **LVM and software RAID volumes couldn't be reached.** `lvm2` and `mdadm` weren't
  in the image, and the Drives panel hid every device-mapper node, so the volumes
  of LVM installs (Fedora, RHEL, Ubuntu's LVM layout) never appeared. Both packages
  are now installed, and LVM logical volumes are listed (labelled `LVM <vg>-<lv>`)
  and can be mounted and recovered like any other volume. LUKS mappings stay
  hidden.

## [1.1.12] - 2026-12-27

### Fixed

- Secure Boot on: the "Boot an installed operating system" submenu showed GRUB
  syntax errors and a stray "on" entry. The signed GRUB (2.06) can't parse a
  function defined inside an `if` block. The function is now defined at top
  level, the fixed entries are written out one by one, and regexp is only used
  when Secure Boot is off.

## [1.1.11] - 2026-12-27

### Added

- **Secure Boot.** UEFI now boots through Microsoft-signed shim, then Debian-signed
  GRUB, then the Debian-signed kernel, so IronKey starts on machines with Secure
  Boot on. With Secure Boot off, the signed GRUB hands over to IronKey's full GRUB,
  so everything behaves as before, including the disk-scanning "Boot an installed
  operating system" menu. With Secure Boot on, that menu offers fixed entries
  (Windows Boot Manager and common distro shims) instead. Tested in QEMU with
  OVMF and Microsoft keys enrolled ("Secure Boot is enabled", reaches the GUI)
  and with Secure Boot off (shim, then full GRUB, then the disk scan lists the
  installed Debian).

## [1.1.10] - 2026-12-27

### Added

- Recovery → BOOT (kexec) handles a separate `/boot` partition: it reads the
  installed system's `/etc/fstab`, mounts its `/boot` read-only, and takes the
  kernel, initrd and grub.cfg/BLS command line from there.

### Changed

- Workspace is clippy-clean and the CI clippy check now blocks merges.

## [1.1.9] - 2026-12-27

### Fixed

- Windows password reset failed on NTFS volumes, which is where real Windows
  installs live. NTFS is mounted by ntfs-3g (FUSE, `fuseblk`), which ignores
  `mount -o remount,rw`, so the hive backup failed with "Backing up … SYSTEM".
  FUSE mounts are now unmounted and remounted read-write with ntfs-3g for the
  write, then back to read-only. The mount is also checked to really be writable
  before anything is written. If Windows is hibernated or used Fast Startup, the
  error now says so.

## [1.1.8] - 2026-12-27

### Fixed

- Windows password clear reported "Error: chntpw failed" even when it had
  worked: chntpw exits 2 after a successful write. Success is now judged by
  chntpw's own "Write hive files … - OK" line. Found by testing on a real
  Windows SAM/SYSTEM hive pair (regipy test data) in the live ISO: LIST WINDOWS
  ACCOUNTS showed Administrator, Guest and Preston, and CLEAR PW for Preston
  removed his NT hash (chntpw afterwards: "No NT MD4 hash found … BLANK
  password"), with SAM/SYSTEM backups next to the originals.

## [1.1.7] - 2026-12-27

### Fixed

- In the v1.1.6 ISO, the "Boot an installed operating system" submenu was missing.
  The ISO's GRUB flattened the function defined inside the submenu block, which
  left a stray "on" entry at the top level. The scan now lives in
  `/boot/grub/osmenu.cfg` and is sourced when the submenu opens; `$ik_disk` is
  exported so the IronKey medium is still skipped.

## [1.1.6] - 2026-12-27

### Fixed

- **GRUB "Boot an installed operating system" menu.** The old menu used fixed
  paths and could find IronKey's own `BOOTX64.EFI` (or, on BIOS, the IronKey
  stick as "first hard disk") and just boot IronKey again. It now scans every
  attached disk when opened, skips the IronKey medium, and lists every bootloader
  it finds (Windows Boot Manager, any distro's GRUB, systemd-boot, rEFInd, shim,
  disk fallback loaders; one boot-sector entry per disk on BIOS). Chainloading sets
  `$root` first; without that, Debian's `grubx64.efi` loaded IronKey's own config.
  Tested in QEMU: UEFI and BIOS both chainload an installed Debian 12 to its login
  prompt.
- Recovery → BOOT (kexec) now mounts the selected OS's own partition (read-only)
  to find its kernel and boot config, instead of using whatever volume was in the
  *Mounted volume* field.

## [1.1.5] - 2026-12-26

### Added

- Booting an installed Linux via kexec now builds the kernel command line from that
  system's own boot config (`/etc/kernel/cmdline`, BLS entries, grub.cfg,
  `/etc/default/grub`), adding `root=UUID=…` and `ro` only if missing.
- After MOUNT (or a LUKS unlock), the file browser opens the new mount point.

### Changed

- Dependencies: sha2/md-5 0.11, nix 0.32, sysinfo 0.40, walkdir 3; CI actions
  checkout v7 and cache v6 (replaces dependabot PRs #4–#10).
- Workspace formatted with rustfmt; the CI format check now blocks merges.
- MANUAL: mounts are read-only (the old text said read-write); added a warning to recover
  deleted files before any write; documented the kexec command line.

## [1.1.4] - 2026-12-26

### Fixed

- Password reset failed with "Backing up …/etc/shadow" because volumes are
  mounted read-only. The reset now remounts the volume read-write for
  the write only, then back to read-only.
- "Extract all" with an empty destination copied into the app's working
  directory. The destination now defaults to `/mnt/ironkey/recovered`, and
  extraction and carving refuse to run with an empty source or destination.
- Mounting a volume now fills in the Recovery panel's source path. Mount
  failures are reported, and errors show in red instead of green.

## [1.1.3] - 2026-12-26

### Fixed

- **GUI froze after its first frame.** The 2-second tick read the terminal
  PTY on the UI thread, and that read blocks until the shell prints, so the
  app hung: no clock updates, clicks ignored. PTY output is now read on a
  background thread and drained without blocking.

## [1.1.2] - 2026-12-26

### Fixed

- GUI froze after its first frame (no clock updates, clicks ignored): wlroots
  failed every output commit because it could not pick a hardware-cursor format
  with the pixman renderer. The cursor is now drawn in software
  (`WLR_NO_HARDWARE_CURSORS=1`).

## [1.1.1] - 2026-12-26

### Fixed

- Drives with a filesystem written directly on the whole device (no
  partition table: "superfloppy" USB sticks, dd'd images) showed no
  partitions and could not be selected, mounted or recovered. The device
  itself is now listed as its own volume.
- Default pane widths: the Recovery panel got 12.5 % of the screen and its
  buttons were clipped at 1280 px. Defaults are now about 25/30/20/25 %.

## [1.1.0] - 2026-12-24

This release turns IronKey from a mount/clone/inspect toolkit into a full
recovery platform, relicenses the project, and folds in the boot/build
reliability work that accumulated since 1.0.2. Several recovery capabilities
shell out to external tools and are best-effort by nature; see the notes below.

### Changed

- **Relicensed from MIT to AGPL-3.0-or-later.** `LICENSE`, the workspace
  `license` field, crate manifests, and the README badge all reflect
  AGPL-3.0-or-later.
- `os/build.sh` now installs the full forensic/recovery toolset (filesystem,
  imaging, diagnostics, encryption, carving/forensics, bootloader, and system
  utilities) in a single atomic chroot `apt-get` step, replacing the previous
  minimal `cage`/`zsh` install. Added `chntpw` (Windows password reset),
  `kexec-tools` (boot an installed OS without rebooting), and `os-prober`
  (detect installed OSes).
- Best-effort install of `zfsutils-linux` from Debian `contrib` (the contrib
  apt source is removed again before the final image is built), and best-effort
  fetch of prebuilt Rust-native CLIs that are not packaged in bookworm
  (`eza`, `starship`, `btm`, `dust`, `procs`, `ouch`, `xcp`). Both blocks are
  non-fatal: a missing tool falls back to its coreutils counterpart.
- README rewritten to describe the recovery capabilities, add a responsible-use
  / legal notice, and point documentation at `www.aricummings.com/ironkey`.

### Fixed (boot)

- **The live ISO kernel-panicked on every boot** ("can't execute /sbin/init"):
  `live/filesystem.module` named a non-existent image so live-boot mounted no
  root, and the squashfs omitted the `/proc`, `/sys`, `/dev`, `/run` mount
  points. Both fixed; the build now asserts the mount points exist.
- **The kiosk GUI never started**: no graphics stack was installed, cage
  refuses to run as root, and wlroots' GL path / iced's wgpu path fail on
  software rendering. The image now ships Mesa, Xwayland and GPU firmware; cage
  runs as an unprivileged `ironkey` user with the app elevated by one sudo
  rule; rendering is CPU-only (pixman + tiny-skia).
- If the GUI still can't start (no KMS driver), IronKey drops to an autologin
  root shell on tty1 with all CLI tools instead of a blank screen.
- The release binary is built in Debian bookworm so its glibc matches the
  image; the QEMU smoke test no longer passes on GRUB's welcome text.

### Added

- **Forensic integrity**: streaming SHA-256 + MD5 evidence hashing
  (`ironkey_recovery::evidence`); ddrescue acquisitions write
  `<image>.hashes.txt` with source/image MATCH verification; `extract_all`
  writes `MANIFEST.sha256` / `MANIFEST.md5` (`sha256sum -c` compatible).
- **Audit log**: append-only JSON-lines operation log (`/var/log/ironkey`,
  override with `IRONKEY_AUDIT_DIR`) with an "Export audit log" action, since
  the live OS is stateless.
- **Password reset safety**: SAM, SYSTEM and `/etc/shadow` are backed up to
  `<file>.ironkey-backup-<UTC>` before any change; the UI requires typing
  CONFIRM first.
- **Wipe and Clone are wired up**: both were placeholders. Wipe (wipefs + zero
  fill) and Clone (ddrescue with mapfile, dd fallback) now run in the
  background behind a typed-CONFIRM gate and refuse mounted or overlapping
  targets. Format and New Table also run off the UI thread.
- LUKS volumes open with `cryptsetup --readonly` when mounted read-only.

### Added (recovery platform)

- **`ironkey-recovery` crate** — a typed Rust API wrapping recovery tooling,
  with the external/kernel paths gated behind `#[cfg(target_os = "linux")]` and
  pure helpers unit-tested on all platforms:
  - `pwreset` — clear a Windows local-account password via `chntpw` on a mounted
    SAM/SYSTEM hive (list + clear), and reset/clear Linux account passwords via
    `chroot` + `chpasswd` or by editing `/etc/shadow`.
  - `recover` — file recovery / carving wrappers driving `ddrescue`, `testdisk`,
    `photorec`, and `foremost`, with `ddrescue` progress parsing.
  - `extract` — "extract-all": copy every file from a mounted read-only volume
    to a destination directory with byte-level progress (pure `std::fs` +
    `walkdir`, no external tools or root required).
  - `bootos` — detect installed operating systems via `os-prober` and a
    best-effort `kexec` boot of a chosen Linux install. (Automatic kexec of
    arbitrary installs is inherently best-effort; Windows/macOS cannot be
    kexec'd and must be chainloaded by firmware.)
- **Recovery UI panel** (`ironkey-ui/src/panels/recovery.rs`) wired into the
  app, exposing OS detection + boot, password reset, file carving, and
  extract-all.
- **GRUB "Boot an installed operating system (host disk)" submenu** that
  chainloads a host's Windows Boot Manager (UEFI), common Linux EFI stubs
  (debian/ubuntu/fedora/arch + fallback `BOOTX64.EFI`), the first/second disk
  via BIOS/legacy chainload, and UEFI firmware setup. IronKey remains the
  default entry; nothing here boots automatically.
- `SECURITY.md` with a security policy and a responsible-use / legal notice for
  the imaging, carving, decryption, and password-reset capabilities.
- New unit tests for the `ironkey-recovery` modules (argument builders, output
  parsers, progress maths, hive/shadow helpers) and for the new drive-operation
  safety validation.

### Fixed

- **Drive-operation safety hardening** (`ironkey-drives/src/ops.rs`): a pure,
  unit-tested `is_valid_device_path` check that rejects non-`/dev/` paths, the
  bare `/dev/` directory, path traversal (`..`), NUL bytes, and node names that
  could be mistaken for command-line options, applied before destructive
  operations.
- **`write-usb.sh` safety hardening**: ISO existence/size/`.sha256` checksum
  verification before flashing; refusal to write to the running system's disks
  (resolving LVM/LUKS/RAID stacks down to physical disks) or to mounted
  targets; and a removable-media guard with an explicit `--allow-internal`
  override (which still does not override the mounted/system-disk refusal).

### Removed

- Retired the in-repo GitHub Pages site (`docs/` HTML/CSS/JS and the
  `pages.yml` workflow) in favor of `www.aricummings.com/ironkey`.
- Removed a stray `IMG_0043.heic` from the repository root.

### Fixed (boot & build reliability, accumulated since 1.0.2)

- Resolved kernel panic on Debian bookworm by using `/usr/lib/systemd/systemd`
  as `init`, and regenerated the initramfs with live-boot hooks.
- Split `debootstrap` from the chroot `apt-get` step to guarantee the `systemd`
  binary is present.
- Eliminated the `zsh` conffile prompt that could abort the Docker chroot build
  (three-layer `--force-confold`/`--force-confdef` approach).
- Fixed firmware warnings and improved initramfs USB driver support.
- Fixed GRUB video-mode error and other GRUB / live-boot failures; improved
  QEMU-based testing.
- `write-usb.sh` can build from source and then flash in one command; added
  `--arch=amd64` to `debootstrap` and auto-use of Docker on non-Debian hosts
  (e.g. Arch/CachyOS).

## [1.0.2] - 2026-05-06

### Fixed

- Included `linux-image-amd64` and `initramfs-tools` in the `debootstrap` stage
  so the built image has a bootable kernel and initramfs.

## [1.0.1] - 2026-05-06

### Fixed

- Resolved a "cargo not found" failure in the release CI workflow.

## [1.0.0] - 2026-05-06

Initial release.

### Added

- Rust workspace for a bootable USB forensics / drive-recovery OS that boots
  directly into a fullscreen three-panel application (no desktop environment,
  no login screen): drives, file browser, and terminal.
- OS build layer (`os/`) with Debian-based rootfs build, GRUB configuration, a
  tools manifest, and a `cage` Wayland kiosk compositor.
- Drive features: mounting of LUKS, NTFS, APFS, and BitLocker volumes, SMART
  diagnostics, drive clone/wipe, filesystem browsing/inspection, and a zsh
  terminal.
- UI "Phase 2" features: PTY auto-spawn, partition bar, file viewer, INFO and
  NEW TABLE modals, keyboard shortcuts, file operations, and disk I/O stats.
- `write-usb.sh` for flashing the image to a USB device.
- GitHub Pages documentation site and a release CI workflow.

[1.1.23]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.23
[1.1.22]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.22
[1.1.21]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.21
[1.1.20]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.20
[1.1.19]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.19
[1.1.18]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.18
[1.1.17]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.17
[1.1.16]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.16
[1.1.15]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.15
[1.1.14]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.14
[1.1.13]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.13
[1.1.12]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.12
[1.1.11]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.11
[1.1.10]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.10
[1.1.9]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.9
[1.1.8]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.8
[1.1.7]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.7
[1.1.6]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.6
[1.1.5]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.5
[1.1.4]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.4
[1.1.3]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.3
[1.1.2]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.2
[1.1.1]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.1
[1.1.0]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.1.0
[1.0.2]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.0.2
[1.0.1]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.0.1
[1.0.0]: https://github.com/0xnullsect0r/IronKey/releases/tag/v1.0.0
