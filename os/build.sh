#!/usr/bin/env bash
# IronKey OS Build Script
# Builds a minimal bootable USB image containing the IronKey application.
#
# Requirements (Debian/Ubuntu host):
#   debootstrap squashfs-tools grub-pc-bin grub-efi-amd64-bin xorriso mtools dosfstools
#   Root privileges · Rust toolchain · 4 GB free in /tmp
#
# On non-Debian hosts (Arch, CachyOS, Fedora, etc.) the script automatically
# re-executes itself inside a debian:bookworm Docker container.
# Docker must be installed: https://docs.docker.com/engine/install/
#
# Usage:
#   sudo bash os/build.sh [output.iso]

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(dirname "$SCRIPT_DIR")"
OUTPUT="${1:-ironkey.iso}"
# Resolve OUTPUT to an absolute path so it's reachable from inside Docker too
[[ "$OUTPUT" = /* ]] || OUTPUT="$(pwd)/$OUTPUT"
# A TMPDIR from the caller's shell doesn't exist inside the chroot, where package
# scripts would then fail to create temporary files.
unset TMPDIR
BUILD_DIR="/tmp/ironkey-build-$$"
ROOTFS_DIR="${BUILD_DIR}/rootfs"
ISO_DIR="${BUILD_DIR}/iso"

# ── Colour output ────────────────────────────────────────────────────────────
CYAN='\033[0;36m'; GREEN='\033[0;32m'; RED='\033[0;31m'; RESET='\033[0m'
info()  { echo -e "${CYAN}▶ $*${RESET}"; }
ok()    { echo -e "${GREEN}✔ $*${RESET}"; }
err()   { echo -e "${RED}✗ $*${RESET}" >&2; exit 1; }

# ── Docker fallback for non-Debian/Ubuntu hosts (e.g. Arch, CachyOS) ─────────
# debootstrap requires Debian-style architecture scripts and keyrings.
# If we're not on a Debian-based host, re-exec inside debian:bookworm via Docker.
_is_debian_based() {
    grep -qiE 'debian|ubuntu' /etc/os-release 2>/dev/null
}

# The app must link against the live image's glibc (Debian bookworm). Built on a
# newer host it would not start on the ISO, so compile it in a bookworm
# container whenever Docker is there, as release.yml does.
if [[ -z "${IRONKEY_PREBUILT:-}" && -z "${IRONKEY_DOCKER_INNER:-}" ]] && command -v docker >/dev/null; then
    info "Compiling the app inside rust:1-bookworm…"
    mkdir -p "$REPO_ROOT/.cargo-bookworm" "$REPO_ROOT/target-bookworm"
    docker run --rm \
        -e CARGO_HOME=/src/.cargo-bookworm -e CARGO_TARGET_DIR=/src/target-bookworm \
        -e RUSTUP_TOOLCHAIN=stable \
        -v "${REPO_ROOT}:/src" -w /src rust:1-bookworm \
        /usr/local/cargo/bin/cargo build -p ironkey-app --release --locked
    if [[ -n "${SUDO_UID:-}" ]]; then
        chown -R "$SUDO_UID:${SUDO_GID:-$SUDO_UID}" "$REPO_ROOT/.cargo-bookworm" "$REPO_ROOT/target-bookworm"
    fi
    IRONKEY_PREBUILT="$REPO_ROOT/target-bookworm/release/ironkey"
fi

if ! _is_debian_based && [[ -z "${IRONKEY_DOCKER_INNER:-}" ]]; then
    command -v docker >/dev/null || err \
        "Not a Debian/Ubuntu host and 'docker' was not found.
  Install Docker: https://docs.docker.com/engine/install/
  Or run on a Debian/Ubuntu machine."

    info "Non-Debian host — running build inside debian:bookworm container…"

    # Build dependencies to install inside the container
    BUILD_DEPS="debootstrap squashfs-tools grub-pc-bin grub-efi-amd64-bin xorriso mtools dosfstools"

    docker run --rm --privileged \
        -v "${REPO_ROOT}:${REPO_ROOT}" \
        -e "IRONKEY_DOCKER_INNER=1" \
        ${IRONKEY_PREBUILT:+-e "IRONKEY_PREBUILT=${IRONKEY_PREBUILT}"} \
        debian:bookworm \
        bash -c "apt-get update -qq && \
                 apt-get install -y --no-install-recommends ${BUILD_DEPS} >/dev/null 2>&1 && \
                 bash '${SCRIPT_DIR}/build.sh' '${OUTPUT}'"
    exit $?
fi

# ── Sanity checks ────────────────────────────────────────────────────────────
[[ $EUID -eq 0 ]] || err "Must be run as root"
command -v debootstrap  >/dev/null || err "debootstrap not found (apt install debootstrap)"
command -v mksquashfs   >/dev/null || err "mksquashfs not found (apt install squashfs-tools)"
command -v mkfs.vfat    >/dev/null || err "mkfs.vfat not found (apt install dosfstools)"
command -v grub-mkrescue>/dev/null || err "grub-mkrescue not found (apt install grub-pc-bin grub-efi-amd64-bin)"
if [[ -z "${IRONKEY_PREBUILT:-}" ]]; then
    command -v cargo >/dev/null || err "cargo not found (install Rust via rustup)"
fi

mkdir -p "$BUILD_DIR" "$ROOTFS_DIR" "$ISO_DIR"

# ── Step 1: Build IronKey binary ─────────────────────────────────────────────
info "Building IronKey application binary…"
cd "$REPO_ROOT"
if [[ -n "${IRONKEY_PREBUILT:-}" ]]; then
    # CI: binary was compiled as the non-root runner user and passed in via env.
    IRONKEY_BIN="$IRONKEY_PREBUILT"
    ok "Using pre-built binary: $IRONKEY_BIN"
else
    cargo build -p ironkey-app --release
    IRONKEY_BIN="$REPO_ROOT/target/release/ironkey"
fi
[[ -f "$IRONKEY_BIN" ]] || err "Build failed: binary not found at $IRONKEY_BIN"
# Refuse a binary the image cannot run, instead of shipping a dead GUI.
IMAGE_GLIBC=2.36
NEEDS_GLIBC="$(grep -aoE 'GLIBC_2\.[0-9]+' "$IRONKEY_BIN" | sed 's/GLIBC_//' | sort -uV | tail -1)"
if [[ -n "$NEEDS_GLIBC" && "$(printf '%s\n' "$NEEDS_GLIBC" "$IMAGE_GLIBC" | sort -V | tail -1)" != "$IMAGE_GLIBC" ]]; then
    err "$IRONKEY_BIN needs glibc $NEEDS_GLIBC, but the image (Debian bookworm) has $IMAGE_GLIBC.
  Install Docker so the app is compiled in a bookworm container, or build it on Debian 12."
fi
ok "Binary: $IRONKEY_BIN ($(du -sh "$IRONKEY_BIN" | cut -f1), glibc ${NEEDS_GLIBC:-?})"

# ── Step 2: Bootstrap minimal Debian rootfs ──────────────────────────────────
# Keep --include to the absolute minimum needed for debootstrap's second stage
# to succeed. Complex packages (cage, Wayland libs, firmware) are installed
# separately inside a full chroot in Step 3a, where /proc and /sys are mounted
# and apt-get can properly run all post-install scripts.
info "Bootstrapping minimal Debian rootfs (this may take a few minutes)…"
debootstrap \
    --arch=amd64 \
    --variant=minbase \
    --components=main,non-free-firmware \
    --include=systemd,systemd-sysv,dbus,bash,udev,kmod,linux-image-amd64,initramfs-tools,live-boot,live-boot-initramfs-tools,live-config \
    bookworm \
    "$ROOTFS_DIR" \
    http://deb.debian.org/debian

ok "Debootstrap complete"

# ── Force dpkg non-interactive mode in chroot (must happen before ANY dpkg) ──
# /etc/zsh/zshrc is a conffile owned by zsh-common. If it already exists on
# disk when zsh-common is configured, dpkg asks an interactive question. Since
# Docker has no stdin TTY, dpkg reads EOF and aborts. We prevent this globally
# by writing a dpkg config file that forces non-interactive behaviour for ALL
# dpkg invocations inside this chroot — dpkg --configure -a, apt-get install,
# and any maintainer script that calls dpkg internally.
mkdir -p "$ROOTFS_DIR/etc/dpkg/dpkg.cfg.d"
cat > "$ROOTFS_DIR/etc/dpkg/dpkg.cfg.d/99-noninteractive" <<'EOF'
force-confold
force-confdef
EOF
# Also tell apt not to allocate a PTY for dpkg (suppresses more interactive prompts).
mkdir -p "$ROOTFS_DIR/etc/apt/apt.conf.d"
cat > "$ROOTFS_DIR/etc/apt/apt.conf.d/99-noninteractive" <<'EOF'
Dpkg::Use-Pty "false";
EOF

# ── Step 3: Pre-chroot config ────────────────────────────────────────────────
# Write files that must exist BEFORE the chroot apt-get runs.
# IMPORTANT: Do NOT copy /etc/zsh/* or any other file that dpkg owns as a
# conffile here — if the file already exists when the package is installed,
# dpkg asks an interactive "keep/replace?" question. Since Docker's stdin is
# closed, that question hits EOF and aborts the build. We copy all custom
# etc/ files in Step 3b, AFTER apt-get finishes.

install -Dm755 "$IRONKEY_BIN" "$ROOTFS_DIR/usr/bin/ironkey"

# Basic system identity (not owned as conffiles by any package we install).
echo "ironkey" > "$ROOTFS_DIR/etc/hostname"

# Minimal fstab — live-boot manages root overlayfs; no extra tmpfs entries.
cat > "$ROOTFS_DIR/etc/fstab" <<'EOF'
proc    /proc   proc    defaults    0 0
EOF

# Empty machine-id so systemd generates a transient one on each boot.
> "$ROOTFS_DIR/etc/machine-id"

# Temporary resolv.conf for chroot apt-get calls.
echo "nameserver 1.1.1.1" > "$ROOTFS_DIR/etc/resolv.conf"

# Initramfs-tools config — must exist BEFORE apt-get runs because installing
# packages triggers update-initramfs, which reads these files.
mkdir -p "$ROOTFS_DIR/etc/initramfs-tools"
cat > "$ROOTFS_DIR/etc/initramfs-tools/modules" <<'EOF'
overlay
squashfs
loop
usb_storage
uas
EOF
# gzip: universally supported; most: include all likely-needed drivers.
grep -q '^COMPRESS=' "$ROOTFS_DIR/etc/initramfs-tools/initramfs.conf" 2>/dev/null \
    && sed -i 's/^COMPRESS=.*/COMPRESS=gzip/' "$ROOTFS_DIR/etc/initramfs-tools/initramfs.conf" \
    || echo "COMPRESS=gzip" >> "$ROOTFS_DIR/etc/initramfs-tools/initramfs.conf"
grep -q '^MODULES=' "$ROOTFS_DIR/etc/initramfs-tools/initramfs.conf" 2>/dev/null \
    && sed -i 's/^MODULES=.*/MODULES=most/' "$ROOTFS_DIR/etc/initramfs-tools/initramfs.conf" \
    || echo "MODULES=most" >> "$ROOTFS_DIR/etc/initramfs-tools/initramfs.conf"

# ── Step 3a: Full chroot package configuration ───────────────────────────────
# debootstrap's second stage runs post-install scripts under a policy-rc.d that
# blocks daemon starts, and WITHOUT a proper /proc or /sys. This means:
#   • systemd's post-install may not fully complete
#   • packages that need /proc during configuration are silently skipped
# We now mount proc/sys/dev, run dpkg --configure -a to finish any partial
# configurations, then apt-get install the UI + full forensic/recovery toolset
# that needs a working chroot environment.
info "Configuring packages inside chroot…"

_chroot_cleanup() {
    for _mnt in dev/pts dev/shm dev sys proc; do
        mountpoint -q "$ROOTFS_DIR/$_mnt" 2>/dev/null && \
            umount -lf "$ROOTFS_DIR/$_mnt" 2>/dev/null || true
    done
}
trap _chroot_cleanup EXIT

mount -t proc  proc     "$ROOTFS_DIR/proc"
mount -t sysfs sysfs    "$ROOTFS_DIR/sys"
mount --bind   /dev     "$ROOTFS_DIR/dev"
mount --bind   /dev/pts "$ROOTFS_DIR/dev/pts"
mount -t tmpfs tmpfs    "$ROOTFS_DIR/dev/shm"

# Finish configuring any packages that debootstrap left in a partial state.
# --force-confold/--force-confdef: belt-and-suspenders even though
# /etc/dpkg/dpkg.cfg.d/99-noninteractive already sets these globally.
chroot "$ROOTFS_DIR" env DEBIAN_FRONTEND=noninteractive \
    dpkg --force-confold --force-confdef --configure -a

# Install the full IronKey toolset now that the chroot is fully functional.
#
# This is the complete forensic/recovery toolset advertised in
# os/tools-manifest.toml and os/docs/tools.md. Every package name below was
# verified to exist in Debian bookworm (main / non-free-firmware). Tools that
# are NOT packaged in bookworm are handled separately and documented:
#   • eza, starship, procs, bottom(btm), xcp, ouch, du-dust(dust)
#       → not in bookworm; fetched as prebuilt static binaries in Step 3a-ter.
#   • apfs-fuse  → not packaged in bookworm (needs building from source).
#   • veracrypt  → not in Debian (licensing); ships only as a vendor .deb.
#   • dd_rescue  → Kurt Garloff's dd_rescue is not in bookworm; GNU ddrescue
#                  (gddrescue) covers the error-tolerant cloning use case.
#   • zfsutils-linux → in contrib + needs an out-of-tree kernel module; the
#                  userland CLIs are installed best-effort in Step 3a-bis.
#
# Package groups (one atomic install; --no-install-recommends keeps it lean):
#   base UI     : cage (Wayland kiosk), zsh, dbus-user-session, firmware-realtek
#   rust (apt)  : bat fd-find ripgrep hexyl sd age   (the ones bookworm ships)
#   partitioning: gdisk parted gparted  (fdisk/sfdisk/cfdisk come from util-linux)
#   fs tooling  : e2fsprogs dosfstools exfatprogs ntfs-3g btrfs-progs xfsprogs f2fs-tools
#   imaging     : gddrescue dcfldd partclone rsync pv
#   diagnostics : lsscsi lshw hwinfo smartmontools nvme-cli hdparm sdparm
#                 sysstat iotop disktype file
#   encryption  : cryptsetup dislocker hashdeep gnupg
#   volumes     : lvm2 (LVM logical volumes), mdadm (software RAID)
#   forensics   : testdisk extundelete ext4magic foremost scalpel safecopy
#                 dc3dd sleuthkit binwalk binutils hexedit
#   mounting    : fuse3 bindfs  (ntfs-3g above; ntfs3 is in-kernel)
#   bootloaders : grub-common grub2-common grub-pc-bin grub-efi-amd64-bin
#                 efibootmgr syslinux os-prober
#   new features: chntpw (reset Windows passwords), kexec-tools (boot installed
#                 OS without reboot), os-prober (detect installed OSes)
#   graphics    : Mesa (llvmpipe/lavapipe + HW drivers), EGL/GBM/Vulkan loaders,
#                 Wayland/xkb client libs, a font, GPU firmware. Without these
#                 cage/wlroots cannot create a renderer ("Failed to open any DRM
#                 device") and the kiosk UI never appears.
#   system      : htop lsof psmisc strace pciutils usbutils
#   text/editors: jq gawk nano vim micro
#   fetch deps  : curl ca-certificates xz-utils unzip (for Step 3a-ter)
#
# --force-confold: if a package conffile already exists on disk (from a prior
#   build or from another package), keep the installed version without prompting.
#   Prevents "end of file on stdin at conffile prompt" aborts in Docker.
chroot "$ROOTFS_DIR" env DEBIAN_FRONTEND=noninteractive \
    apt-get install -y --no-install-recommends \
        -o Dpkg::Options::="--force-confold" \
        -o Dpkg::Options::="--force-confdef" \
        cage xwayland zsh dbus-user-session firmware-realtek sudo procps \
        libgl1-mesa-dri libegl1 libegl-mesa0 libgles2 libgbm1 mesa-vulkan-drivers libvulkan1 \
        libxkbcommon0 xkb-data libwayland-client0 libwayland-cursor0 libwayland-egl1 fonts-dejavu-core \
        firmware-amd-graphics firmware-misc-nonfree \
        bat fd-find ripgrep hexyl sd age \
        gdisk parted gparted \
        e2fsprogs dosfstools exfatprogs ntfs-3g btrfs-progs xfsprogs f2fs-tools \
        gddrescue dcfldd partclone rsync pv \
        lsscsi lshw hwinfo smartmontools nvme-cli hdparm sdparm sysstat iotop disktype file \
        cryptsetup dislocker hashdeep gnupg lvm2 mdadm \
        testdisk extundelete ext4magic foremost scalpel safecopy dc3dd sleuthkit binwalk binutils hexedit \
        fuse3 bindfs \
        grub-common grub2-common grub-pc-bin grub-efi-amd64-bin efibootmgr syslinux os-prober \
        chntpw kexec-tools \
        htop lsof psmisc strace pciutils usbutils \
        jq gawk nano vim micro \
        curl ca-certificates xz-utils unzip

# ── Step 3a-bis: Best-effort contrib packages (non-fatal) ────────────────────
# zfsutils-linux lives in the "contrib" component and its on-disk CLIs (zpool,
# zfs) are only useful if the ZFS kernel module is present — the stock Debian
# kernel does NOT ship it. We install the userland tools best-effort so the
# advertised commands exist; importing pools additionally requires zfs-dkms
# (not shipped, would need to build against the running kernel). Failure here
# never aborts the build.
info "Installing contrib userland tools (best-effort)…"
mkdir -p "$ROOTFS_DIR/etc/apt/sources.list.d"
cat > "$ROOTFS_DIR/etc/apt/sources.list.d/ironkey-contrib.list" <<'EOF'
deb http://deb.debian.org/debian bookworm contrib
EOF
if chroot "$ROOTFS_DIR" env DEBIAN_FRONTEND=noninteractive apt-get update -qq; then
    chroot "$ROOTFS_DIR" env DEBIAN_FRONTEND=noninteractive \
        apt-get install -y --no-install-recommends \
            -o Dpkg::Options::="--force-confold" \
            -o Dpkg::Options::="--force-confdef" \
            zfsutils-linux \
        || info "zfsutils-linux unavailable/failed — zpool/zfs CLIs skipped (non-fatal)"
else
    info "contrib apt-get update failed — skipping zfsutils-linux (non-fatal)"
fi

# Remove the contrib apt source we just added so it does NOT persist into the
# final squashfs. Whether or not zfsutils-linux installed, the shipped image's
# apt must not reference contrib. The contrib list metadata downloaded into
# /var/lib/apt/lists is purged by the size-trim step below.
rm -f "$ROOTFS_DIR/etc/apt/sources.list.d/ironkey-contrib.list"

# ── Step 3a-ter: Prebuilt Rust-native CLIs not packaged in bookworm ──────────
# eza/starship/btm/dust/procs/ouch/xcp are not in Debian bookworm. We fetch the
# upstream prebuilt static (musl where available) release binaries straight into
# /usr/local/bin. This runs inside the chroot so it uses the rootfs's own CA
# certs and tar/unzip. The whole block is BEST-EFFORT: any download/extract
# failure (e.g. no network at build time) is logged and skipped — the shell
# aliases in /etc/zsh/ironkey-aliases.zsh all guard with `command -v`, so a
# missing tool simply falls back to its coreutils counterpart.
#
# Versions are pinned; bump the tags below when refreshing the toolset.
info "Fetching prebuilt Rust-native CLIs (best-effort)…"
chroot "$ROOTFS_DIR" env DEBIAN_FRONTEND=noninteractive bash -s <<'RUSTEOF' \
    || info "Some prebuilt Rust tools could not be fetched (non-fatal)"
set -u
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
# fetch <binary-name> <url>
fetch() {
    local name="$1" url="$2"
    local f="$WORK/${name}.archive"
    echo "  -> ${name}"
    # Fully non-fatal and bounded so a missing/slow network can never hang or
    # abort the build: --fail (no HTML error bodies), --location (follow GitHub
    # redirects), --connect-timeout caps the TCP connect wait, --max-time caps
    # a single attempt, and --retry-max-time caps total time across retries.
    if ! curl --fail --location --silent --show-error \
              --connect-timeout 10 --max-time 120 \
              --retry 2 --retry-delay 2 --retry-max-time 180 \
              -o "$f" "$url"; then
        echo "     download failed/timed out; skipping ${name}"; return 0
    fi
    local ex="$WORK/ex-${name}"; mkdir -p "$ex"
    case "$url" in
        *.zip)    unzip -q -o "$f" -d "$ex" || { echo "     unzip failed; skipping ${name}"; return 0; } ;;
        *.tar.gz) tar -xzf "$f" -C "$ex"    || { echo "     untar failed; skipping ${name}"; return 0; } ;;
        *)        echo "     unknown archive type; skipping ${name}"; return 0 ;;
    esac
    local bin
    bin="$(find "$ex" -type f -name "$name" -perm -u+x 2>/dev/null | head -1)"
    [ -n "$bin" ] || bin="$(find "$ex" -type f -name "$name" 2>/dev/null | head -1)"
    if [ -z "$bin" ]; then
        echo "     binary '${name}' not found in archive; skipping"; return 0
    fi
    install -Dm755 "$bin" "/usr/local/bin/${name}"
    echo "     installed /usr/local/bin/${name}"
}
fetch eza      "https://github.com/eza-community/eza/releases/download/v0.23.5/eza_x86_64-unknown-linux-musl.tar.gz"
fetch starship "https://github.com/starship/starship/releases/download/v1.28.1/starship-x86_64-unknown-linux-musl.tar.gz"
fetch btm      "https://github.com/ClementTsang/bottom/releases/download/0.16.0/bottom_x86_64-unknown-linux-musl.tar.gz"
fetch dust     "https://github.com/bootandy/dust/releases/download/v1.2.8/dust-v1.2.8-x86_64-unknown-linux-musl.tar.gz"
fetch procs    "https://github.com/dalance/procs/releases/download/v0.14.12/procs-v0.14.12-x86_64-linux.zip"
fetch ouch     "https://github.com/ouch-org/ouch/releases/download/0.8.3/ouch-x86_64-unknown-linux-musl.tar.gz"
fetch xcp      "https://github.com/tarka/xcp/releases/download/xcp-v0.24.9/xcp-v0.24.9-x86_64-unknown-linux-gnu.tar.gz"
RUSTEOF

# ── Step 3a-ter-sb: Fetch Debian's signed EFI boot chain ─────────────────────
# Secure Boot: Microsoft-signed shim → Debian-signed GRUB → Debian-signed
# kernel (linux-image-amd64 in bookworm is already signed). The .debs are only
# unpacked into the build dir (no maintainer scripts run, nothing installed in
# the image); Step 8 puts the binaries on the ISO's EFI partition.
info "Fetching signed shim + GRUB for Secure Boot…"
SB_DIR="$BUILD_DIR/secureboot"
mkdir -p "$SB_DIR"
chroot "$ROOTFS_DIR" bash -c 'rm -rf /tmp/sb && mkdir -p /tmp/sb && cd /tmp/sb && \
    apt-get download shim-signed shim-helpers-amd64-signed grub-efi-amd64-signed' \
    || err "Could not download the signed EFI packages"
for deb in "$ROOTFS_DIR"/tmp/sb/*.deb; do dpkg-deb -x "$deb" "$SB_DIR/root"; done
rm -rf "$ROOTFS_DIR/tmp/sb"
SB_SHIM="$SB_DIR/root/usr/lib/shim/shimx64.efi.signed"
SB_MM="$SB_DIR/root/usr/lib/shim/mmx64.efi.signed"
SB_GRUB="$SB_DIR/root/usr/lib/grub/x86_64-efi-signed/gcdx64.efi.signed"
for f in "$SB_SHIM" "$SB_MM" "$SB_GRUB"; do
    [[ -f "$f" ]] || err "Signed EFI binary missing: $f"
done

# ── Step 3a-quater: Trim image size ──────────────────────────────────────────
# gparted and its GTK stack are large; strip caches and documentation to keep
# the ISO reasonable. This removes NOTHING the tools need to run — only apt
# metadata, cached .debs, and the doc/man/info pages. Guarded with `|| true`
# so trimming can never abort the build under `set -euo pipefail`.
info "Trimming image (apt caches, docs, man pages)…"
chroot "$ROOTFS_DIR" env DEBIAN_FRONTEND=noninteractive apt-get clean || true
rm -rf "$ROOTFS_DIR"/var/lib/apt/lists/* \
       "$ROOTFS_DIR"/var/cache/apt/archives/*.deb \
       "$ROOTFS_DIR"/usr/share/doc/* \
       "$ROOTFS_DIR"/usr/share/man/* \
       "$ROOTFS_DIR"/usr/share/info/* 2>/dev/null || true
ok "Image trimmed"

# ── Step 3b: Copy custom etc/ files ──────────────────────────────────────────
# Done AFTER apt-get so our files overwrite package defaults silently (no dpkg
# conffile tracking involved — we write directly to the filesystem).
info "Copying rootfs config files…"
cp -r "$SCRIPT_DIR/rootfs/etc/." "$ROOTFS_DIR/etc/"
cp -r "$SCRIPT_DIR/rootfs/usr/." "$ROOTFS_DIR/usr/"
chmod 755 "$ROOTFS_DIR/usr/lib/ironkey/session"
chmod 440 "$ROOTFS_DIR/etc/sudoers.d/ironkey"
chroot "$ROOTFS_DIR" visudo -cf /etc/sudoers.d/ironkey >/dev/null \
    || err "sudoers.d/ironkey failed visudo validation"
# Kiosk user: cage/wlroots refuses to run as root, so the compositor runs as
# this unprivileged user (seat access via logind); only /usr/bin/ironkey is
# elevated through sudo.
chroot "$ROOTFS_DIR" id ironkey >/dev/null 2>&1 || \
    chroot "$ROOTFS_DIR" useradd --system --create-home --home-dir /var/lib/ironkey \
        --shell /usr/sbin/nologin --groups video,input,render ironkey
chmod 644 "$ROOTFS_DIR/etc/systemd/system/ironkey-console.service"
chmod 644 "$ROOTFS_DIR/etc/live/boot.conf"
chmod 644 "$ROOTFS_DIR/etc/zsh/zshrc.local"            2>/dev/null || true
chmod 644 "$ROOTFS_DIR/etc/zsh/ironkey-aliases.zsh"  2>/dev/null || true
chmod 644 "$ROOTFS_DIR/etc/starship.toml"             2>/dev/null || true
chmod 644 "$ROOTFS_DIR/etc/systemd/system/ironkey.service" "$ROOTFS_DIR/etc/default/locale"
ok "Config files copied"

# ── Verify the systemd binary is actually present ─────────────────────────────
# If it's missing the next stage will panic with "can't execute init".
if [[ ! -f "$ROOTFS_DIR/usr/lib/systemd/systemd" ]]; then
    _chroot_cleanup
    err "/usr/lib/systemd/systemd not found in rootfs — debootstrap or dpkg --configure -a failed"
fi
ok "systemd binary confirmed: /usr/lib/systemd/systemd"

# ── Step 3c: systemd target + service wiring ─────────────────────────────────
# Set default target to graphical so cage/IronKey launches on boot.
mkdir -p "$ROOTFS_DIR/etc/systemd/system/graphical.target.wants"
ln -sf /etc/systemd/system/ironkey.service \
    "$ROOTFS_DIR/etc/systemd/system/graphical.target.wants/ironkey.service"
# Use /usr/lib path explicitly — bookworm uses usrmerge so /lib→usr/lib, but
# symlink targets from outside the chroot should use the canonical path.
ln -sf /usr/lib/systemd/system/graphical.target \
    "$ROOTFS_DIR/etc/systemd/system/default.target"

# ── Forensic default: never auto-mount or write to host disks at boot ─────────
# systemd ships systemd-gpt-auto-generator, which follows the Discoverable
# Partitions Spec: at boot it can auto-mount a host ESP/XBOOTLDR and auto-
# ACTIVATE any partition typed as swap — both of which write to host media and
# break the non-destructive guarantee a forensic live OS must keep. Mask the
# generator by symlinking it to /dev/null (belt-and-suspenders alongside the
# systemd.gpt_auto=0 kernel argument set in grub.cfg). live-boot's own swap
# search is already disabled via LIVE_SWAP=false in rootfs/etc/live/boot.conf.
# No udisks2/automounter is installed (--no-install-recommends keeps gparted
# from pulling one in), so there is no desktop auto-mount path either.
mkdir -p "$ROOTFS_DIR/etc/systemd/system-generators"
ln -sf /dev/null "$ROOTFS_DIR/etc/systemd/system-generators/systemd-gpt-auto-generator"

ok "Rootfs configured"

# ── Step 3d: Regenerate initramfs inside chroot ───────────────────────────────
# Now that all packages are installed and configured, rebuild the initramfs.
# The debootstrap-generated initrd was built without /proc+/sys so live-boot
# hooks were absent — delete it first so we get a guaranteed clean build.
info "Regenerating initramfs with live-boot hooks…"

rm -f "$ROOTFS_DIR"/boot/initrd.img-*

chroot "$ROOTFS_DIR" \
    env DEBIAN_FRONTEND=noninteractive \
    update-initramfs -c -k all

INITRD_CHECK=$(ls "$ROOTFS_DIR"/boot/initrd.img-* 2>/dev/null | head -1)
if [[ -z "$INITRD_CHECK" ]]; then
    _chroot_cleanup
    err "update-initramfs produced no initrd — check the output above"
fi
ok "Initramfs: $(basename "$INITRD_CHECK") ($(du -sh "$INITRD_CHECK" | cut -f1))"

_chroot_cleanup
trap - EXIT

# ── Step 4: Pack rootfs into squashfs ────────────────────────────────────────
info "Packing rootfs into squashfs…"
# live-boot expects the squashfs at /live/filesystem.squashfs on the ISO.
# ISO_DIR maps to the root of the ISO, so this path is correct.
SQUASHFS="${ISO_DIR}/live/filesystem.squashfs"
mkdir -p "${ISO_DIR}/live"
# Exclude the CONTENTS of the API filesystems, never the directories: the
# initramfs moves /proc, /sys, /dev and /run into the new root, and if the
# mount points are missing /init fails ("mount: /root/proc: mount point does
# not exist") and the kernel panics with "Attempted to kill init".
mkdir -p "$ROOTFS_DIR"/{proc,sys,dev,run,tmp}
mksquashfs "$ROOTFS_DIR" "$SQUASHFS" \
    -comp zstd -Xcompression-level 19 \
    -noappend \
    -wildcards \
    -e 'proc/*' 'sys/*' 'dev/*' 'run/*' 'tmp/*'
for d in proc sys dev run tmp; do
    unsquashfs -l "$SQUASHFS" "/$d" 2>/dev/null | grep -qx "squashfs-root/$d" \
        || err "squashfs is missing the /$d mount point"
done
ok "squashfs: $(du -sh "$SQUASHFS" | cut -f1)"

# filesystem.module is the list of image FILENAMES live-boot stacks into the
# root overlay (one per line). It must name the squashfs itself; writing the
# word "squashfs" here makes live-boot look for /live/squashfs, mount nothing,
# and fall back to the initramfs as root -> "can't execute /sbin/init" panic.
echo "$(basename "$SQUASHFS")" > "${ISO_DIR}/live/filesystem.module"

# ── Step 5: Copy kernel and initramfs ────────────────────────────────────────
info "Copying kernel and initramfs…"
mkdir -p "${ISO_DIR}/boot"
VMLINUZ=$(ls "$ROOTFS_DIR"/boot/vmlinuz-* 2>/dev/null | head -1)
INITRD=$(ls "$ROOTFS_DIR"/boot/initrd.img-* 2>/dev/null | head -1)

if [[ -z "$VMLINUZ" || -z "$INITRD" ]]; then
    err "Kernel/initrd not found in rootfs (install linux-image-amd64 inside debootstrap)"
fi

cp "$VMLINUZ" "${ISO_DIR}/boot/vmlinuz"
cp "$INITRD"  "${ISO_DIR}/boot/initramfs.img"
ok "Kernel: $(basename $VMLINUZ)"

# ── Step 6: Set up GRUB ──────────────────────────────────────────────────────
info "Setting up GRUB…"
mkdir -p "${ISO_DIR}/boot/grub"
cp "$SCRIPT_DIR/grub/grub.cfg" "$SCRIPT_DIR/grub/osmenu.cfg" "${ISO_DIR}/boot/grub/"

# ── Step 7: Build hybrid ISO ─────────────────────────────────────────────────
info "Building bootable hybrid ISO: $OUTPUT…"
# --modules ensures iso9660 and search_label are embedded in core.img for BIOS boot.
# grub-efi-amd64-bin provides the EFI image; grub-pc-bin provides the BIOS image.
# The result is a hybrid ISO that boots from both BIOS (El Torito) and UEFI.
grub-mkrescue \
    -o "$OUTPUT" \
    --modules="iso9660 search search_label part_gpt part_msdos" \
    "$ISO_DIR" \
    -- -volid "IRONKEY" 2>&1 | tail -5

# ── Step 8: Secure Boot EFI chain ────────────────────────────────────────────
# Replace grub-mkrescue's unsigned EFI loader with shim (MS-signed) → Debian's
# signed GRUB (gcdx64: finds the medium via /.disk/info and sources
# /boot/grub/grub.cfg; its modules are built in, so the config's insmod lines
# load nothing from disk). Both the El Torito EFI image (/efi.img, also the
# USB ESP partition) and the ISO tree get the same files. Works with Secure
# Boot on or off. BIOS boot is untouched.
info "Installing the Secure Boot EFI chain…"
echo "IronKey live ($(date -u +%Y-%m-%d))" > "$SB_DIR/info"
SB_IMG="$SB_DIR/efi.img"
rm -f "$SB_IMG"
# Keep grub-mkrescue's own (unsigned, full-module) GRUB as grubfull.efi:
# with Secure Boot off the signed GRUB chainloads it (x86_64-efi/grub.cfg).
xorriso -osirrox on -indev "$OUTPUT" -extract /efi.img "$SB_DIR/mkrescue-efi.img" >/dev/null 2>&1
mcopy -i "$SB_DIR/mkrescue-efi.img" ::/efi/boot/bootx64.efi "$SB_DIR/grubfull.efi"
mkfs.vfat -C -n IRONKEY_EFI "$SB_IMG" 8192 >/dev/null
mmd -i "$SB_IMG" ::/efi ::/efi/boot
mcopy -i "$SB_IMG" "$SB_DIR/grubfull.efi" ::/efi/boot/grubfull.efi
mcopy -i "$SB_IMG" "$SB_SHIM" ::/efi/boot/bootx64.efi
mcopy -i "$SB_IMG" "$SB_GRUB" ::/efi/boot/grubx64.efi
mcopy -i "$SB_IMG" "$SB_MM"   ::/efi/boot/mmx64.efi
# Rebuild the ISO from its own tree with the same boot options grub-mkrescue
# used (replaying them in place fails once efi.img changes size).
SB_TREE="$SB_DIR/tree"
xorriso -osirrox on -indev "$OUTPUT" -extract / "$SB_TREE" >/dev/null 2>&1
chmod -R u+w "$SB_TREE"
cp "$SB_IMG" "$SB_TREE/efi.img"
cp "$SB_SHIM" "$SB_TREE/efi/boot/bootx64.efi"
cp "$SB_GRUB" "$SB_TREE/efi/boot/grubx64.efi"
cp "$SB_MM" "$SB_TREE/efi/boot/mmx64.efi"
cp "$SB_DIR/grubfull.efi" "$SB_TREE/efi/boot/grubfull.efi"
cp "$SB_DIR/info" "$SB_TREE/.disk/info"
cp "$SCRIPT_DIR/grub/x86_64-efi-signed.cfg" "$SB_TREE/boot/grub/x86_64-efi/grub.cfg"
mapfile -t SB_ARGS < <(xorriso -indev "$OUTPUT" -report_el_torito as_mkisofs 2>/dev/null)
eval "xorriso -as mkisofs ${SB_ARGS[*]} -o '$OUTPUT.sb' '$SB_TREE'" 2>&1 | tail -3
[[ -s "$OUTPUT.sb" ]] || err "Secure Boot remaster failed"
mv -f "$OUTPUT.sb" "$OUTPUT"

ok "ISO built: $OUTPUT ($(du -sh "$OUTPUT" | cut -f1))"

# ── Cleanup ──────────────────────────────────────────────────────────────────
info "Cleaning up build directory…"
rm -rf "$BUILD_DIR"

echo ""
echo "  ◈ IronKey ISO ready: $OUTPUT"
echo "  Write to USB with: sudo dd if=$OUTPUT of=/dev/sdX bs=4M status=progress conv=fsync"
echo "  Or use: rufus / balenaEtcher on Windows/macOS"
