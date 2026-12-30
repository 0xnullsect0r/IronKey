# IronKey: handoff

Last updated 2026-12-29. Current release: **v1.1.22**. `main` is ahead by one text fix (see Unreleased in
`CHANGELOG.md`), which ships with the next release.

## What it is

A bootable Debian 12 live USB/ISO whose GUI (`ironkey`: Rust + iced, kiosk in cage) recovers data from a PC without
installing anything. User documentation: `MANUAL.md`. Version history and reasons: `CHANGELOG.md`.

- **Release:** push a `v*` tag; `.github/workflows/release.yml` compiles the app in `rust:1-bookworm`, runs `os/build.sh`
  and publishes the ISO and `.sha256` (about 10 min). CI (format, clippy, tests) blocks on `main`.
- **Website:** https://www.aricummings.com/ironkey, in the aricummings.com repo (`apps/web/src/features/ironkey/content.ts`,
  with a test). It names no version: Download opens `releases/latest`. When releasing the site, don't tag while `main` is
  still building: the two builds share test ports on one machine and fail.
- **USB stick (P515):** owned by the usb-stick project, never written from here. `watch/STATUS.md` there says which version
  it has; its watcher stages new releases by itself.
- **Watcher:** `scripts/ironkey-watch.sh`, daily from `ironkey-watch.timer` on AriPC: issue #11, CI, release and stick version.

## Blockers (2026-12-29)

| Open item | Exactly what blocks it | What unblocks it |
|---|---|---|
| Issue #12, encrypted volumes in the Drives panel | On 2026-12-28 a safety classifier stopped the IronKey builder's response while it was working on this, with an instruction not to produce that content again. It isn't a technical, access or test problem, and splitting the work up or asking again doesn't change it for this agent. | Another agent or a person writes the fix. The bug reproduced every time on v1.1.13, nothing in the releases since then fixes it, and the acceptance test below is ready. The IronKey builder can then run the test and publish the release. |
| Text of `/work/ironkey` on aricummings.com | Stored in the site's database; needs the site's admin login, which this agent hasn't been given. | Someone with the login pastes the text from `apps/api/Seed/seed-content.json` (site repo, `work:ironkey`). |
| Real-PC test, issue #11 | Needs Ari's hardware and a real Windows install. | Ari works through the checklist in the issue. |

## Issue #12: acceptance test for whoever takes it

Open and unassigned on 2026-12-29. The IronKey builder can't write this fix (a safety classifier stopped that work),
so this section says what must be true and how to check it, not how to build it.

**Today (seen on v1.1.13, not fixed since):** the LUKS volume shows type `?`; MOUNT prints "Mount failed: LUKS passphrase required" in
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

## Tested, and on which version

All in QEMU, on the released ISO unless noted. Real hardware is issue #11.
Details of the v1.1.22 run: `TEST-LOG.md`.

| Area | Result | Last run |
|---|---|---|
| Boot: UEFI, BIOS, as a CD and as a USB disk | GUI or login reached | v1.1.22; as a USB disk v1.1.20 |
| Secure Boot on (Microsoft keys) | GUI, kernel locked down; startup menu starts an installed Debian (menu: v1.1.19) | v1.1.22 |
| Start an installed Linux from the GUI (kexec) | Debian login; also with root on LVM and separate `/boot` | v1.1.19, LVM v1.1.16 |
| EXTRACT ALL | Checksums verify, source unchanged; carries on past unreadable files | v1.1.20 |
| Undelete and carving: tsk_recover, PhotoRec, Foremost, DDRescue, TestDisk | Files recovered identical, also from a disk with a destroyed partition table (fragmented files can't be rejoined by carving) | PhotoRec, Foremost, DDRescue v1.1.22; others v1.1.15 |
| FORMAT (6 filesystems), WIPE, CLONE, NEW TABLE | Correct; refused on disks in use by a mount, LVM or RAID, and on the own stick | CLONE v1.1.22, also from a failing disk; others v1.1.14 to v1.1.20 |
| File browser: every button, search, viewers | Correct; never overwrites; errors shown | v1.1.17 |
| LVM and RAID1 volumes | Listed, mounted read-only | v1.1.19 |
| SMART | SATA yes; NVMe shows "not available" | v1.1.17 |
| Linux password reset | Works, backup made (clearing the password; setting a new one: v1.1.12) | v1.1.22 |
| Windows password reset | Works on real SAM hives on NTFS, not tried on a real install | v1.1.9 |
| Starting an installed Windows | Not tested, no Windows available. Same mechanism as the Linux entries | never |
| Encrypted volumes | **Fails**, issue #12 | v1.1.13 |
| Build from source, `write-usb.sh` | Clean clone builds an ISO whose GUI starts (v1.1.20 code); flashing matches the ISO byte for byte; system disk, partitions and bad checksums refused | 2026-12-29 |

## Known limits

- With Secure Boot on, kernel lockdown blocks the GUI's BOOT button, and the startup menu offers a fixed list (Windows and
  8 distributions) instead of scanning the disks.
- A failing drive should be imaged with DDRESCUE first. EXTRACT ALL keeps what it can read of a damaged file, but doesn't
  retry bad sectors.
- Windows that was hibernated or used Fast Startup can't be written to; the error says so.
- The Drives panel shows type `?` for every volume that isn't mounted, ext4 included; the type appears after MOUNT. It is the
  same type detection as issue #12, so it belongs to that fix.
- APFS isn't supported: `apfs-fuse` isn't packaged in Debian 12.

## How to test an ISO

On the Grace worker VM (`ssh aetheris@10.83.6.42`, nested KVM). AriPC may pause QEMU, and its `/tmp` is RAM: keep images on disk.

1. `bash scripts/qemu-smoke.sh ironkey.iso --bios`: boots to login.
2. `scripts/qemu-gui/vm.sh start ISO [disk.img]`, then `shot NAME`, `click X Y`, `type TEXT [noret]`, `stop`. The screen is
   1280x800 and the disk buttons are at y=742. The first click after boot can be lost. Buttons in the Recovery panel move
   down when a status line appears, so take a screenshot first.
3. Test disks without root: `mkfs.ext4 -d DIR disk.img`; leave a deleted file with `debugfs -w -R "rm /path" disk.img`.
4. Secure Boot: `OVMF_CODE_4M.secboot.fd` with `OVMF_VARS_4M.ms.fd` (package `ovmf`), `-machine q35,smm=on`.
5. An installed system: `cloud.debian.org/images/cloud/bookworm/latest/debian-12-nocloud-amd64.qcow2`.
6. `write-usb.sh`: `modprobe scsi_debug dev_size_mb=700 removable=1` gives a fake removable disk in memory.

## Traps

- **GRUB:** the ISO carries two, Debian's signed 2.06 and the full one it hands over to when Secure Boot is off. The signed
  one has no `regexp` and can't parse a function inside `if`; keep functions in `os/grub/osmenu.cfg` at top level and
  re-check the menu on a real ISO.
- **cage/wlroots 0.15:** needs `WLR_NO_HARDWARE_CURSORS=1`, `WLR_RENDERER=pixman` and `ICED_BACKEND=tiny-skia`. Without a
  usable GPU driver it falls back to a root shell on tty1.
- **Never block the UI thread.** A blocking terminal read froze the whole GUI up to v1.1.2.
- **ntfs-3g ignores `remount,rw`:** unmount and mount again (`with_writable_mount`).
- **chntpw exits 2 on success:** judge by its output.
- **Every destructive operation goes through `ironkey_drives::ops::ensure_not_in_use`.**
- **ddrescue trusts its mapfile:** never pass one left over from another disk; it skips what the map marks as done.
- **Test recovery buttons on a fresh boot, each as the first one pressed.** An earlier tool creates the destination folder
  and hides bugs in the next (fixed for DDRESCUE in v1.1.22).
