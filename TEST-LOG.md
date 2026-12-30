# Test log: v1.1.22

2026-12-29, on the published `ironkey-v1.1.22.iso`
(SHA-256 `36c7ed9fa09a4956ebf20ef545b7891efff04affb53385031726240dc3d951e6`), in QEMU/KVM on the Grace worker VM.
GUI steps were done by clicking the real GUI; results were read from the disk images or the serial console.

| Test | Result |
|---|---|
| Download matches the published checksum | PASS |
| Unit tests (211) and clippy, on the source | PASS |
| Boot with BIOS, to login (`scripts/qemu-smoke.sh --bios`) | PASS |
| Boot with UEFI, to the GUI | PASS |
| Boot with UEFI and Secure Boot (Microsoft keys), to the GUI; kernel lockdown is `integrity` | PASS |
| CLONE a 48 MB disk; target compared byte for byte | PASS |
| Blank the target and CLONE again to the same device name | PASS (v1.1.20 copied nothing and reported success) |
| DDRESCUE IMAGE as the first step, on a disk with an unreadable 4096-byte area | PASS: `recovered/vdc.img`, map and hash report written, and "4096 bytes of the disk could not be read" shown |
| DDRESCUE IMAGE a second time | PASS: `vdc-2.img`, first image kept |
| CLONE the same failing disk | PASS: the unread bytes are reported |
| PHOTOREC, 3 deleted JPEGs on ext4 | 2 of 3 recovered identical |
| FOREMOST, same disk | 2 of 3 identical, the third damaged |
| MOUNT and UNMOUNT an ext4 volume | PASS |
| RESET LINUX PW, clearing the password | PASS: `/etc/shadow` cleared for that user only, backup written, `e2fsck -fn` clean |
| **LUKS volume: unlock, mount read-only, extract** | **NOT RUN: not supported from the Drives panel yet, issue #12** |
| **BitLocker volume: unlock, mount read-only, extract** | **NOT RUN: not supported from the Drives panel yet, issue #12** |
| Boot from the real P515 USB stick through GRUB and Ventoy, in QEMU, to the GUI | PASS; the ISO on the stick matches the checksum |
| Windows password reset | Not run on this version (last: v1.1.9, on real SAM hives) |
| Starting an installed Windows, real PC | Never run, issue #11 |

The third JPEG most likely isn't stored in one piece: it lies across an ext4 block-group boundary, and carving can't rejoin
fragmented files.

The acceptance test for issue #12 is in `HANDOFF.md`. Results for older versions are in its "Tested" table.
