# IronKey: handoff

Last updated 2026-12-26 (v1.1.4).

## State

IronKey is a bootable Debian 12 live USB/ISO whose GUI (`ironkey`, Rust +
iced, running in cage) recovers data from any machine. Release ISOs are built
by `.github/workflows/release.yml` when a `v*` tag is pushed. That workflow
builds the binary in `rust:1-bookworm`, runs `os/build.sh`, and publishes the
ISO plus a `.sha256`.

- Latest release: **v1.1.4** (https://github.com/0xnullsect0r/IronKey/releases/latest).
- Website: https://www.aricummings.com/ironkey (in the aricummings.com repo, not
  here). Its "Download the ISO" button points at `/releases`, which lists the
  newest release first. `/releases/latest` would be more exact.
- The old GitHub Pages site is gone (`0xnullsect0r.github.io/IronKey` returns 404) and
  `docs/` + `pages.yml` were removed from the repo.
- USB stick (P515): the v1.1.0 ISO is in `/Tools` on the Ventoy stick and
  boot-tested to the GUI on 2026-12-25. v1.1.4 still has to be copied over the
  next time the stick is plugged in.

## Features

| Area | How |
|---|---|
| Drives/partitions, mount/unmount, format, clone, wipe, new table | `ironkey-drives`, `ironkey-mount`, UI Drives panel + status-bar actions (Wipe/Clone require typing CONFIRM) |
| File browser: copy/cut/paste/rename/delete/view | `ironkey-browser` |
| Extract / recover files to a destination, with SHA-256 evidence + audit log | `ironkey-recovery::{extract,evidence,audit}` |
| Undelete/carving | Recovery panel → ddrescue image, PhotoRec, foremost, TestDisk; CLI: sleuthkit (`fls`/`icat`/`tsk_recover`), extundelete, ext4magic, scalpel |
| Password reset | Windows: chntpw on SAM (hives backed up first). Linux: chroot chpasswd or blank `/etc/shadow` field (backed up first). Requires typing CONFIRM |
| Boot an installed OS | os-prober detection, kexec for Linux kernels, GRUB chainload entries for Windows/EFI |
| Terminal | `ironkey-terminal` panel. If the GUI can't start, systemd drops to an autologin root shell on tty1 with every CLI tool |

## Verification (2026-12-26)

- `cargo test --workspace`: 192 passed, 0 failed.
- v1.1.0 release ISO (sha256 OK): `scripts/qemu-smoke.sh --bios` PASS. UEFI
  QEMU with `-vga virtio` showed the GUI after about 2 min. With `-vga std` it
  fell back to the tty1 root shell. In that shell, all advertised tools were present (chntpw,
  testdisk, photorec, foremost, scalpel, extundelete, ext4magic, ddrescue,
  dc3dd, kexec, os-prober, sleuthkit, cryptsetup, ntfs-3g). A file deleted
  on an attached ext4 test disk was found with `fls -rd` and recovered
  byte-for-byte with `icat`/`tsk_recover`. (extundelete found nothing,
  because the test deleted the file with debugfs and so left no journal
  record. That is expected.)
- That test disk had no partition table, which exposed a bug: the GUI listed
  the drive with no selectable volume. Fixed in v1.1.1, see below.
- v1.1.1 release ISO (sha256 OK): boots to the GUI in under 20 s under UEFI
  with virtio-gpu. The new pane widths are visible (Recovery panel no longer
  clipped). `/dev/disk/by-uuid` → `vda` exists in the live system, so the
  whole-device volume fix applies. I could not see it on screen because the GUI blocker below
  stops the drive row from being expanded.

## GUI freeze: FIXED in v1.1.3

Cause: the 2-second tick called `PtySession::read_output` on the UI thread,
and the PTY read blocks until the shell prints. After the first prompt the UI
thread sat in `read()`, so the clock was frozen and clicks were ignored. Found by running the
binary in an isolated KWin session, where the same freeze happened. A background `pty-reader`
thread now feeds a channel that is drained without blocking
(`ironkey-terminal/src/pty.rs`). `WLR_NO_HARDWARE_CURSORS=1` (v1.1.2) is
still needed so cage on pixman can commit frames.

v1.1.3 click-through in QEMU (UEFI, virtio-gpu, usb-tablet, ext4 test disk
with no partition table and a deleted file):
- The clock updates. Clicking `/dev/vda` expands it and shows the whole-device volume
  `/dev/vda [TESTDISK]`. Select it, click MOUNT, and the status bar shows "MOUNTED at
  /mnt/ironkey/vda" (read-only).
- In the GUI terminal, `tsk_recover /dev/vda /tmp/rec` printed "Files Recovered: 1" and the
  deleted file's content came back intact.
- EXTRACT ALL reported "Extracted 3 files (109002 bytes)", the correct total. But
  the destination field was empty (the path shown was only a placeholder),
  so the files went into the app's working directory. Fixed in v1.1.4.
- RESET LINUX PW for `alice`: the CONFIRM modal works, then it failed with "Backing
  up …/etc/shadow" because the mount is read-only. Fixed in v1.1.4 (remount rw only
  for the write).

v1.1.4 click-through in QEMU (fresh test disk), all done through the GUI:
- Mounting filled in the Recovery source (`/mnt/ironkey/vda`). The destination
  defaults to `/mnt/ironkey/recovered`.
- EXTRACT ALL: "Extracted 3 files (109002 bytes)" in `/mnt/ironkey/recovered`
  with `MANIFEST.md5` and `MANIFEST.sha256`.
- RESET LINUX PW `alice` + CONFIRM: "Reset Linux password for alice (backup:
  …/etc/shadow.ironkey-backup-…)". In the shadow file, alice's line is now `alice::…`.
- Note: once the password reset had remounted the volume read-write, `tsk_recover` still
  found `deleted-note.txt`, but its blocks had been reused by the
  shadow rewrite. Expected behaviour: **recover deleted files before running any
  write operation** (password reset, format, etc.). The MANUAL could say this
  more prominently.

Debug recipe used: at GRUB press Esc then `e`, append `systemd.debug-shell=1`,
Ctrl-x. After boot, Ctrl+Alt+F9 gives a root shell (QEMU `sendkey`), and
`exec >/dev/ttyS0` sends output to the `-serial file:` log.

## How to verify an ISO

1. `bash scripts/qemu-smoke.sh ironkey.iso --bios` (serial log, boot to login).
2. GUI: boot with OVMF + `-vga virtio -display none -monitor unix:mon,server,nowait`,
   wait about 120 s, then send `screendump x.ppm` to the monitor. `-vga std`/nomodeset can't run
   wlroots (no PRIME), so it falls back to the tty1 root shell by design.
3. To drive the tty1 shell, type with monitor `sendkey` and redirect output with
   `exec >/dev/ttyS0 2>&1` plus `-serial file:log`.

## Known gaps / next

- Windows password reset has unit tests only. It hasn't been run against a real SAM hive
  in a VM (that needs a Windows disk image).
- The exact kernel command line for kexec into an installed Linux is
  best-effort (TODO in `ironkey-recovery/src/bootos.rs`). GRUB chainload is the
  fallback.
- Dependabot PRs #4–#10: the sha2/md-5 0.11 and sysinfo 0.40 bumps break the API
  and fail CI. Left open.
- GUI needs a GPU/driver with DRM PRIME import (virtio-gpu, real Intel/AMD/
  NVIDIA with KMS). Otherwise you get the CLI shell.
