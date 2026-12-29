# IronKey: handoff

Last updated 2026-12-28 (afternoon). Current release: **v1.1.19**.

## State

IronKey is a bootable Debian 12 live USB/ISO whose GUI (`ironkey`: Rust +
iced, kiosk in cage) recovers data from any machine without installing
anything. Pushing a `v*` tag runs `.github/workflows/release.yml`, which builds
the binary in `rust:1-bookworm`, runs `os/build.sh`, and publishes the ISO and
a `.sha256` file (about 12 min).

- **Release v1.1.19** is Latest (see "v1.1.19"). The older release details that
  follow are kept for reference.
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
- **USB stick (P515):** carries v1.1.13 (see "USB stick and watcher"). The usb-stick agent owns it; this repo never writes it.
  Don't touch it from here.

## Features

| Area | How |
|---|---|
| Drives/partitions, mount (read-only by default), unmount, format, clone, wipe, new table | `ironkey-drives`, `ironkey-mount`, Drives panel + status bar (destructive ops require typing CONFIRM). Whole-device filesystems (no partition table) are listed as a volume |
| File browser | `ironkey-browser` |
| Extract all files, with MD5/SHA-256 manifests + audit log | `ironkey-recovery::{extract,evidence,audit}`. Destination defaults to `/mnt/ironkey/recovered` |
| Undelete/carving | Recovery panel: ddrescue image, PhotoRec, foremost, TestDisk. Terminal: sleuthkit (`fls`/`icat`/`tsk_recover`), extundelete, ext4magic, scalpel |
| Password reset | Windows: chntpw on SAM. Linux: chroot chpasswd or blank the `/etc/shadow` field. The original is backed up first; a read-only mount is remounted rw only for the write. Requires CONFIRM |
| Boot an installed OS | GRUB submenu (`os/grub/osmenu.cfg`) scans all disks and chainloads any EFI loader (Windows, distro GRUB, systemd-boot, rEFInd, shim, fallback) or, on BIOS, any disk's boot sector; skips the IronKey medium. In the GUI: os-prober + kexec, which mounts the OS partition read-only and derives the kernel command line from its boot config |
| Terminal | `ironkey-terminal` panel (PTY read on a background thread). If the GUI can't start, systemd drops to an autologin root shell on tty1 |

## Capability check against Ari's goal (2026-12-27)

| Goal | Built | Tested end-to-end |
|---|---|---|
| Boot any OS: UEFI chainload | yes | QEMU: Debian 12 via `debian (grubx64.efi)` reached its login prompt (test ISO with the same `osmenu.cfg`). The Windows entry is the same chainload path with a different file, but isn't tested on Windows |
| Boot any OS: BIOS chainload | yes | QEMU: "Boot disk hd0" reached Debian's login prompt |
| Boot any OS: kexec from the GUI | yes | QEMU, v1.1.6 ISO: DETECT INSTALLED OS found `/dev/vda1 Debian GNU/Linux 12`; BOOT kexec'd into it with `root=PARTUUID=… ro console=tty0 console=ttyS0,…` taken from Debian's grub.cfg, and it reached the login prompt |
| Extract all files | yes | QEMU, v1.1.4: 3 files plus MD5/SHA-256 manifests |
| Recover deleted files | yes | QEMU: `tsk_recover` in the GUI terminal, content intact; PhotoRec/foremost/TestDisk present |
| Linux password reset | yes | QEMU, v1.1.4: shadow field blanked, backup made |
| Windows password reset | yes (chntpw) | QEMU, v1.1.9 on an **NTFS** volume (ntfs-3g/fuseblk, as on real installs), and v1.1.8 on ext4, with a real Windows SAM/SYSTEM pair (regipy test data, `Windows/System32/config/` on a test disk): LIST WINDOWS ACCOUNTS shows Administrator, Guest and Preston (admin flags correct). CLEAR PW Preston + CONFIRM reports "Cleared … (backup: SAM.ironkey-backup-…, SYSTEM.ironkey-backup-…)". chntpw then says "No NT MD4 hash found … BLANK password", and the volume is back to read-only |

## v1.1.13 (2026-12-28): LVM logical volumes and software RAID

The full-project check found `lvm2` and `mdadm` missing from the image, and the
Drives panel hid all device-mapper nodes, so volumes on LVM installs (Fedora,
RHEL, Ubuntu's LVM layout) were unreachable. v1.1.13 installs both packages and
lists LVM logical volumes (dm UUID `LVM-…`, labelled `LVM <vg>-<lv>`). CI is green
with 201 tests, and the v1.1.13 ISO passes `sha256sum -c`.

**VM check: PASS (2026-12-28, Grace worker VM `agent-worker` 10.83.6.42, nested KVM).** AriPC was pausing
QEMU processes, so this ran on Grace with the published v1.1.13 ISO (`sha256sum -c` OK):
- LVM: test disk with PV, `testvg`, LV `data` (ext4 `LVMDATA`, containing `proof.txt`). The volume group auto-activated at
  boot. Drives panel: `/dev/dm-0 [HDD] LVM testvg-data (200.0 MB)` → volume `/dev/dm-0 [LVMDATA]`.
  MOUNT gave "MOUNTED at /mnt/ironkey/dm-0" and the browser showed `proof.txt`. Serial log (`tee /dev/ttyS0` from the
  GUI terminal) showed `data testvg -wi-ao---- 200.00m`, `/dev/dm-0 /mnt/ironkey/dm-0 ext4 ro,relatime`,
  `LVM-PROOF-1798481536`.
- RAID1 (two virtio disks, mdadm 1.2 metadata): assembled at boot as `md127 : active (auto-read-only) raid1
  vda[0] vdb[1] [UU]`, listed as `/dev/md127` in the Drives panel; `mount -o ro /dev/md127` → `RAID-PROOF-42`.
  Arrays come up auto-read-only, so nothing is written to the evidence.
- To repeat it on a Debian host: `apt install qemu-system-x86 ovmf socat imagemagick lvm2 mdadm`; `scripts/qemu-gui/vm.sh`
  now finds Debian's OVMF (`/usr/share/OVMF/*_4M.fd`). Build the LVM/RAID images with `sudo losetup`.

## v1.1.19 (2026-12-28, Grace): disks in use, drive types

- FORMAT, WIPE, CLONE and NEW TABLE share one check, `ironkey_drives::ops::ensure_not_in_use`: /proc/mounts plus an
  `O_EXCL` open, which fails for mounted partitions and active LVM/RAID members. Before, only mounted disks were refused.
- Drives were all labelled HDD (sysfs `0`/`1` parsed as `true`/`false`). Now SSD, NVMe (SSD) and removable (USB).
- UNMOUNT clears the Recovery source.
- Verified on the v1.1.19 ISO in QEMU: on an active LVM disk all four operations are refused (each logged as
  `disk_op_failed`), the image hash is unchanged and its volume still mounts; a free USB disk wipes; SSD, NVMe and USB
  labels are right. BIOS smoke test PASS, `sha256sum -c` OK. WIPE on a RAID1 member is
  refused too: both member images keep their hash and the array still mounts.
- Boot paths re-run on v1.1.19 with a Debian 12 disk: Secure Boot on (`OVMF_CODE_4M.secboot.fd` + `OVMF_VARS_4M.ms.fd`,
  both in Debian's `ovmf` package) reaches the GUI with kernel lockdown active, and the startup menu's
  `debian (shimx64.efi)` reaches Debian's login; Secure Boot off, DETECT INSTALLED OS then BOOT does too.
- SMART in INFO works for SATA (v1.1.17); NVMe shows "not available", use `smartctl` in the terminal.
- v1.1.18 checked too: LIST WINDOWS ACCOUNTS on a non-Windows disk gives "Could not find a SAM hive"; UNMOUNT reports
  success and the browser returns to `/`.

## v1.1.17 and v1.1.18 (2026-12-28, Grace): file browser and hidden failures

- v1.1.17: Copy, Cut, Rename, Delete and Props had never worked: a click always opened the entry, so nothing could be
  selected. Now one click selects and a second opens. Paste and Rename never overwrite (pasting a file onto itself
  would have emptied it), Delete asks first, and failures show in the panel.
- Verified on the v1.1.17 ISO in QEMU, contents checked from a shell: `/` listed at startup; paste onto itself refused with
  the file intact; copy, cut/paste, rename, new folder, delete (cancelled and confirmed), Props, viewer, search and
  closing it; new folder on a read-only volume shows "Read-only file system".
- v1.1.18: DETECT INSTALLED OS and LIST WINDOWS ACCOUNTS show an error instead of "0 found" when they fail; UNMOUNT reports
  its result and the browser leaves the unmounted folder.

## v1.1.14 to v1.1.16 (2026-12-28, Grace): every disk and recovery button clicked

Earlier rounds only checked that the tools were installed. Clicking every button in QEMU found these, all fixed:

| Version | Problem | Fix |
|---|---|---|
| 1.1.14 | MANUAL said WIPE does nothing and CLONE is informational. Both are real. | MANUAL corrected |
| 1.1.14 | FORMAT always made ext4; FAT32 became FAT16 on small disks | Filesystem chooser; `mkfs.fat -F 32 -I`, `mkntfs -F` |
| 1.1.15 | A damaged or blank disk had nothing to select | The disk itself is listed when it has no partitions |
| 1.1.15 | TESTDISK SCAN never ended and disabled every recovery button | `testdisk /log /cmd <disk> analyze,list`, no stdin |
| 1.1.15 | PhotoRec/Foremost results landed beside the destination | `photorec.N/` and `foremost_<time>/` inside it |
| 1.1.15 | After a whole-disk clone the original's volume vanished (one by-uuid link) | UUID and label from udev's per-device record |
| 1.1.16 | Disk buttons slid with the status text; WIPE could replace FORMAT under the pointer | Fixed positions |
| 1.1.16 | INFO called unmounted volumes "Unformatted" | Only without a UUID |
| 1.1.16 | FORMAT/WIPE/CLONE/NEW TABLE missing from the audit log | Logged in `start_disk_op` |

Verified in QEMU, results compared from the host:
- FORMAT (v1.1.14): ext4, FAT32, exFAT, NTFS, btrfs, XFS; the XFS volume mounts.
- CLONE byte-identical, WIPE all zeros with the other disk untouched, NEW TABLE a valid GPT (v1.1.13/14).
- Disk with a destroyed partition table (v1.1.15): TestDisk finds the lost partition and lists its files, DDRescue's
  image is identical, Foremost and PhotoRec recover a JPEG and a PNG with matching SHA-256; TestDisk and DDRescue left the source unchanged.

- v1.1.16 ISO (`sha256sum -c` OK, BIOS smoke test PASS): a blank disk can be selected and formatted; btrfs on 96 MB is
  refused with "too small to make a usable filesystem"; the buttons kept the same position through three status
  messages; INFO says "Unmounted" for an ext4 volume; after a clone both disks still list their volume; each
  operation has start and complete/failed lines in the audit log.
- LVM re-checked on v1.1.16, because v1.1.15 changed how volumes are listed: the LV mounts, and DETECT/BOOT starts
  a Debian with its root on LVM (login prompt).
- Secure Boot and the password resets weren't re-run on v1.1.16; that code hasn't changed since they passed.

## Follow-up checks on v1.1.13 (2026-12-28, Grace)

- **LVM root boot: PASS.** Debian 12 with its root on LVM and a separate `/boot`: DETECT INSTALLED OS listed
  `/dev/mapper/ikdebvg-root`, and BOOT reached Debian's login prompt (`root=/dev/mapper/ikdebvg-root ro ...`).
- **Encrypted volumes in the Drives panel: FAIL, open.** A LUKS test volume is listed with type `?` instead of
  encrypted, so MOUNT reports "LUKS passphrase required" and never opens the passphrase prompt. Not fixed yet.
  BitLocker depends on the same status check and hasn't been tested.

## Website page (live 2026-12-29)

https://www.aricummings.com/ironkey was corrected in aricummings.com PR #2 (`37c59f0`, site release v0.2.37) and read back
live: Secure Boot can stay on, encrypted volumes are a known issue, APFS, volatility3 and delta are gone, Download opens
the latest release. Still wrong: the text of `/work/ironkey`, which lives in the site's database (admin login needed);
the corrected wording is in that repo's `apps/api/Seed/seed-content.json`. When releasing the site, don't tag while
`main` is still building: the two builds share test ports on one machine and fail.

## Issue #12: acceptance test for whoever takes it

Open and unassigned on 2026-12-29. The IronKey builder can't write this fix (a safety classifier stopped that work),
so this section says what must be true and how to check it, not how to build it.

**Today (v1.1.13 to v1.1.19):** the LUKS volume shows type `?`; MOUNT prints "Mount failed: LUKS passphrase required" in
the Recovery panel and no passphrase dialog opens. BitLocker has never been tried.

**Done when all of these hold on a released ISO in QEMU**, using test disks made for the purpose:

| # | Do | Expect |
|---|---|---|
| 1 | Expand a LUKS1 and a LUKS2 volume | Shown as encrypted in the list and in INFO, never "Unformatted" |
| 2 | Press MOUNT | The passphrase dialog opens, and the passphrase isn't shown in clear |
| 3 | Enter the right passphrase | Mounted read-only; the browser opens it and a known file reads back correctly |
| 4 | Enter a wrong passphrase | A clear error, nothing mounted, and a second try with the right one works |
| 5 | Press Cancel | Nothing changes |
| 6 | UNMOUNT, then MOUNT again | Both work, with nothing left behind in `/dev/mapper` in between |
| 7 | WIPE or FORMAT it while mounted | Refused as in use |
| 8 | Rows 1 to 6 on a BitLocker volume | Same results, or the feature is marked unsupported in README, MANUAL and the website |
| 9 | Plain ext4, NTFS, LVM and RAID volumes | Still list and mount as in "v1.1.19" |
| 10 | The disk image before and after 1 to 6 | Same SHA-256 (nothing written) |
| 11 | Audit log and journal | The passphrase appears in neither |

**Where:** `ironkey-drives/src/enumerate.rs`, `ironkey-mount/src/`, `ironkey-ui/src/app.rs` and `modals/passphrase.rs`.
**Test rig:** `scripts/qemu-gui/vm.sh` on the Grace worker VM. A click right after boot can be lost, and in v1.1.16 and
later the button row is at y=742 on the 1280x800 screen.
**Then:** remove the known-issue notes from README, MANUAL §7 and the website page
(`apps/web/src/features/ironkey/content.ts` in aricummings.com), bump the version, tag `v*`, close #12.

## USB stick and watcher

- **P515 stick carried v1.1.13 when last checked (2026-12-28); it needs v1.1.19** (usb-stick HANDOFF, refreshed 2026-12-27 22:20; booted the IronKey 1.1.13
  GUI from the real stick in QEMU). Its `p515-watch.timer` auto-stages and verifies each new IronKey
  release on the laptop.
- **Real-hardware test** is the only open item, and only Ari can do it: tracked in GitHub issue #11 (checklist).
  `scripts/ironkey-watch.sh` runs daily from `ironkey-watch.timer` (AriPC user systemd, 09:13).
  It records the issue state, CI on main, the latest release and the stick copy in `.work/watch/STATUS.md`,
  and calls notify-send when the issue closes, CI fails or the stick falls behind.

## Archive restore test (2026-12-28): PASS, nothing to fix

I ran this from a fresh `git clone` of github.com/0xnullsect0r/IronKey at `7bd5c04` and the
published v1.1.12 release asset. Nothing came from the local working copy.

| Check | Result |
|---|---|
| `cargo test --workspace` (fresh clone, clean target dir) | 200 passed, 0 failed |
| `cargo fmt --check`, `cargo clippy --all-targets -D warnings` | clean (0 warnings) |
| CI on main `7bd5c04` | success |
| Open PRs | 0 |
| Release v1.1.12 | Latest, ISO + `.sha256`; `sha256sum -c` OK |
| `releases/latest` | redirects to `tag/v1.1.12` |
| www.aricummings.com/ironkey | 200 (Download → `releases/latest`) |
| Old site 0xnullsect0r.github.io/IronKey | 404 (removed) |
| `scripts/qemu-smoke.sh --bios` | PASS |
| UEFI GUI (QEMU virtio) | live: two screendumps 4 s apart differ |
| Expand `/dev/vda` → MOUNT | "MOUNTED at /mnt/ironkey/vda" (ro); browser opens it |
| EXTRACT ALL | "Extracted 3 files (109002 bytes)"; 3 files + 2 manifests in `/mnt/ironkey/recovered` |
| Deleted file (GUI terminal) | `tsk_recover`: "Files Recovered: 1", content intact |
| RESET LINUX PW `alice` + CONFIRM | "Reset Linux password for alice (backup: …)"; `alice::…`; volume back to `ro` |

Booting an installed OS, Windows password reset and Secure Boot on this same
v1.1.12 ISO were verified on 2026-12-27 (sections below). Still open, and only
possible with hardware: a real-PC test, and copying v1.1.12 onto the USB stick
(that's the USB-stick agent's job).

## Verification of v1.1.12 (2026-12-27)

- Secure Boot, tested in QEMU (OVMF `OVMF_CODE.secboot.4m.fd` + vars with Microsoft
  keys enrolled via `virt-fw-vars --secure-boot --enroll-redhat` from pip
  `virt-firmware`): shim, then Debian-signed GRUB 2.06, then IronKey reaches the GUI.
  The OS submenu lists Windows Boot Manager, 8 distro shims and UEFI Firmware
  Settings with no errors. `debian (shimx64.efi)` chainloaded the attached
  Debian 12, whose kernel reported "Secure boot enabled", and it reached the login prompt.
- Secure Boot off: shim, then signed GRUB, which hands over (`x86_64-efi/grub.cfg`) to
  IronKey's full GRUB 2.14 (`grubfull.efi`). The disk-scan submenu lists the
  attached Debian's loaders as before.
- Released v1.1.12 ISO, re-checked: Secure Boot on reaches the GUI ("Secure Boot is
  enabled"); Secure Boot off, the disk-scan submenu lists Debian's loaders;
  `qemu-smoke.sh --bios` PASS; `sha256sum -c` OK.
- How the ISO is built: `os/build.sh` Step 3a-ter-sb fetches the signed debs in the
  chroot; Step 8 rebuilds the ISO from its extracted tree with the boot options
  grub-mkrescue used.

## Verification of v1.1.10 (2026-12-27)

- CI green, with format, clippy (now blocking) and 200 tests. Release v1.1.10:
  `sha256sum -c` OK.
- Regression check in QEMU: with a Debian 12 disk, DETECT INSTALLED OS → BOOT
  kexec'd into Debian (`root=PARTUUID=… ro console=…` from its grub.cfg) and it
  reached the login prompt.

## Verification of v1.1.9 (2026-12-27)

- CI green (198 tests); release v1.1.9 `sha256sum -c` OK.
- NTFS test volume (mkntfs, with the regipy SAM/SYSTEM under
  `Windows/System32/config`): MOUNT shows `fuseblk`, read-only. LIST WINDOWS ACCOUNTS
  shows 3 accounts. CLEAR PW Preston + CONFIRM reports "Cleared … (backup: …)".
  chntpw then says "No NT MD4 hash found … BLANK password", and `/proc/mounts`
  shows the volume back to `fuseblk ro`. v1.1.8 failed on NTFS because
  `remount,rw` is ignored by FUSE.
- To build the NTFS image without root: `mkntfs -F img`,
  `ntfs-3g -o no_def_opts,uid=$(id -u),gid=$(id -g) img mnt`, copy, `fusermount -u mnt`.

## Verification of v1.1.8 (2026-12-27)

- CI green; release v1.1.8 `sha256sum -c` OK; Windows password reset verified
  as in the table above (v1.1.7 cleared the password but wrongly reported an error,
  because chntpw exits 2 on success).
- To reproduce: download `SAM.xz`/`SYSTEM.xz` from
  `github.com/mkorman90/regipy/tree/master/regipy_tests/data`, put them in
  `Windows/System32/config/`, `mkfs.ext4 -d` that tree into an image, attach it.

## Verification of v1.1.7 (2026-12-27)

- CI on main green (fmt, clippy, 197 tests). Release v1.1.7: ISO + `.sha256`,
  `sha256sum -c` OK.
- Real v1.1.7 ISO in QEMU (UEFI) with a Debian 12 cloud disk attached: GRUB's
  "Boot an installed operating system" submenu lists `debian (shimx64.efi,
  Secure Boot shim)`, `debian (grubx64.efi)`, the disk's fallback loaders and
  UEFI Firmware Settings. IronKey's own CD isn't listed. `debian (grubx64.efi)`
  reached Debian's login prompt.
- The v1.1.6 ISO had broken this submenu (the ISO's GRUB 2.14 flattened a
  function nested in the submenu block). That's fixed in v1.1.7, and v1.1.6 is marked
  superseded.
- GUI kexec (DETECT INSTALLED OS → BOOT) was verified on v1.1.6; v1.1.7 changes
  only GRUB files.
- How to test: Debian nocloud image
  (`cloud.debian.org/images/cloud/bookworm/latest/debian-12-nocloud-amd64.qcow2`)
  as a qcow2 overlay on `-drive …,if=virtio`. Debian's console goes to ttyS0, so
  watch `-serial file:` for "login:".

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

## Blockers (2026-12-29)

| Open item | Exactly what blocks it | What unblocks it |
|---|---|---|
| Issue #12, encrypted volumes in the Drives panel | On 2026-12-28 a safety classifier stopped the IronKey builder's response while it was working on this, with an instruction not to produce that content again. It isn't a technical, access or test problem, and splitting the work up or asking again doesn't change it for this agent. | Another agent or a person writes the fix. The bug reproduces every time on v1.1.13 to v1.1.19 and the acceptance test below is ready. The IronKey builder can then run the test and publish the release. |
| Text of `/work/ironkey` on aricummings.com | Stored in the site's database; needs the site's admin login, which this agent hasn't been given. | Someone with the login pastes the text from `apps/api/Seed/seed-content.json` (site repo, `work:ironkey`). |
| Real-PC test, issue #11 | Needs Ari's hardware and a real Windows install. | Ari works through the checklist in the issue. |

## Known gaps / next

- **Open bug:** encrypted volumes are not recognised in the Drives panel, GitHub issue #12 (see "Follow-up checks on v1.1.13").
- Windows reset is verified on real hives on NTFS, but not on a disk from an
  actual Windows install (hibernation/Fast Startup makes ntfs-3g refuse to write;
  the error message says so).
- kexec with a separate `/boot`: verified in QEMU (2026-12-27). I moved Debian's
  /boot to a second disk with an fstab entry; BOOT found it and Debian reached its
  login prompt. LVM roots auto-activate (v1.1.13); a LUKS-encrypted root must be unlocked in the
  Terminal (`cryptsetup open`) before DETECT/BOOT.
- Secure Boot (v1.1.11/12) works. With Secure Boot on, kexec from the GUI is blocked by
  kernel lockdown (use the GRUB menu instead), and the GRUB OS menu has fixed
  search-on-select entries (Windows + 8 distro shims) instead of a disk scan, so
  a distro not in that list isn't offered under Secure Boot.
- Not yet tested on real hardware since the freeze fix. OWNER-ONLY, tracked in issue #11 and watched daily.
- (Closed 2026-12-27) The workspace is clippy-clean. Format and clippy (`-D warnings`)
  checks both block CI now.
