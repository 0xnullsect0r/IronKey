#!/usr/bin/env bash
# IronKey — Build & Flash Utility
#
# Builds IronKey from source and writes the ISO directly to a USB drive.
#
# Usage:
#   sudo ./write-usb.sh --drive /dev/sdX [options]
#
# Options:
#   --drive  <dev>    Target block device (required), e.g. /dev/sdb
#   --skip-build      Skip the build step and use an existing ISO
#   --iso    <file>   ISO to flash when --skip-build is used
#                     (default: latest ironkey-*.iso in CWD)
#   --qemu            Boot the built ISO in QEMU instead of flashing to USB
#                     (requires qemu-system-x86_64 and KVM)
#   --allow-internal  Permit writing to a non-removable (fixed/internal) disk.
#                     Required to override the removable-media safety check.
#                     Does NOT override the mounted/system-disk refusal.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"

# ── Colour helpers ────────────────────────────────────────────────────────────
CYAN='\033[0;36m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
RED='\033[0;31m'
BOLD='\033[1m'
RESET='\033[0m'

info()  { echo -e "${CYAN}▶  $*${RESET}"; }
ok()    { echo -e "${GREEN}✔  $*${RESET}"; }
warn()  { echo -e "${YELLOW}⚠  $*${RESET}"; }
err()   { echo -e "${RED}✗  $*${RESET}" >&2; exit 1; }
header(){ echo -e "\n${BOLD}$*${RESET}"; }
rule()  { echo -e "${BOLD}$(printf '═%.0s' {1..60})${RESET}"; }

# ── Safety helpers ──────────────────────────────────────────────────────────────

# Validate that the ISO exists, is non-empty, and (if a sibling .sha256 is
# present) matches its recorded checksum. Aborts on any failure.
verify_iso() {
  local iso="$1"
  [[ -n "$iso" ]]  || err "No ISO path given to verify."
  [[ -f "$iso" ]]  || err "ISO not found: $iso"
  [[ -s "$iso" ]]  || err "ISO is empty (zero bytes): $iso"

  local sha_file="${iso}.sha256"
  if [[ -f "$sha_file" ]]; then
    if ! command -v sha256sum >/dev/null 2>&1; then
      warn "Found ${sha_file} but 'sha256sum' is not installed — skipping checksum verification."
      return 0
    fi
    local expected actual
    expected="$(awk 'NR==1{print $1}' "$sha_file")"
    [[ -n "$expected" ]] || err "Checksum file is empty or malformed: $sha_file"
    info "Verifying ISO checksum against ${sha_file##*/}…"
    actual="$(sha256sum "$iso" | awk '{print $1}')"
    if [[ "$actual" != "$expected" ]]; then
      err "Checksum MISMATCH for $iso
  expected: $expected
  actual:   $actual
The ISO is corrupt or has been tampered with. Refusing to flash."
    fi
    ok "Checksum verified ($expected)."
  else
    warn "No ${iso##*/}.sha256 alongside the ISO — skipping checksum verification."
  fi
}

# Print the whole-disk kernel name that backs a given block device path.
# e.g. /dev/sdb -> sdb ; /dev/sdb1 -> sdb
parent_disk_of() {
  local dev="$1" kname pkname
  kname="$(lsblk -dno KNAME "$dev" 2>/dev/null || true)"
  pkname="$(lsblk -dno PKNAME "$dev" 2>/dev/null || true)"
  if [[ -n "$pkname" ]]; then
    printf '%s\n' "$pkname"
  else
    printf '%s\n' "$kname"
  fi
}

# Print (one per line) the whole-disk kernel names that physically back the
# running system's critical mountpoints (/, /boot, /boot/efi). Uses lsblk's
# reverse dependency tree so that LVM / LUKS / RAID stacks resolve down to the
# underlying physical disks.
system_disks() {
  local mp src
  for mp in / /boot /boot/efi; do
    src="$(findmnt -no SOURCE --target "$mp" 2>/dev/null || true)"
    [[ -n "$src" ]] || continue
    # Strip any btrfs/subvolume suffix, e.g. /dev/nvme0n1p2[/@] -> /dev/nvme0n1p2
    src="${src%%[*}"
    [[ -n "$src" ]] || continue
    # -r (raw) avoids tree-drawing characters (└─) being glued onto the name.
    lsblk -s -nro NAME,TYPE "$src" 2>/dev/null | awk '$2=="disk"{print $1}' || true
  done
}

# Refuse unsafe targets. Aborts (via err) if the target is the system disk,
# has mounted partitions, or is a non-removable disk without --allow-internal.
assert_safe_target() {
  local drive="$1" target_disk
  command -v lsblk   >/dev/null 2>&1 || err "'lsblk' is required for safety checks but was not found."
  command -v findmnt >/dev/null 2>&1 || err "'findmnt' is required for safety checks but was not found."

  target_disk="$(parent_disk_of "$drive")"
  [[ -n "$target_disk" ]] || err "Could not resolve the backing disk for $drive."
  info "Target whole-disk: /dev/${target_disk}"

  # (1) Refuse the running system's disk (root/boot and anything under them).
  local sysdisk
  while IFS= read -r sysdisk; do
    [[ -n "$sysdisk" ]] || continue
    if [[ "$sysdisk" == "$target_disk" ]]; then
      err "REFUSING: /dev/${target_disk} is (or backs) the running system's root/boot disk.
Flashing it would destroy the OS you are running from."
    fi
  done < <(system_disks)

  # (1b) Refuse any disk that currently has a mounted partition / active swap.
  # Capture into a variable (do NOT use an early-exit awk in a pipeline: under
  # `set -o pipefail` that would SIGPIPE lsblk and misreport the result).
  # Prefer the MOUNTPOINTS (plural) column so btrfs/multi-mount disks are seen;
  # fall back to MOUNTPOINT on older util-linux.
  local mounts
  mounts="$(lsblk -nro MOUNTPOINTS "$drive" 2>/dev/null || lsblk -nro MOUNTPOINT "$drive" 2>/dev/null || true)"
  mounts="$(printf '%s\n' "$mounts" | awk 'NF{print}')"
  if [[ -n "$mounts" ]]; then
    echo "" >&2
    lsblk -o NAME,SIZE,TYPE,MOUNTPOINTS "$drive" >&2 2>/dev/null \
      || lsblk -o NAME,SIZE,TYPE,MOUNTPOINT "$drive" >&2 2>/dev/null || true
    echo "" >&2
    err "REFUSING: /dev/${target_disk} has mounted partitions or active swap (see above).
Unmount everything on it first, or pick a different device."
  fi

  # (2) Encourage removable media; refuse fixed/internal disks without override.
  local removable_file="/sys/block/${target_disk}/removable" removable="0"
  if [[ -r "$removable_file" ]]; then
    removable="$(cat "$removable_file" 2>/dev/null || echo 0)"
  fi
  if [[ "$removable" == "1" ]]; then
    ok "/dev/${target_disk} reports as removable media."
  else
    warn "/dev/${target_disk} does NOT report as removable media — it looks like a fixed/internal disk."
    if [[ "$ALLOW_INTERNAL" == true ]]; then
      warn "Proceeding anyway because --allow-internal was given. BE ABSOLUTELY SURE."
    else
      err "REFUSING: /dev/${target_disk} is not removable.
If you are certain this is the correct target, re-run with --allow-internal.
Prefer a USB stick or SD card — flashing the wrong internal disk is unrecoverable."
    fi
  fi
}

# ── Usage ─────────────────────────────────────────────────────────────────────
usage() {
  cat <<EOF
${BOLD}IronKey — Build & Flash Utility${RESET}

  Builds IronKey from source and writes it directly to a USB drive.

${BOLD}Usage:${RESET}
  sudo ./write-usb.sh --drive /dev/sdX [options]

${BOLD}Options:${RESET}
  --drive  <dev>    Target block device (required), e.g. /dev/sdb
  --skip-build      Skip the build step and flash an existing ISO
  --iso    <file>   ISO to flash when using --skip-build
                    (default: latest ironkey-*.iso in current directory)
  --qemu            Boot the built ISO in QEMU instead of flashing to USB
                    Requires: qemu-system-x86_64 and /dev/kvm access
  --allow-internal  Permit a non-removable (fixed/internal) disk target.
                    By default IronKey refuses to flash anything that is not
                    a removable device. This flag does NOT bypass the refusal
                    to write to a mounted disk or the running system's disk.
  --yes             Skip the typed confirmation prompt (for automation)
  --help            Show this help message

${BOLD}Examples:${RESET}
  # Build from source and write to /dev/sdb
  sudo ./write-usb.sh --drive /dev/sdb

  # Test the ISO in QEMU before flashing
  sudo ./write-usb.sh --qemu

  # Skip build, flash an existing ISO
  sudo ./write-usb.sh --drive /dev/sdb --skip-build
  sudo ./write-usb.sh --drive /dev/sdb --skip-build --iso ironkey-v1.0.0.iso

  # Non-interactive (for scripting)
  sudo ./write-usb.sh --drive /dev/sdb --yes
EOF
}

# ── Parse arguments ───────────────────────────────────────────────────────────
DRIVE=""
ISO=""
SKIP_BUILD=false
YES=false
QEMU=false
ALLOW_INTERNAL=false

while [[ $# -gt 0 ]]; do
  case "$1" in
    --drive)
      DRIVE="${2:-}"; [[ -z "$DRIVE" ]] && err "--drive requires a device path"
      shift 2 ;;
    --iso)
      ISO="${2:-}"; [[ -z "$ISO" ]] && err "--iso requires a file path"
      shift 2 ;;
    --skip-build)
      SKIP_BUILD=true; shift ;;
    --qemu)
      QEMU=true; shift ;;
    --allow-internal)
      ALLOW_INTERNAL=true; shift ;;
    --yes|-y)
      YES=true; shift ;;
    --help|-h)
      usage; exit 0 ;;
    *)
      err "Unknown option: $1  (use --help for usage)" ;;
  esac
done

# ── Root check ────────────────────────────────────────────────────────────────
[[ $EUID -eq 0 ]] || err "Must be run as root.  Try: sudo $0 $*"

# ── Validate --drive (not required when --qemu is set) ────────────────────────
if [[ "$QEMU" == false ]]; then
  [[ -z "$DRIVE" ]] && err "--drive is required (or use --qemu to test in a VM). Use --help for usage."
  [[ -e "$DRIVE" ]] || err "Device not found: $DRIVE"
  [[ -b "$DRIVE" ]] || err "$DRIVE is not a block device."
  if [[ "$DRIVE" =~ [0-9]$ ]]; then
    err "$DRIVE looks like a partition. Supply the whole disk (e.g. ${DRIVE%%[0-9]*})."
  fi
fi

# ── Banner ────────────────────────────────────────────────────────────────────
echo ""
rule
echo -e "${BOLD}  ⚿  IronKey — Build & Flash Utility${RESET}"
rule

# ══════════════════════════════════════════════════════════════════════════════
# PHASE 1 — BUILD
# ══════════════════════════════════════════════════════════════════════════════
if [[ "$SKIP_BUILD" == false ]]; then
  header "Phase 1/2 — Building IronKey ISO"
  echo ""

  # Derive a versioned ISO name from git describe, fall back to timestamp
  VERSION=$(git -C "$SCRIPT_DIR" describe --tags --always 2>/dev/null || date +%Y%m%d)
  ISO="${SCRIPT_DIR}/ironkey-${VERSION}.iso"

  info "Version : $VERSION"
  info "Output  : $ISO"
  info "Build script: os/build.sh"
  echo ""

  # Check system build deps
  for dep in debootstrap mksquashfs grub-mkrescue; do
    command -v "$dep" >/dev/null || err \
      "$dep not found. Install build deps first:
  sudo apt-get install -y debootstrap squashfs-tools grub-pc-bin grub-efi-amd64-bin xorriso mtools"
  done

  # Check Rust / build the binary as the invoking user then hand it off
  REAL_USER="${SUDO_USER:-$(whoami)}"
  REAL_HOME=$(getent passwd "$REAL_USER" | cut -d: -f6)
  CARGO_BIN="${REAL_HOME}/.cargo/bin/cargo"
  [[ -x "$CARGO_BIN" ]] || command -v cargo &>/dev/null || \
    err "Rust/cargo not found. Install via: curl https://sh.rustup.rs -sSf | sh"

  CARGO="${CARGO_BIN}"
  command -v cargo &>/dev/null && CARGO="cargo"

  info "Compiling IronKey binary (this may take a few minutes)…"
  sudo -u "$REAL_USER" "$CARGO" build \
    --manifest-path "$SCRIPT_DIR/Cargo.toml" \
    -p ironkey-app \
    --release

  PREBUILT="$SCRIPT_DIR/target/release/ironkey"
  [[ -f "$PREBUILT" ]] || err "Binary not found at $PREBUILT — cargo build may have failed."
  ok "Binary compiled: $(du -sh "$PREBUILT" | cut -f1)"

  info "Running os/build.sh…"
  IRONKEY_PREBUILT="$PREBUILT" bash "$SCRIPT_DIR/os/build.sh" "$ISO"

  [[ -f "$ISO" ]] || err "os/build.sh completed but ISO not found at $ISO"
  ok "ISO built: $ISO ($(du -sh "$ISO" | cut -f1))"

else
  # ── --skip-build: resolve an existing ISO ───────────────────────────────────
  header "Phase 1/2 — Skipping build (--skip-build)"
  echo ""

  if [[ -z "$ISO" ]]; then
    ISO=$(ls -t "$SCRIPT_DIR"/ironkey-*.iso 2>/dev/null | head -1 || true)
    [[ -z "$ISO" ]] && ISO=$(ls -t "$SCRIPT_DIR"/*.iso 2>/dev/null | head -1 || true)
    [[ -z "$ISO" ]] && err "No .iso found. Build first or use --iso <file>."
    info "Auto-detected ISO: $ISO"
  fi

  [[ -f "$ISO" ]] || err "ISO not found: $ISO"
  ok "Using ISO: $ISO ($(du -sh "$ISO" | cut -f1))"
fi

# ══════════════════════════════════════════════════════════════════════════════
# PHASE 2 — QEMU TEST or FLASH
# ══════════════════════════════════════════════════════════════════════════════

if [[ "$QEMU" == true ]]; then
  # ── Boot in QEMU ─────────────────────────────────────────────────────────────
  header "Phase 2/2 — Booting in QEMU"
  echo ""

  command -v qemu-system-x86_64 >/dev/null || \
    err "qemu-system-x86_64 not found. Install with: sudo apt install qemu-system-x86  (or pacman -S qemu-system-x86)"

  verify_iso "$ISO"
  ok "ISO: $ISO ($(du -sh "$ISO" | cut -f1))"
  echo ""

  KVM_FLAG=""
  if [[ -r /dev/kvm ]]; then
    KVM_FLAG="-enable-kvm -cpu host"
    info "KVM acceleration enabled."
  else
    warn "/dev/kvm not readable — QEMU will run without KVM (slow)."
  fi

  # UEFI: use OVMF if available (matches how most real machines boot)
  BIOS_FLAG=""
  for OVMF_PATH in \
      /usr/share/ovmf/OVMF.fd \
      /usr/share/edk2/x64/OVMF.fd \
      /usr/share/edk2-ovmf/x64/OVMF_CODE.fd \
      /usr/share/OVMF/OVMF_CODE.fd; do
    if [[ -f "$OVMF_PATH" ]]; then
      BIOS_FLAG="-bios $OVMF_PATH"
      info "UEFI firmware: $OVMF_PATH"
      break
    fi
  done
  if [[ -z "$BIOS_FLAG" ]]; then
    warn "OVMF not found — booting in legacy BIOS mode."
    warn "Install with: sudo apt install ovmf  (or pacman -S edk2-ovmf)"
  fi

  info "Starting QEMU — kernel console output will appear here in the terminal."
  info "Close the QEMU window or press Ctrl-C in this terminal to stop."
  echo ""

  # Run as the real user so the QEMU window appears on their display
  REAL_USER="${SUDO_USER:-$(whoami)}"
  REAL_DISPLAY=$(su -s /bin/sh "$REAL_USER" -c 'echo $DISPLAY' 2>/dev/null || echo ":0")
  REAL_XAUTH=$(su -s /bin/sh "$REAL_USER" -c 'echo $XAUTHORITY' 2>/dev/null || echo "")

  # -serial stdio:       kernel console output (console=tty0) appears in this terminal
  # -machine q35:        modern chipset; better PCIe / IOMMU compatibility
  # -device virtio-gpu:  DRM-capable GPU so cage/Wayland can open a KMS device
  # -usb + usb-tablet:   relative pointer tracking so mouse isn't grabbed
  # KVM_FLAG and BIOS_FLAG intentionally expand into multiple arguments.
  # shellcheck disable=SC2086
  env DISPLAY="$REAL_DISPLAY" XAUTHORITY="$REAL_XAUTH" \
    sudo -u "$REAL_USER" \
    qemu-system-x86_64 \
      $KVM_FLAG \
      $BIOS_FLAG \
      -machine type=q35 \
      -m 2G \
      -smp 2 \
      -cdrom "$ISO" \
      -boot d \
      -device virtio-gpu \
      -serial stdio \
      -usb -device usb-tablet \
      -no-reboot

  exit 0
fi

# ── FLASH ─────────────────────────────────────────────────────────────────────
header "Phase 2/2 — Flashing to USB"
echo ""

# ── Validate the ISO (exists, non-empty, checksum) before touching any disk ───
verify_iso "$ISO"

ISO_SIZE=$(du -sh "$ISO" | cut -f1)
info "ISO   : $ISO ($ISO_SIZE)"
info "Drive : $DRIVE"
echo ""

# ── Show target device model / size ───────────────────────────────────────────
echo "Target device:"
echo ""
lsblk -o NAME,SIZE,TYPE,TRAN,VENDOR,MODEL,MOUNTPOINT "$DRIVE" 2>/dev/null \
  || lsblk -o NAME,SIZE,TYPE,VENDOR,MODEL,MOUNTPOINT "$DRIVE" 2>/dev/null \
  || lsblk "$DRIVE" 2>/dev/null || true
echo ""

# ── Refuse system/mounted/internal disks ──────────────────────────────────────
assert_safe_target "$DRIVE"
echo ""

warn "ALL DATA ON ${DRIVE} WILL BE PERMANENTLY ERASED."
echo ""

# ── Confirmation ──────────────────────────────────────────────────────────────
if [[ "$YES" == false ]]; then
  # Never block forever on a non-interactive invocation; require --yes instead.
  [[ -t 0 ]] || err "No terminal to read confirmation from. Re-run with --yes for non-interactive use."
  DRIVE_SHORT="${DRIVE##*/}"
  echo -e "${YELLOW}To confirm, type the drive name ${BOLD}${DRIVE_SHORT}${RESET}${YELLOW} and press Enter:${RESET}"
  read -r CONFIRM
  [[ "$CONFIRM" == "$DRIVE_SHORT" ]] || err "Confirmation did not match. Aborting."
  echo ""
else
  info "--yes given: skipping typed confirmation."
fi

# ── Unmount all partitions ────────────────────────────────────────────────────
info "Unmounting any mounted partitions on ${DRIVE}…"
while IFS= read -r PART; do
  if mount | grep -q "^${PART} "; then
    info "  Unmounting ${PART}…"
    umount "$PART" 2>/dev/null || warn "  Could not unmount ${PART} — continuing anyway"
  fi
done < <(lsblk -lno NAME "$DRIVE" | awk "NR>1{print \"/dev/\" \$1}")

# ── Write ─────────────────────────────────────────────────────────────────────
echo ""
info "Writing $ISO to $DRIVE…"
echo ""

dd \
  if="$ISO" \
  of="$DRIVE" \
  bs=4M \
  status=progress \
  conv=fsync

echo ""
info "Syncing…"
sync

# ── Done ──────────────────────────────────────────────────────────────────────
echo ""
rule
ok "IronKey has been written to $DRIVE."
rule
echo ""
echo -e "  ${CYAN}Remove the drive safely, then boot your target machine from it.${RESET}"
echo -e "  ${CYAN}In BIOS/UEFI: set USB as first boot device and disable Secure Boot.${RESET}"
echo ""
