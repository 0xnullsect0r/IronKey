#!/usr/bin/env bash
#
# qemu-smoke.sh - CI-friendly QEMU boot smoke-test for the IronKey live ISO.
#
# Boots a given ISO under QEMU headlessly (no human needed), captures the
# serial console to a log, and decides PASS/FAIL based on whether the kernel /
# live-boot / systemd made forward progress WITHOUT panicking or failing to
# mount the root filesystem.
#
# Usage:
#   scripts/qemu-smoke.sh path/to/ironkey.iso [--uefi|--bios] [--timeout N]
#
# With neither --uefi nor --bios, both firmware modes are run (UEFI is skipped
# with a warning if OVMF firmware cannot be found). The run fails (non-zero
# exit) if any attempted mode fails.
#
# Exit codes:
#   0  all attempted modes passed
#   1  at least one mode failed (panic string, or no boot progress in time)
#   2  usage / environment error (bad args, missing qemu, missing ISO)
#
set -euo pipefail

PROG="$(basename "$0")"

# ---------------------------------------------------------------------------
# Defaults / configuration
# ---------------------------------------------------------------------------
TIMEOUT=120          # seconds to let each mode boot before giving up
MEM="2G"
MODE="both"          # both | uefi | bios
ISO=""

# OVMF firmware search locations. We look for the split CODE/VARS "4m" files
# (Arch-style edk2-ovmf and Debian-style OVMF layouts).
OVMF_DIRS=(
    "/usr/share/edk2-ovmf/x64"
    "/usr/share/OVMF/x64"
    "/usr/share/OVMF"
    "/usr/share/edk2/x64"
)
OVMF_CODE_NAMES=("OVMF_CODE.4m.fd" "OVMF_CODE.fd" "OVMF_CODE_4M.fd")
OVMF_VARS_NAMES=("OVMF_VARS.4m.fd" "OVMF_VARS.fd" "OVMF_VARS_4M.fd")

# Strings that indicate a hard boot failure.
FAIL_PATTERNS=(
    "Kernel panic"
    "Unable to mount root"
    "VFS: Cannot open root"
    "VFS: Unable to mount root"
    "end Kernel panic"
    "No working init found"
    "Attempted to kill init"
    "can't execute '/"
    "Target filesystem doesn't have requested"
)

# Strings that indicate the system booted far enough to be considered sane.
PROGRESS_PATTERNS=(
    # Only signs that the REAL root (squashfs) is running count. GRUB's
    # "Welcome to GRUB!" or initramfs messages must not pass: a broken live
    # root still gets that far before panicking.
    "Debian GNU/Linux 12"
    "systemd\\[1\\]:"
    "Reached target"
    "login:"
)

# ---------------------------------------------------------------------------
# Temp handling
# ---------------------------------------------------------------------------
TMPDIR_SMOKE=""
cleanup() {
    if [[ -n "${TMPDIR_SMOKE}" && -d "${TMPDIR_SMOKE}" ]]; then
        rm -rf "${TMPDIR_SMOKE}"
    fi
}
trap cleanup EXIT INT TERM

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------
log()  { printf '%s\n' "[$PROG] $*" >&2; }
die()  { printf '%s\n' "[$PROG] ERROR: $*" >&2; exit 2; }

usage() {
    cat >&2 <<EOF
Usage: $PROG path/to/ironkey.iso [--uefi|--bios] [--timeout N]

Options:
  --uefi         Boot only in UEFI mode (requires OVMF firmware).
  --bios         Boot only in legacy BIOS mode.
  --timeout N    Seconds to wait for boot progress (default: $TIMEOUT).
  -h, --help     Show this help.

With neither --uefi nor --bios, both modes are attempted.
EOF
}

# Find a readable file matching one of the given names under the OVMF dirs.
# Prints the first match on stdout; returns non-zero if none found.
find_ovmf_file() {
    local -n _names="$1"
    local dir name
    for dir in "${OVMF_DIRS[@]}"; do
        for name in "${_names[@]}"; do
            if [[ -r "${dir}/${name}" ]]; then
                printf '%s\n' "${dir}/${name}"
                return 0
            fi
        done
    done
    return 1
}

# Scan a serial log and decide PASS/FAIL.
#   $1 = log file
# Returns 0 on PASS, 1 on FAIL. Prints a one-line reason to stderr.
analyze_log() {
    local logfile="$1"
    local pat

    # A panic / root-mount failure is always a hard FAIL, even if some
    # progress was printed beforehand.
    for pat in "${FAIL_PATTERNS[@]}"; do
        if grep -qiE "$pat" "$logfile" 2>/dev/null; then
            log "FAIL reason: matched failure pattern: '$pat'"
            return 1
        fi
    done

    # No panic: require at least one sign of forward boot progress.
    for pat in "${PROGRESS_PATTERNS[@]}"; do
        if grep -qiE "$pat" "$logfile" 2>/dev/null; then
            log "PASS reason: matched progress pattern: '$pat'"
            return 0
        fi
    done

    log "FAIL reason: no boot progress detected before timeout"
    return 1
}

# ---------------------------------------------------------------------------
# Build common QEMU args and run one boot.
#   $1 = mode (bios|uefi)
#   $2 = log file path
# Returns QEMU-independent: 0 PASS / 1 FAIL based on log analysis.
# ---------------------------------------------------------------------------
run_mode() {
    local mode="$1"
    local logfile="$2"
    local -a qemu_args
    local kvm_note="software emulation (TCG)"

    qemu_args=(
        -m "$MEM"
        -no-reboot
        -serial stdio
        -display none
    )

    # Use KVM only if the device node is actually accessible; never hard-require
    # it, so the script stays CI-safe.
    if [[ -w /dev/kvm && -r /dev/kvm ]]; then
        qemu_args+=(-enable-kvm -cpu host)
        kvm_note="KVM acceleration"
    fi

    if [[ "$mode" == "uefi" ]]; then
        # Copy VARS to a writable temp file; CODE stays read-only.
        local vars_tmp="${TMPDIR_SMOKE}/OVMF_VARS.${mode}.fd"
        cp "$OVMF_VARS_SRC" "$vars_tmp"
        chmod u+w "$vars_tmp"
        qemu_args+=(
            -drive "if=pflash,format=raw,unit=0,readonly=on,file=${OVMF_CODE_SRC}"
            -drive "if=pflash,format=raw,unit=1,file=${vars_tmp}"
            -cdrom "$ISO"
            -boot "order=d"
        )
    else
        qemu_args+=(
            -cdrom "$ISO"
            -boot "d"
        )
    fi

    log "Booting ${mode^^} mode with ${kvm_note} (timeout ${TIMEOUT}s)..."
    log "qemu-system-x86_64 ${qemu_args[*]}"

    # Run QEMU under a timeout, feeding /dev/null on stdin so -serial stdio
    # never blocks waiting for input. Serial output is tee'd to the log.
    # timeout returns 124 if it had to kill QEMU; that is expected (the ISO
    # has no shutdown step) and is NOT itself a failure -- the log decides.
    set +e
    timeout --signal=TERM --kill-after=10 "$TIMEOUT" \
        qemu-system-x86_64 "${qemu_args[@]}" \
        < /dev/null > "$logfile" 2>&1
    local rc=$?
    set -e

    if [[ $rc -eq 124 || $rc -eq 137 ]]; then
        log "QEMU reached timeout (${TIMEOUT}s) and was stopped; analyzing log."
    elif [[ $rc -ne 0 ]]; then
        log "QEMU exited with code $rc; analyzing log anyway."
    else
        log "QEMU exited cleanly; analyzing log."
    fi

    analyze_log "$logfile"
}

# ---------------------------------------------------------------------------
# Argument parsing
# ---------------------------------------------------------------------------
while [[ $# -gt 0 ]]; do
    case "$1" in
        --uefi) MODE="uefi"; shift ;;
        --bios) MODE="bios"; shift ;;
        --timeout)
            [[ $# -ge 2 ]] || die "--timeout requires a value"
            TIMEOUT="$2"
            [[ "$TIMEOUT" =~ ^[0-9]+$ && "$TIMEOUT" -gt 0 ]] \
                || die "--timeout must be a positive integer, got: '$TIMEOUT'"
            shift 2
            ;;
        -h|--help) usage; exit 0 ;;
        --) shift; break ;;
        -*) die "unknown option: $1 (try --help)" ;;
        *)
            if [[ -z "$ISO" ]]; then
                ISO="$1"; shift
            else
                die "unexpected extra argument: $1"
            fi
            ;;
    esac
done

[[ -n "$ISO" ]] || { usage; die "no ISO path given"; }
[[ -f "$ISO" ]] || die "ISO not found: $ISO"
[[ -r "$ISO" ]] || die "ISO not readable: $ISO"
command -v qemu-system-x86_64 >/dev/null 2>&1 \
    || die "qemu-system-x86_64 not found in PATH"
command -v timeout >/dev/null 2>&1 \
    || die "'timeout' (coreutils) not found in PATH"

# Resolve ISO to an absolute path so -cdrom is unambiguous.
ISO="$(cd "$(dirname "$ISO")" && pwd)/$(basename "$ISO")"

TMPDIR_SMOKE="$(mktemp -d "${TMPDIR:-/tmp}/qemu-smoke.XXXXXX")"
log "ISO:      $ISO"
log "Mode:     $MODE"
log "Timeout:  ${TIMEOUT}s"
log "Workdir:  $TMPDIR_SMOKE"

# ---------------------------------------------------------------------------
# Decide which modes to run; locate OVMF if UEFI is needed.
# ---------------------------------------------------------------------------
OVMF_CODE_SRC=""
OVMF_VARS_SRC=""

want_uefi=0
want_bios=0
case "$MODE" in
    uefi) want_uefi=1 ;;
    bios) want_bios=1 ;;
    both) want_uefi=1; want_bios=1 ;;
esac

if [[ $want_uefi -eq 1 ]]; then
    if OVMF_CODE_SRC="$(find_ovmf_file OVMF_CODE_NAMES)" \
       && OVMF_VARS_SRC="$(find_ovmf_file OVMF_VARS_NAMES)"; then
        log "OVMF CODE: $OVMF_CODE_SRC"
        log "OVMF VARS: $OVMF_VARS_SRC"
    else
        if [[ "$MODE" == "uefi" ]]; then
            die "UEFI mode requested but OVMF firmware not found in: ${OVMF_DIRS[*]}"
        fi
        log "WARNING: OVMF firmware not found; skipping UEFI mode."
        log "         Searched: ${OVMF_DIRS[*]}"
        want_uefi=0
    fi
fi

# ---------------------------------------------------------------------------
# Run the selected modes.
# ---------------------------------------------------------------------------
declare -A RESULTS
declare -A LOGS
overall_rc=0
ran_any=0

for m in bios uefi; do
    case "$m" in
        bios) [[ $want_bios -eq 1 ]] || continue ;;
        uefi) [[ $want_uefi -eq 1 ]] || continue ;;
    esac
    ran_any=1
    logfile="${TMPDIR_SMOKE}/serial-${m}.log"
    LOGS[$m]="$logfile"
    if run_mode "$m" "$logfile"; then
        RESULTS[$m]="PASS"
    else
        RESULTS[$m]="FAIL"
        overall_rc=1
    fi
done

[[ $ran_any -eq 1 ]] || die "no modes were run (nothing to do)"

# ---------------------------------------------------------------------------
# Summary
# ---------------------------------------------------------------------------
echo
echo "==================== QEMU SMOKE TEST SUMMARY ===================="
echo "ISO: $ISO"
for m in bios uefi; do
    [[ -n "${RESULTS[$m]:-}" ]] || continue
    printf '  %-5s : %s\n' "${m^^}" "${RESULTS[$m]}"
done
echo "================================================================"

# Print the tail of each serial log so CI output shows what happened.
for m in bios uefi; do
    [[ -n "${LOGS[$m]:-}" ]] || continue
    echo
    echo "---- tail of ${m^^} serial log (${LOGS[$m]}) ----"
    if [[ -s "${LOGS[$m]}" ]]; then
        tail -n 40 "${LOGS[$m]}" || true
    else
        echo "(serial log empty -- QEMU produced no output)"
    fi
done
echo

if [[ $overall_rc -eq 0 ]]; then
    echo "[$PROG] RESULT: PASS"
else
    echo "[$PROG] RESULT: FAIL"
fi
exit "$overall_rc"
