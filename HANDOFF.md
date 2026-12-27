# IronKey: handoff

Last updated 2026-12-26. Current release: **v1.1.5**.

## State

IronKey is a bootable Debian 12 live USB/ISO whose GUI (`ironkey`: Rust +
iced, kiosk in cage) recovers data from any machine without installing
anything. Pushing a `v*` tag runs `.github/workflows/release.yml`, which builds
the binary in `rust:1-bookworm`, runs `os/build.sh`, and publishes the ISO and
a `.sha256` file (about 12 min).

- **Release v1.1.5** is Latest (verified as below). The v1.1.4 details that follow
  are kept for reference.
- **Release v1.1.4** was marked Latest, not a draft. The assets are
  `ironkey-v1.1.4.iso` (553,875,456 bytes) and `ironkey-v1.1.4.iso.sha256`. sha256
  `8e9f1f4f2c12ca05deba4e51e63ce3be5395deabfd5737822c8c3567947ff4f2`. The
  downloaded ISO passes `sha256sum -c` and the hash matches GitHub's asset digest.
  `releases/latest/download/ironkey-v1.1.4.iso` returns 200.
- v1.1.0–v1.1.3 release notes now open with "Superseded by v1.1.4". Their GUI
  freezes after the first frame.
- **Website:** https://www.aricummings.com/ironkey (200), linked from the home
  page project tiles and `/work/ironkey`. The page lives in the aricummings.com
  repo (`apps/web/src/features/ironkey/content.ts`), not here. Its "Download
  the ISO" button points at `releases/latest`, which redirects to
  `releases/tag/v1.1.4`. That's deliberate: the page never hardcodes a version,
  so it never goes stale. "All releases" links the list.
- **Old website is removed:** the GitHub Pages site returns 404 (the Pages API
  returns 404 too), `docs/` and `pages.yml` are gone from the repo, and on
  2026-12-26 the leftover `github-pages` environment and its 18 deployments
  were deleted. The repo homepage points at aricummings.com/ironkey.
- **USB stick (P515):** handled by the usb-stick agent, which puts v1.1.4 on it.
  Don't touch it from here.

## Features

| Area | How |
|---|---|
| Drives/partitions, mount (read-only by default), unmount, format, clone, wipe, new table | `ironkey-drives`, `ironkey-mount`, Drives panel + status bar (destructive ops require typing CONFIRM). Whole-device filesystems (no partition table) are listed as a volume |
| File browser | `ironkey-browser` |
| Extract all files, with MD5/SHA-256 manifests + audit log | `ironkey-recovery::{extract,evidence,audit}`. Destination defaults to `/mnt/ironkey/recovered` |
| Undelete/carving | Recovery panel: ddrescue image, PhotoRec, foremost, TestDisk. Terminal: sleuthkit (`fls`/`icat`/`tsk_recover`), extundelete, ext4magic, scalpel |
| Password reset | Windows: chntpw on SAM. Linux: chroot chpasswd or blank the `/etc/shadow` field. The original is backed up first; a read-only mount is remounted rw only for the write. Requires CONFIRM |
| Boot an installed OS | os-prober, kexec for Linux, GRUB chainload entries for Windows/EFI |
| Terminal | `ironkey-terminal` panel (PTY read on a background thread). If the GUI can't start, systemd drops to an autologin root shell on tty1 |

## Verification of v1.1.5 (2026-12-26)

- CI on main (6d54d66): format check (now blocking), clippy and tests all
  green. Locally `cargo test --workspace`: 197 passed, 0 failed.
- Release v1.1.5: not a draft; the ISO and `.sha256` are attached; `sha256sum -c`
  OK.
- QEMU (`scripts/qemu-gui/vm.sh`): GUI is live. Expanding `/dev/vda`, selecting
  `/dev/vda [TESTDISK]` and clicking MOUNT shows "MOUNTED at /mnt/ironkey/vda". The file browser
  opened `/mnt/ironkey/vda` (etc, home, lost+found) and the Recovery source
  was filled in.
- kexec command-line derivation is covered by unit tests. I didn't kexec in the VM,
  because it would replace the running system.
- Dependabot PRs #4–#10 closed; all of them were applied on main.

## Verification of v1.1.4 (2026-12-26)

- `cargo test --workspace`: 192 passed, 0 failed.
- `scripts/qemu-smoke.sh ironkey-v1.1.4.iso --bios`: PASS.
- GUI click-through in QEMU (UEFI, virtio-gpu, usb-tablet), using an ext4 test
  disk with no partition table and one deleted file:
  - The header clock keeps updating. Clicking `/dev/vda` expands it to `/dev/vda [TESTDISK]`. MOUNT
    shows "MOUNTED at /mnt/ironkey/vda" and fills in the Recovery source path.
  - EXTRACT ALL: "Extracted 3 files (109002 bytes)" into `/mnt/ironkey/recovered`
    plus `MANIFEST.md5` and `MANIFEST.sha256`.
  - RESET LINUX PW `alice` + CONFIRM: "Reset Linux password for alice (backup:
    …/etc/shadow.ironkey-backup-…)". alice's shadow line is now `alice::…`.
  - Deleted file: `tsk_recover /dev/vda /tmp/rec` in the GUI terminal printed
    "Files Recovered: 1" with the content intact (v1.1.3 run, done before
    anything wrote to the disk). In the v1.1.4 run I recovered after the
    password reset. The file was still found, but the reset's write had reused
    its blocks. So: **recover deleted files before any write operation.**
- v1.1.0 run: every advertised CLI tool is present in the live system (chntpw,
  testdisk, photorec, foremost, scalpel, extundelete, ext4magic, ddrescue,
  dc3dd, kexec, os-prober, sleuthkit, cryptsetup, ntfs-3g).

## Bugs fixed during the 2026-12-26 sessions

- v1.1.1: whole-device filesystems weren't selectable; Recovery pane was clipped.
- v1.1.2: `WLR_NO_HARDWARE_CURSORS=1`. Without it, wlroots 0.15/pixman fails every output
  commit after the first ("Failed to pick cursor format").
- v1.1.3: **GUI freeze.** The 2 s tick did a blocking PTY read on the UI thread.
  Found by running `target/release/ironkey` with `ICED_BACKEND=tiny-skia` in
  an isolated Wayland (KWin) session, where it froze the same way. That loop
  is far quicker than rebuilding the ISO.
- v1.1.4: password reset on read-only mounts; Extract All no longer writes to
  the app's working directory when no destination is set; mount fills in the
  Recovery source; errors show in red.

## How to verify an ISO

1. `bash scripts/qemu-smoke.sh ironkey.iso --bios` (serial log, boot to login).
2. GUI: `scripts/qemu-gui/vm.sh start ironkey.iso [disk.img]`, wait about 40–60 s,
   then use `vm.sh shot NAME`, `vm.sh click X Y` (1280x800), `vm.sh type TEXT`,
   and `vm.sh stop`. Two shots a few seconds apart should differ (the clock). The first
   click after boot is sometimes lost.
3. To build a test disk without root: `mkfs.ext4 -d srcdir disk.img`, then
   `debugfs -w -R "rm /path" disk.img` to leave a deleted file behind.
4. Debug shell: at GRUB press Esc, then `e`, append `systemd.debug-shell=1`, and press
   Ctrl-x. Ctrl+Alt+F9 then gives a root shell. Use `exec >/dev/ttyS0` to send output to the
   `-serial file:` log.
5. `-vga std`/nomodeset can't run wlroots (no PRIME import), so you get the tty1
   root shell by design.

## Known gaps / next

- Windows password reset has unit tests only. It hasn't been tried on a real SAM hive
  (that needs a Windows disk image).
- kexec reads the boot config from the root volume only. A separate `/boot`
  partition isn't searched, so the root=UUID fallback is used.
- Not yet tested on real hardware since the freeze fix.
- Clippy is still non-blocking in CI (the workspace isn't clippy-clean). The format check
  is blocking as of v1.1.5.
