# IronKey: handoff

Last updated 2026-12-26 (v1.1.2).

## State

IronKey is a bootable Debian 12 live USB/ISO whose GUI (`ironkey`, Rust +
iced, running in cage) recovers data from any machine. Release ISOs are built
by `.github/workflows/release.yml` when a `v*` tag is pushed. That workflow
builds the binary in `rust:1-bookworm`, runs `os/build.sh`, and publishes the
ISO plus a `.sha256`.

- Latest release: **v1.1.2** (https://github.com/0xnullsect0r/IronKey/releases/latest).
- Website: https://www.aricummings.com/ironkey (in the aricummings.com repo, not
  here). Its "Download the ISO" button points at `/releases`, which lists the
  newest release first. `/releases/latest` would be more exact.
- The old GitHub Pages site is gone (`0xnullsect0r.github.io/IronKey` returns 404) and
  `docs/` + `pages.yml` were removed from the repo.
- USB stick (P515): the v1.1.0 ISO is in `/Tools` on the Ventoy stick and
  boot-tested to the GUI on 2026-12-25. v1.1.2 still has to be copied over the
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

## BLOCKER: GUI freezes after its first frame (found 2026-12-26)

Every QEMU screenshot of v1.1.0 and v1.1.1 shows the header clock stuck at the
second the app started. Clicks (usb-tablet via QMP) and keys do nothing in the
app, but cage does get keyboard input (Ctrl+Alt+F9 switches VT) and has 5
`/dev/input` fds open via seatd. The app process is alive and sleeping. The cage journal
repeats:

    [types/output/cursor.c:269] Failed to pick cursor format
    [types/output/output.c:656] Basic output test failed for Virtual-1
    [../render.c:193] Could not commit output

v1.1.2 ships `WLR_NO_HARDWARE_CURSORS=1`. With it the cursor errors are
gone and **cage is fine**: the software cursor follows QMP clicks to the right
spot. But the **app still doesn't update**: two screendumps 6 s apart are
byte-identical, the clock is frozen, and clicking `/dev/vda` doesn't expand it.
So what's left is in the iced app (tiny-skia backend under Wayland):
either it isn't redrawing (no frame callbacks / redraw requests) or it isn't
receiving events. Next steps:
1. Run the app with `RUST_LOG=debug,wgpu=warn,iced_winit=trace` (debug shell,
   see below) and look for event/redraw activity. Try `WINIT_UNIX_BACKEND=x11`
   (through Xwayland) to see if the problem is specific to native Wayland.
2. Test on real hardware: the 2026-12-25 Ventoy test only confirmed the GUI
   *appeared*, not that it responds.
3. Consider a newer cage/wlroots (bookworm-backports or trixie) or an iced/
   winit upgrade.
Until this is fixed, the tty1 root shell (all CLI tools, verified above) is the
dependable path, but it only appears when the GUI fails to start, not when it
freezes.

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
