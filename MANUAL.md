# IronKey User Manual

**IronKey** is a bootable USB forensics and drive-recovery operating system written
entirely in Rust. It boots directly into a fullscreen, four-panel application — no
desktop environment, no login screen — giving you a focused workspace for inspecting
drives, mounting filesystems (including encrypted ones), browsing files, running a
full shell, and recovering data or resetting account passwords.

This manual documents the behaviour that is actually implemented in the current
source tree. Where a capability exists only partially (a button that is informational
rather than wired to an operation, or a backend function the GUI does not yet call),
this is called out explicitly and marked **(planned / use the terminal)**.

> **Authorized use only.** IronKey includes tools that can destroy data, bypass local
> account passwords, image whole disks, and boot other operating systems. Use it only
> on hardware and data you own or are explicitly authorized to work on. You are
> responsible for complying with all applicable laws and policies.

---

## Table of Contents

1. [What IronKey Is (and the read-only promise)](#1-what-ironkey-is)
2. [Building and Flashing the USB](#2-building-and-flashing-the-usb)
3. [Booting IronKey (UEFI + BIOS)](#3-booting-ironkey)
4. [The Interface: Panels, Header, Status Bar](#4-the-interface)
5. [Keyboard Navigation and Shortcuts](#5-keyboard-navigation-and-shortcuts)
6. [Drives Panel](#6-drives-panel)
7. [Mounting Encrypted and Foreign Volumes (LUKS, BitLocker, APFS, NTFS)](#7-mounting-encrypted-and-foreign-volumes)
8. [File Browser](#8-file-browser)
9. [Terminal](#9-terminal)
10. [Recovery Panel](#10-recovery-panel)
11. [Shutting Down and Rebooting](#11-shutting-down-and-rebooting)
12. [Troubleshooting and FAQ](#12-troubleshooting-and-faq)
13. [Appendix: Pre-installed Tools](#13-appendix-pre-installed-tools)

---

## 1. What IronKey Is

IronKey boots a minimal Debian "bookworm" base into RAM. At runtime, `live-boot`
mounts a read-only squashfs image and layers a writable **tmpfs overlay** on top of it.
`cage` (a Wayland kiosk compositor) launches the IronKey binary as the sole
full-screen application.

```
GRUB → linux kernel → initramfs (live-boot) → squashfs + overlayfs → systemd → cage → ironkey
```

### The live system is stateless and non-destructive by default

- The IronKey USB is mounted **read-only**. The writable layer is a RAM-backed
  overlay (`LIVE_OVERLAY=overlayfs`), and persistence is explicitly disabled
  (`LIVE_PERSISTENCE=false`). **Nothing is written back to the USB stick**, and all
  changes to the running system are discarded on reboot.
- Swap is never activated (`LIVE_SWAP=false`), so IronKey does not touch any swap
  partition on the host.
- IronKey does **not** auto-mount, auto-write, or modify the host machine's disks on
  its own. The host's drives are only touched when **you** take an explicit action
  (mount, format, new partition table, password reset, extract, carve, clone, wipe).

### Important nuance about "read-only"

The *operating system* is read-only/stateless, but **individual operations you start
can and do write to target media**:

- The Drives panel **Mount** button mounts a volume **read-only**. This is a
  software read-only mount, not a hardware write blocker; for strict evidence
  integrity, also use a hardware write blocker.
- APFS volumes are an exception: they are always mounted **read-only** because the
  `apfs-fuse` driver is read-only on non-Apple systems.
- Password reset, format, new partition table, and extract-all all write to their
  targets by design. Password reset remounts the volume read-write only for the
  write, then back to read-only.

> ⚠ **Recover deleted files first.** Deleted files survive only until their disk
> blocks are reused. *Any* write to that volume (a password reset, extracting or
> copying files onto it, formatting, even mounting it read-write) can overwrite
> them for good. Before changing anything on a disk that may hold deleted data,
> image it (**DDRESCUE IMAGE**) or run undelete/carving with the destination on a
> **different** drive.

### The application layout

The current build exposes **four** panels, rendered side by side:

1. **Drives & Partitions**
2. **File Browser**
3. **Terminal**
4. **Recovery Tooling**

---

## 2. Building and Flashing the USB

The one-command path (from a Linux host with Docker):

```bash
git clone https://github.com/0xnullsect0r/IronKey
cd IronKey
sudo ./write-usb.sh --drive /dev/sdX      # ⚠ erases the target drive
```

`write-usb.sh` options:

| Option | Meaning |
|---|---|
| `--drive <dev>` | Target block device, e.g. `/dev/sdb` (required unless `--qemu`) |
| `--skip-build` | Skip building; flash an existing ISO |
| `--iso <file>` | ISO to flash (implies `--skip-build`) |
| `--qemu` | Boot the built ISO in QEMU instead of flashing (for testing) |
| `--yes` | Skip the confirmation prompt |
| `--help` | Show help |

To build the ISO directly: `sudo bash os/build.sh ironkey.iso`. On non-Debian hosts
(Arch, CachyOS, Fedora, …) the script re-executes itself inside a `debian:bookworm`
Docker container automatically. The app is compiled in a Debian 12 container so that it matches the
image; set `IRONKEY_PREBUILT` to a binary built on Debian 12 to skip that step.

The result is a **hybrid ISO** that boots on both BIOS (El Torito) and UEFI, with the
volume label `IRONKEY`.

---

## 3. Booting IronKey

### Requirements

- An x86-64 machine (UEFI or legacy BIOS).
- Secure Boot can stay **on**: IronKey boots via Microsoft-signed shim and
  Debian-signed GRUB/kernel. With Secure Boot on, kernel lockdown applies: the
  Recovery panel's kexec BOOT of an installed OS is refused (use the GRUB
  "Boot an installed operating system" menu instead), and that menu offers fixed
  entries rather than a full disk scan.
- Set the USB as the first boot device in your firmware, or use the firmware's
  one-time boot menu.

### The GRUB menu

GRUB finds the USB **by its volume label** (`search --label IRONKEY`), so it works
regardless of which disk/port the stick is on. You will see a 5-second countdown and
these entries:

- **IronKey** — the normal entry. Boots `live` with an overlay, quiet logging, and a
  forced VGA text handoff (`gfxpayload=text`) so the screen stays visible on all
  hardware until the kernel brings up its own framebuffer.
- **IronKey (verbose / debug)** — identical but with full kernel logging
  (`loglevel=7`); use this when diagnosing a boot hang.
- **IronKey (safe video — nomodeset)** — disables kernel mode-setting for machines
  whose GPU driver blanks the screen or fails to initialize.
- **Boot an installed operating system (host disk) →** — a submenu that turns IronKey
  into a rescue boot menu for a machine with a broken bootloader. When opened, it
  scans every attached disk (skipping the IronKey stick itself) and lists one entry
  per bootloader it finds, which it then **chainloads**:
  - **UEFI:** every EFI System Partition is searched for `EFI/*/*.efi`. It lists the
    Windows Boot Manager (`bootmgfw.efi`), each distro's GRUB (`grubx64.efi`),
    systemd-boot, rEFInd, shim (marked "Secure Boot shim"; prefer the GRUB entry,
    since IronKey itself runs with Secure Boot off), and each disk's fallback
    `BOOT/BOOTX64.EFI`. Entries show the partition, e.g. `debian (grubx64.efi) on
    hd0,gpt15`. Also: **UEFI Firmware Settings**.
  - **BIOS / legacy:** one entry per hard disk that chainloads its boot sector, which
    starts whatever that disk boots (Windows bootmgr, GRUB, …).
  - If nothing is found you get a "No installed operating system found" entry.

### What you see on boot

After the kernel and `systemd` come up, `cage` launches IronKey full screen. The
`ironkey.service` unit:

- Runs on `/dev/tty1`, ordered after udev has settled so all disks and input devices
  are enumerated.
- Runs the compositor (`cage`, which refuses to run as root) as the unprivileged
  `ironkey` user with a logind seat session; the IronKey app itself is started as
  root through a single sudo rule (`/etc/sudoers.d/ironkey`) because it needs raw
  disk access.
- Composites and renders on the CPU (`WLR_RENDERER=pixman`, `ICED_BACKEND=tiny-skia`),
  so no working 3D driver is needed.
- `cage -s` **allows VT switching**.

**If the GUI cannot start** (no usable KMS GPU driver, e.g. the `nomodeset` safe-video
entry or a VM's plain std-VGA adapter), IronKey does not leave you at a blank screen:
after ~30 s it drops to a **root shell on tty1** with a yellow notice. Every CLI
recovery tool (ddrescue, photorec, testdisk, chntpw, cryptsetup, dislocker, …) is
available there. `journalctl -u ironkey` shows why the GUI failed.

The IronKey window shows a **header bar** (logo, live CPU %, RAM used/total, clock),
the **four panels**, and a **status bar** at the bottom.

---

## 4. The Interface

### Header bar

`◈ IRONKEY v0.1.0` on the left; on the right, live **CPU %**, **RAM used / total (MB)**,
and a **clock**. These refresh on a 2-second tick.

### Panels

The four panels are laid out in a resizable pane grid (drag the dividers to resize).
Each panel has a focus state; the focused panel is where keyboard shortcuts act.

### Status bar

- **Left:** details of the currently selected partition — `/dev/<name> │ <fs> │ <size>`
  and, if mounted, `│ MOUNTED at <path>`. Shows "No partition selected" when nothing is
  selected.
- **Middle:** the drive-action buttons (MOUNT, UNMOUNT, FORMAT, CLONE, WIPE, NEW TABLE,
  INFO). Buttons enable/disable based on whether a partition is selected and whether it
  is mounted.
- **Right:** live disk I/O rate (`↑` write / `↓` read).

---

## 5. Keyboard Navigation and Shortcuts

| Key | Action |
|---|---|
| `Tab` | Cycle focus: Drives → Browser → Terminal → Recovery → Drives |
| `Shift+Tab` | Also moves forward (reverse cycling is not yet implemented) |
| `Ctrl+1` | Focus Drives panel |
| `Ctrl+2` | Focus Browser panel |
| `Ctrl+3` | Focus Terminal panel |
| `Ctrl+4` | Focus Recovery panel |
| `Ctrl+F` | Toggle the file-browser search bar |
| `Ctrl+C` | Copy selected file |
| `Ctrl+X` | Cut selected file |
| `Ctrl+V` | Paste into current directory |
| `Ctrl+D` | Unmount the selected partition |
| `F2` | Rename the selected file |
| `F5` | Refresh drives + current directory listing |
| `Delete` | Delete the selected file (non-recursive for directories) |
| `Esc` | Cancel the active modal or inline edit |
| `Ctrl+Q` | Shutdown (asks for confirmation) |
| `Ctrl+R` | Reboot (asks for confirmation) |

> Because `Ctrl+C`/`Ctrl+X`/`Ctrl+V` are captured as file operations, the GUI terminal
> does **not** receive `Ctrl+C` as an interrupt. To send control characters to a
> running shell program, switch to a raw VT (`Ctrl+Alt+F2`).

Mouse: click a drive to expand/collapse it, click a partition to select it, click
files to open/navigate, drag pane dividers to resize.

---

## 6. Drives Panel

The Drives panel enumerates every physical block device by reading `/sys/block`
(virtual devices like `loop`, `ram`, `zram`, `dm-`, `sr`, `fd` are skipped). The list
auto-refreshes every 2 seconds and on `F5`.

### Drive rows

Each drive shows an icon (`⚡` SSD/NVMe, `💿` spinning disk), its kernel name
(`/dev/sda`), a type tag (**USB** if removable, else **HDD**/**SSD**), the model string,
total size, and a health dot. Click a drive to expand it and reveal:

- A **partition bar** visualizing the layout.
- A row per partition with a status icon:
  - 🟢 Mounted  🟡 Unmounted  🔵 Encrypted (LUKS/BitLocker)  ⚪ Unformatted  🔴 Error

Partition rows show the device name, label (if any), filesystem, size, and mount point.
Click a partition to **select** it — the status bar and action buttons then apply to it.

Mounts come from `/proc/mounts`; the filesystem type, label and UUID come from udev.

### Actions (status-bar buttons)

#### MOUNT
Mounts the selected partition. If the partition is detected as **Encrypted**, a
passphrase modal opens first (see [§7](#7-mounting-encrypted-and-foreign-volumes)).
Otherwise it auto-detects the filesystem and mounts it **read-only** at
`/mnt/ironkey/<name>`. The file browser opens the new mount point, and the Recovery
panel's *Mounted volume* path is filled in for you. Filesystems written directly on a
whole disk (no partition table) appear as a single volume named after the disk. So do
blank disks and disks whose partition table is damaged, so they can still be imaged,
carved or formatted.

#### UNMOUNT
Unmounts the selected partition (uses a lazy detach, `MNT_DETACH`). Also bound to
`Ctrl+D`. Only enabled when the partition is mounted.

#### FORMAT  ⚠ destructive
Opens a format modal. Pick the filesystem (ext4 is preselected), then type
**`CONFIRM`** to enable the action. Supported filesystems: **ext4, FAT32, exFAT, NTFS, btrfs, XFS** (via the matching `mkfs.*`
tool). The partition must be unmounted.

> **Warning:** Formatting erases all data on the partition and cannot be undone.

#### CLONE  ⚠ overwrites the destination
Copies the selected partition to a **block device** (e.g. `/dev/sdc1`) or an **image
file** (e.g. `/mnt/evidence/image.img`). Enter the destination and type **`CONFIRM`**.
It uses `ddrescue`, which copes with failing media, and falls back to a plain block copy
if `ddrescue` is missing. The mapfile is saved next to an image, or under `/tmp` for a
device. A mounted destination or an existing image file is refused. If part of the source
can't be read, the rest is still copied and the status bar says how many bytes are missing.

> **Warning:** A destination device is completely overwritten. Check its name first.

#### WIPE  ⚠ destructive
**Erases the selected partition for real.** After you type **`CONFIRM`**, IronKey clears
the filesystem signatures (`wipefs -a`) and overwrites every byte with zeros. A mounted
partition is refused. For random-data or multi-pass wipes, use `shred` in the Terminal.

> **Warning:** Wiped data cannot be recovered.

#### NEW TABLE  ⚠ destructive
Creates a **new GPT partition table** on the parent drive of the selected partition.
You must type **`CONFIRM`**. This runs `parted --script /dev/<drive> mklabel gpt` and
**erases the existing partition table and all data on the disk.**

#### INFO
Opens an info modal for the selected partition and asynchronously reads **SMART** data
from the parent drive.

### SMART diagnostics

SMART is read with a **direct ATA passthrough ioctl** (`HDIO_DRIVE_CMD` / SMART READ
DATA) — no external `smartmontools` needed for the GUI readout. The info modal reports:

- Overall health: **PASSED / FAILED**
- Temperature (°C), when available
- Reallocated sector count, current pending sectors, uncorrectable sectors
- Power-on hours

Health is judged failed if reallocated or uncorrectable sectors are non-zero, or
pending sectors ≥ 100.

> SMART over USB bridges and many NVMe devices often returns nothing through the ATA
> ioctl path; the modal then shows no SMART table. For those drives, use the terminal:
> `smartctl -a /dev/sdX` or `nvme smart-log /dev/nvmeXnY` (aliased as `smart` /
> `nvme-smart`).

---

## 7. Mounting Encrypted and Foreign Volumes

IronKey auto-detects filesystems by reading superblock **magic bytes** and routes the
mount to the right driver. Detected types include ext2/3/4, FAT12/16/32, exFAT, NTFS,
btrfs, XFS, HFS+, ISO 9660, F2FS, LUKS, BitLocker, and APFS.

Mount points default to `/mnt/ironkey/<device-name>`.

### Encrypted volumes (LUKS1, LUKS2, BitLocker)

Encrypted volumes are marked as such in the Drives panel. Select one and press **MOUNT**:

1. Enter the volume's own key: the **passphrase** for LUKS, or for BitLocker the **password** or
   the **48-digit recovery key** (with or without the dashes).
2. Leave **Allow changes** off to unlock it read-only. A password reset needs it on.
3. Press **UNLOCK**. This can take a few seconds. The volume is mounted at
   `/mnt/ironkey/<name>` and opens in the file browser, ready for EXTRACT ALL.

**UNMOUNT** also locks it again. IronKey can't open a volume without its key.

- **Encrypted Linux installs** usually hold an LVM group instead of a filesystem. After
  unlocking, its volumes appear in the list as drives of their own: select one and press
  **MOUNT**. The encrypted volume then stays unlocked until you shut down, or until you run
  `vgchange -an <vg>` and `cryptsetup close ironkey_<name>` in the Terminal.
- **Windows PCs that never ask for a BitLocker password** keep the key in the PC's TPM chip. Use
  the recovery key: it is usually saved in the owner's Microsoft account, at
  <https://account.microsoft.com/devices/recoverykey>.

IronKey uses `cryptsetup` for both formats and hands it the key on stdin, so the key doesn't
appear in the process list or in any log. BitLocker startup-key files (`.BEK`) work from the
Terminal: `cryptsetup open --type bitlk --readonly --key-file <file.BEK> /dev/<dev> <name>`.

### NTFS

NTFS mounts try the in-kernel **`ntfs3`** driver first (read-write, fast) with
`nls=utf8`, and fall back to the **`ntfs-3g`** FUSE driver if `ntfs3` fails. Pass a
read-only option from the terminal if you need write protection.

### APFS (macOS)

> **Not included in the ISO:** `apfs-fuse` isn't packaged in Debian bookworm, so APFS volumes
> don't mount unless you add it to the image yourself.

With it, APFS containers (detected by the `NXSB` signature) are mounted with **`apfs-fuse`**,
**read-only** (`-o allow_other`). This is the correct and expected behaviour — the
driver is read-only on non-Apple systems, which also makes APFS mounts inherently
forensically safe. Terminal alias: `mount-apfs`.

### Other encrypted/volume types

`VeraCrypt` and `ZFS` are recognized as types in the detection layer but are not wired
to a dedicated GUI mount path; handle them from the terminal (`veracrypt`/`zpool import`
— note ZFS requires a kernel module that the stock image does not ship, so the `zpool`/
`zfs` CLIs are best-effort only).

---

## 8. File Browser

The center panel browses any mounted filesystem (and the live system's own paths). It
opens at `/`.

### Navigation

- A **breadcrumb bar** at the top shows the current path; click any segment to jump to
  it.
- **Click once to select** an entry; click it again (or double-click) to open it: a
  directory is entered, a file opens in the viewer.
- Files list with icon, name, size, modified time, and permissions. Directories are
  tinted a different color. The list distinguishes directories, symlinks, regular
  files, and "other".

### File operations (toolbar + shortcuts)

| Toolbar | Shortcut | Action |
|---|---|---|
| 📁+ | — | New folder (inline-named; defaults to "New Folder") |
| Copy | `Ctrl+C` | Copy selected file to the clipboard |
| Cut | `Ctrl+X` | Cut selected file to the clipboard |
| Paste | `Ctrl+V` | Paste into the current directory |
| Rename | `F2` | Inline rename of the selected file |
| Delete | `Delete` | Delete the selected file, after a confirmation |
| Props | — | Show file properties modal |

Behaviour notes:

- **Copy/Cut/Paste** use a single-item clipboard. Paste copies (Copy) or moves (Cut) the
  item into the current directory; a cut clears the clipboard after pasting. Moves fall
  back to copy-then-delete across filesystems.
- **Delete is non-recursive for directories** — a directory must be empty to delete it
  from the GUI. Use the terminal (`rm -rf`, aliased `rmrf`) to remove a non-empty tree.
- **Nothing is ever overwritten.** Paste and Rename refuse if the name is already taken.
- **Only files are copied**, not folders; use **EXTRACT ALL** or the terminal for those.
- If something fails, such as writing to a read-only volume or reading a damaged folder,
  the reason is shown in red above the list.
- After any operation the directory listing refreshes automatically.

### Search

Press `Ctrl+F` (or the search toggle) to open the search bar. Enter a **name pattern**
(glob with `*` and `?`, case-insensitive) and submit. Search walks the current
directory up to **3 levels deep** and replaces the file list with the matches. The
search backend also supports content-pattern and size filters, though the GUI search
bar currently exposes name matching only. Toggle search off to return to normal
browsing (press `Ctrl+F` again, or the ✕ button).

### Viewers: text and hex

Opening a file loads up to **512 KiB** and auto-selects a view mode:

- **Text viewer** — shown when the content looks like UTF-8 text (no null bytes,
  <10% high bytes). Displays the decoded text.
- **Hex viewer** — shown for binary content: 16 bytes per line with offset, hex
  columns, and an ASCII gutter (non-printable bytes shown as `.`).

Files larger than 512 KiB are truncated in the viewer (the modal notes this). For full
hex or large-file inspection, use the terminal tools `hexyl`, `bat`, or `hexedit`.

---

## 9. Terminal

The Terminal panel is a real shell backed by a **PTY** (`portable-pty`). On startup
IronKey spawns the best available shell, preferring **zsh** (`/usr/bin/zsh` →
`/bin/zsh` → bash → `/bin/sh`), with `TERM=xterm-256color` and `COLORTERM=truecolor`.
Output is parsed through a VT100/ANSI parser (`vte`) into a scrollback buffer of up to
**10,000 lines**; the panel renders the most recent ~200 lines in a monospace font,
anchored to the bottom.

### Using it

Type a command into the input line and press **Enter** to send it (with a newline) to
the shell. The panel is **line-oriented**: you submit whole command lines, and output
streams back on the 2-second poll tick.

> **Interactive full-screen (curses) programs** — `testdisk`, `photorec` (interactive
> mode), `htop`/`btm`, `vim`/`nano`/`micro`, `gparted` — are best run on a **raw virtual
> terminal**. Switch with `Ctrl+Alt+F2` to a login shell (cage was started with `-s` to
> permit VT switching). The in-GUI terminal is ideal for one-shot commands and
> scripted/non-interactive tools.

### The zsh environment

The shipped zsh config (`/etc/zsh/zshrc.local` + `/etc/zsh/ironkey-aliases.zsh`) adds a
**Starship** prompt, a welcome banner, and a large set of aliases and helper functions.
Highlights:

- **Rust-native replacements** (used automatically when present): `ls`→`eza`,
  `cat`→`bat`, `find`→`fd`, `grep`→`rg`, `du`→`dust`, `ps`→`procs`, `top`/`htop`→`btm`,
  `cp`→`xcp`, `hexdump`/`xxd`→`hexyl`, `sed`→`sd`, plus `ouch` for archives.
- **Disk/partition helpers:** `lsblk` (rich columns), `blkid-all`, `sgdisk-list`,
  `parted-list`, and `mk*` shortcuts (`mkext4`, `mkfat32`, `mkntfs`, …).
- **Imaging/cloning:** `rescue` (`ddrescue -d -r3`), `dd-safe`, `rsync-clone`,
  `clone-ext`/`clone-ntfs`/`clone-fat` (partclone).
- **Diagnostics:** `smart`, `smart-health`, `nvme-smart`, `hdparm-speed`, `iostat-watch`,
  `dmesg-usb`, `dmesg-disk`.
- **Encryption:** `luks-open`/`luks-close`/`luks-status`, `bl-mount` (dislocker),
  `hash-dir` (hashdeep), `sha256`/`md5`.
- **Forensics:** `td`/`pr` (testdisk/photorec), `mmls-list`/`fls-list`/`fsstat-info`
  (Sleuth Kit), `bw`/`bw-extract` (binwalk), `strings4`/`strings8`, `hex` (hexedit).
- **Safety aliases:** `rm`/`mv`/`cp` are `-i` (prompt first); use `rmf`/`rmrf` to force.
- **IronKey helper functions:** `ik-disks` (quick overview), `ik-mount <dev>` (mounts,
  prompting for LUKS/BitLocker passphrases, APFS read-only), `ik-umount`,
  `ik-clone <src> <dst>` (ddrescue/pv with a 5-second abort window), `ik-smart`,
  `ik-hash`, `ik-wipe` (zero-fill, requires typing `YES`), `ik-info`.

Shell history is written to `/tmp/.zsh_history` (RAM only — discarded on reboot).

---

## 10. Recovery Panel

> **Authorized use only.** The Recovery panel can clear or reset local-account
> passwords, image and carve whole disks, bulk-copy every file off a volume, and boot
> another installed OS. Only use it on systems and data you own or are explicitly
> authorized to recover. Bypassing a password you are not entitled to bypass may be a
> crime.

The panel is organized into sections. A status line at the top shows the current
operation (amber while busy, green when idle/finished). Most actions are disabled while
an operation is running.

### Shared paths

Two input fields drive several operations:

- **Mounted volume (source / OS root)** — the mount point of the target volume, e.g.
  `/mnt/ironkey/sdb1`. Used as the Windows/Linux root for password reset and the source
  for extract-all. (Booting an installed OS mounts that OS's own partition itself.)
- **Destination directory** — where recovered/carved/extracted files are written, e.g.
  `/mnt/ironkey/recovered`. **This should be a different, writable volume** (never the
  source you are recovering from).

Mounting a volume in the **Drives** panel fills in *Mounted volume* for you. The
destination defaults to `/mnt/ironkey/recovered`, which is in RAM (lost at
shutdown); point it at a different, writable drive for anything you want to keep.

> ⚠ Run undelete/carving **before** a password reset or any other write to the same
> volume: writes can reuse the blocks of deleted files (see
> [the read-only nuance](#important-nuance-about-read-only)).

### Boot an installed OS

1. Press **DETECT INSTALLED OS**. This runs `os-prober` (requires root; it mounts
   candidate partitions read-only) and lists each detected OS as
   `<device> [Linux|Windows|macOS|Unknown] <name>`.
2. For a **Linux** install, press **BOOT**. IronKey mounts that OS's partition (read-only,
   unless it is already mounted) and locates a kernel + initrd under its `/boot`
   (picking the newest `vmlinuz*` and a matching
   `initrd*`/`initramfs*`), then uses **`kexec`** (`kexec -l` then `kexec -e`) to jump
   directly into that kernel. The kernel command line comes from the installed
   system's own boot configuration, in this order: `/etc/kernel/cmdline`, the
   newest Boot Loader Spec entry in `/boot/loader/entries/`, the first `linux` line
   of `/boot/grub/grub.cfg` (or `grub2/`), then `GRUB_CMDLINE_LINUX[_DEFAULT]` from
   `/etc/default/grub`. `root=UUID=…` and `ro` are added if missing.

Limitations (honest):

- **Only Linux is kexec-capable.** Windows and macOS entries are listed but their BOOT
  button is disabled — they cannot be kexec'd and must be **chainloaded by firmware**
  (use the GRUB "Boot an installed operating system" submenu at startup — see
  [§3](#3-booting-ironkey)).
- A separate `/boot` partition is found via the installed system's `/etc/fstab` and
  mounted read-only. LVM volumes are activated automatically at boot; an
  encrypted root must be unlocked first (use the Terminal). Microcode isn't loaded separately; most distros include it in
  the initramfs. kexec is still best-effort; if it fails,
  chainload via GRUB instead.

### Password reset

Fill in **Username** and, optionally, a **New password** (leave the password blank to
*clear/blank* the password). Set the *Mounted volume* path above (mounting fills it
in). A read-only mount is remounted read-write just for the write (NTFS:
unmounted and remounted with ntfs-3g). If Windows was **hibernated or shut down
with Fast Startup**, ntfs-3g refuses to write: boot Windows, turn off Fast Startup
or hold Shift while choosing Shut down, then try again. Recover any
deleted files from this volume **first**.

**Windows (local accounts):**

1. Press **LIST WINDOWS ACCOUNTS**. IronKey finds the SAM hive under the mounted volume
   (tolerating case variants of `Windows/System32/config/SAM`) and runs `chntpw -l`,
   listing each account with its RID and an `(admin)` badge.
2. Press **CLEAR PW** next to an account to **blank** that account's password (scripted
   `chntpw -u <user>`: clear password → write hive). This clears the password; it does
   not set a new one.

**Linux (local accounts):**

1. Enter the username. Optionally enter a new password.
2. Press **RESET LINUX PW**:
   - With a new password: IronKey `chroot`s into the mounted root and pipes
     `user:password` to **`chpasswd`**, so the hash honours the target system's policy.
   - With the password left blank: IronKey edits `<mount>/etc/shadow` directly to blank
     the account's password field.

> Mount the volume with the Drives **MOUNT** button first (read-only; the reset
> remounts it read-write only while writing). For
> BitLocker-protected Windows volumes, unlock the drive first (see
> [§7](#7-mounting-encrypted-and-foreign-volumes)).

### File recovery / carving

Select the **source partition in the Drives panel first** (the panel shows
`Source: /dev/<sel>  →  Destination dir above`). The destination is the *Destination
directory* field. Then choose a tool:

- **DDRESCUE IMAGE** — `ddrescue` fault-tolerant block imaging of a failing device,
  writing `<device>.img` plus its mapfile into the destination. This is the tool to
  reach for first on failing/clicking drives: it images what it can and says how much
  couldn't be read. Every press starts a new image (`sdb-2.img`). To resume one that was
  interrupted, run `ddrescue /dev/sdb sdb.img sdb.img.map` in the Terminal, after checking
  that `/dev/sdb` is still the same disk.
- **PHOTOREC** — signature-based file carving (runs non-interactively, recovering every
  supported file type) into `photorec.1/` in the destination; later runs get the next number.
- **FOREMOST** — header/footer file carving into `foremost_<timestamp>/` in the destination.
- **TESTDISK SCAN** — searches the **whole disk** holding the selected volume for lost
  partitions and lists the files it finds, deleted ones included. It only reads the disk;
  the result is `testdisk.log` in the destination. To repair a partition table, run
  `testdisk` from a raw VT for the full interactive UI.

A progress overlay appears while a tool runs. Only `ddrescue` emits byte-accurate
progress; the carvers report indeterminate progress and close the overlay when they
finish (the final status line reports success or the error). For live progress and full
interactivity, run these tools from the Terminal / a raw VT.

> **Always carve to a different disk than the source.** Writing recovered files back
> onto the failing source can overwrite the very data you are trying to recover.

### Extract all files

Set **Mounted volume** to a mounted (ideally read-only) source and **Destination
directory** to a writable target, then press **EXTRACT ALL**. IronKey walks the source
with `walkdir` and copies **every regular file**, preserving the relative directory
layout, and reports the file/byte totals when done. This is a pure filesystem copy (no
external tools) — useful for pulling everything off a volume that still mounts but is flaky.

- **A file or folder that can't be read doesn't stop it.** Everything else is still copied,
  and `NOT-COPIED.txt` in the destination lists what is missing and why. What could be read
  of a damaged file is kept as `<name>.partial`.
- Symbolic links aren't recreated; they are listed in the same file.
- If the destination already holds an earlier extraction, the new one goes into
  `extract-2`, `extract-3` and so on, so two disks never get mixed.
- For a drive that is failing, press **DDRESCUE IMAGE** first and extract from the image:
  every extra read can make a dying drive worse.

---

## 11. Shutting Down and Rebooting

- **Shutdown:** `Ctrl+Q` → confirm. Runs `poweroff`.
- **Reboot:** `Ctrl+R` → confirm. Runs `reboot`.

Because the system is stateless, there is nothing to "save" — all in-RAM changes are
discarded. Make sure any **mounted target volumes are unmounted** and any
recovery/extract jobs have finished and been flushed (`sync`) before powering off, so
writes to those target disks complete.

---

## 12. Troubleshooting and FAQ

### The screen goes blank or garbled right after selecting "IronKey"

Use the **"IronKey (safe video — nomodeset)"** GRUB entry. Under `nomodeset` there is no
KMS driver, so the graphical interface falls back to the tty1 root shell (all CLI tools
work). The normal entry forces a
VGA text handoff (`gfxpayload=text`) and passes `video=efifb:on`, but some GPUs still
need `nomodeset`. If it still fails, try the **verbose/debug** entry to read the kernel
messages.

### Running IronKey in a virtual machine

Give the VM a **virtio-gpu** (QEMU `-vga virtio`), VMware SVGA or VirtualBox VMSVGA
adapter. QEMU's default std-VGA (`bochs-drm`) lacks the DRM PRIME support the bundled
wlroots needs, so on that adapter IronKey boots to the tty1 shell instead of the GUI.

### "No suitable video mode found" in GRUB

The GRUB config loads `all_video` and all partition/filesystem modules up front
specifically to avoid this. If you still hit it, your firmware's GOP is unusual — boot
the safe-video entry, which falls back to console text output.

### It won't boot at all / firmware ignores the USB

- If the firmware rejects the stick with Secure Boot on, look for a setting that allows the
  "Microsoft 3rd-party UEFI CA", or turn Secure Boot off.
- Confirm the USB is first in the boot order, or use the one-time boot menu.
- Re-flash: a truncated/corrupt write is common. Verify the ISO checksum before
  flashing (`sha256sum -c`).

### Kernel panic such as "unable to mount root" / "can't execute init"

This class of early-boot failure was the subject of a series of fixes in the build
pipeline; at a high level they ensured:

- The initramfs is built **with live-boot hooks and the right modules**
  (`overlay`, `squashfs`, `loop`, `usb_storage`, `uas`; `MODULES=most`). The build
  regenerates the initramfs inside a fully mounted chroot (`/proc`, `/sys`, `/dev`) so
  live-boot's hooks are actually present — an initrd built without them cannot find or
  overlay the squashfs and panics.
- The kernel (`linux-image-amd64`) and matching initrd are present and copied into the
  ISO, and GRUB boots with `boot=live components union=overlay`.
- `init` points at the real init path, `init=/usr/lib/systemd/systemd` (bookworm's
  usrmerge layout), rather than a missing `/sbin/init`.
- The **systemd binary is verified present** in the rootfs before packing the squashfs
  (the package set is installed in two stages — a minimal debootstrap, then a full
  chroot `apt-get` — to guarantee it).
- The Docker-based build avoids an interactive dpkg **conffile prompt** (the zsh
  `/etc/zsh/zshrc` conffile question) that would otherwise hit EOF on Docker's closed
  stdin and abort the image build, leaving a broken rootfs. This is handled with global
  `force-confold`/`force-confdef` dpkg settings and by copying custom `/etc` files only
  *after* apt finishes.

If you build your own ISO and hit a panic, rebuild with a clean `/tmp` and watch the
build output for the "systemd binary confirmed" and "Initramfs: …" success lines.

### A disk doesn't appear in the Drives panel

The panel skips virtual devices (`loop`, `ram`, `zram`, `dm-`, `sr`, `fd`). Decrypted
LUKS mappers appear under `/dev/mapper` (device-mapper), not as top-level drives — check
the mount in the status bar or `lsblk` in the terminal. Press `F5` to force a refresh.

### SMART shows nothing for my NVMe or USB drive

The GUI's SMART path uses an ATA passthrough ioctl that often doesn't work over USB
bridges or for NVMe. Use the terminal: `smart /dev/sdX` (`smartctl -a`) or
`nvme-smart /dev/nvmeXnY`.

### Missing driver / a device isn't recognized

The image includes broad hardware support (`MODULES=most`, Realtek firmware,
`non-free-firmware`). For exotic NICs/GPUs/storage controllers, check `dmesg` (aliased to
show USB/disk lines: `dmesg-usb`, `dmesg-disk`) and `lspci -v` / `lsusb` in the terminal.
Because the system is stateless you cannot permanently add firmware; rebuild the image
with the needed package if you need it regularly.

### NTFS won't mount

IronKey tries the in-kernel `ntfs3` driver first, then falls back to `ntfs-3g`. A
Windows volume left in a "fast startup"/hibernated or unclean state will refuse a
read-write mount. The GUI mounts read-only, which still works for browsing and recovery.

### I need a write-blocked (forensic) mount

The GUI **MOUNT** button mounts read-only. That is a software safeguard, so for strict
evidence integrity also use a hardware write blocker, or image
the device first with `ddrescue` (Recovery panel → **DDRESCUE IMAGE**) and work on the
copy. APFS is always read-only.

### CLONE, WIPE or FORMAT refuses to run

The volume (for CLONE, the destination) is mounted, or another disk operation is still
running. Press **UNMOUNT** first. The status bar gives the reason.

The stick IronKey is running from is always refused, and so is a disk that belongs to an
active LVM or RAID volume, or an unlocked encrypted volume. If you really want to
erase it, deactivate the volume in the Terminal first: `vgchange -an <vg>` for LVM, or
`mdadm --stop /dev/md<N>` for RAID.

---

## 13. Appendix: Pre-installed Tools

The authoritative list is `os/tools-manifest.toml`. Categories shipped on the image:

| Category | Tools |
|---|---|
| **Shells** | `zsh` (default), `bash` |
| **Rust-native CLIs** | `eza`, `bat`, `fd`, `rg` (ripgrep), `dust`, `hexyl`, `sd`, `procs`, `btm` (bottom), `xcp`, `ouch`, `starship` |
| **Partition editors** | `fdisk`, `gdisk`/`cgdisk`/`sgdisk`, `parted`, `gparted`, `sfdisk`, `cfdisk` |
| **Filesystems** | `e2fsprogs`, `dosfstools`, `exfatprogs`, `ntfs-3g`, `btrfs-progs`, `xfsprogs`, `f2fs-tools`, and the `mkfs.*`/`fsck.*` family |
| **Imaging / cloning** | `ddrescue` (gddrescue), `dcfldd`, `dc3dd`, `partclone`, `rsync`, `pv`, `safecopy` |
| **Diagnostics** | `smartmontools` (`smartctl`), `nvme-cli`, `hdparm`, `sdparm`, `lsscsi`, `lshw`, `hwinfo`, `sysstat` (`iostat`), `iotop`, `disktype`, `file` |
| **Encryption** | `cryptsetup` (LUKS, BitLocker), `dislocker`, `hashdeep`, `gnupg`, `age` |
| **Forensics / recovery** | `testdisk`, `photorec`, `foremost`, `scalpel`, `sleuthkit`, `extundelete`, `ext4magic`, `binwalk`, `hexedit`, `chntpw` |
| **Mounting** | `fuse3`, `bindfs`, `ntfs-3g` |
| **Boot / rescue** | `grub` (pc + efi), `efibootmgr`, `syslinux`, `os-prober`, `kexec-tools` |
| **System** | `htop`, `lsof`, `psmisc`, `strace`, `pciutils` (`lspci`), `usbutils` (`lsusb`) |
| **Editors / text** | `nano`, `vim`, `micro`, `jq`, `gawk` |

Notes on availability:

- `eza`, `starship`, `btm`, `dust`, `procs`, `ouch`, `xcp` are not packaged in Debian
  bookworm; the build fetches pinned upstream static binaries into `/usr/local/bin`
  **best-effort**. If a download failed at build time, the shell aliases guard with
  `command -v` and fall back to the coreutils equivalent, so nothing breaks.
- `apfs-fuse` is not in bookworm (needs building from source), `veracrypt` ships only as
  a vendor package, and `zfsutils-linux` (`zpool`/`zfs`) is best-effort userland only —
  the stock kernel ships no ZFS module, so pools cannot actually be imported.

---

*IronKey is licensed under the GNU Affero General Public License v3.0 or later
(AGPL-3.0-or-later). See `LICENSE`.*
