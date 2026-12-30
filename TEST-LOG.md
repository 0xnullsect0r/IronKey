# Test log

## v1.1.23: encrypted volumes

2026-12-29, on the published `ironkey-v1.1.23.iso`
(SHA-256 `131ef217e6f86760def90effbaffe539277e94b42ba32b07c0407242f45afd8e`), in QEMU/KVM on the Grace worker VM.
Disks: LUKS2 with ext4; LUKS1 with LVM and ext4; BitLocker (AES-XTS 128) with NTFS. The BitLocker disk is one of
cryptsetup's published test images, with a new filesystem and files put inside.

| Test, by clicking the GUI | Result |
|---|---|
| The three volumes are listed as LUKS, LUKS and BitLocker | PASS |
| MOUNT opens the dialog; the passphrase is shown as dots | PASS |
| Wrong passphrase: "Wrong passphrase or recovery key", nothing mounted, and the right one then works | PASS |
| LUKS2 with its passphrase: mounted read-only, 3 MB file has the right SHA-256 | PASS |
| BitLocker with its 48-digit recovery key: the same | PASS |
| LVM inside LUKS1: the volume appears in the list, mounts, and its file reads back | PASS |
| EXTRACT ALL from the LUKS2 volume: SHA-256 matches | PASS |
| Cancel changes nothing | PASS |
| UNMOUNT leaves nothing in `/dev/mapper`; MOUNT then works again | PASS |
| WIPE on an unlocked volume is refused | PASS |
| All three disk images unchanged after the read-only tests (SHA-256) | PASS |
| "Allow changes": writable, and locks again on UNMOUNT | PASS (LUKS2) |
| The keys used are not in the journal, nor the passphrase in the process list | PASS |
| Plain ext4 and NTFS disks show their type and mount | PASS |
| Boot with BIOS, to login | PASS |

| Automated or scripted test | Result |
|---|---|
| Unit tests (211), including BitLocker with a stand-in for cryptsetup | PASS |
| `ironkey-mount/tests/unlock.rs`: LUKS1 and LUKS2 on a loop device; also runs in CI | PASS |
| The same code on 5 BitLocker images (AES-XTS 128 and 256, AES-CBC 128, AES-CBC with diffuser, BitLocker To Go), each with password, recovery key, recovery key without dashes, and a wrong key | PASS |

Not tested: a drive encrypted by a real Windows PC with its own files on it, and software RAID on this version.

## v1.1.22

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
| **LUKS volume: unlock, mount read-only, extract** | Not supported in this version; see v1.1.23 |
| **BitLocker volume: unlock, mount read-only, extract** | Not supported in this version; see v1.1.23 |
| Boot from the real P515 USB stick through GRUB and Ventoy, in QEMU, to the GUI | PASS; the ISO on the stick matches the checksum |
| Windows password reset | Not run on this version (last: v1.1.9, on real SAM hives) |
| Starting an installed Windows, real PC | Never run, issue #11 |

The third JPEG most likely isn't stored in one piece: it lies across an ext4 block-group boundary, and carving can't rejoin
fragmented files.

Results for older versions are in the "Tested" table in `HANDOFF.md`.
