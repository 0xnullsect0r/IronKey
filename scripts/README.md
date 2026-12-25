# scripts/

Helper scripts for building and validating IronKey.

## qemu-smoke.sh

A CI-friendly QEMU boot smoke-test. It boots an IronKey live ISO under QEMU
headlessly (no display, no human), captures the serial console to a log, and
reports PASS/FAIL based on whether the kernel / live-boot / systemd made
forward progress without panicking.

```sh
scripts/qemu-smoke.sh path/to/ironkey.iso [--uefi|--bios] [--timeout N]
```

- `--uefi` / `--bios` — run only that firmware mode. With neither flag, both
  are attempted (UEFI is skipped with a warning if OVMF firmware is missing).
- `--timeout N` — seconds to wait for boot progress (default 120).

### Behavior

- **BIOS mode:** `qemu-system-x86_64 -m 2G -cdrom ISO -boot d` with
  `-serial stdio -display none`.
- **UEFI mode:** uses OVMF firmware auto-detected under
  `/usr/share/edk2-ovmf/x64/` or `/usr/share/OVMF/x64/` (split
  `OVMF_CODE.4m.fd` / `OVMF_VARS.4m.fd`); the VARS file is copied to a writable
  temp file and both are attached via `-drive if=pflash,...`.
- Each mode runs under `timeout` (default ~120s). The log is a **PASS** if it
  shows kernel / live-boot / systemd progress and contains no
  `Kernel panic`, `Unable to mount root`, or `VFS: Cannot open root`. A panic
  string, or no progress before the timeout, is a **FAIL** (non-zero exit).
- KVM is used only if `/dev/kvm` is accessible; it is never hard-required, so
  the script is safe in CI.

### Exit codes

- `0` — all attempted modes passed
- `1` — at least one mode failed
- `2` — usage or environment error (bad args, missing qemu/ISO)

### Requirements

`qemu-system-x86_64` and `timeout` (coreutils) on `PATH`; `edk2-ovmf` (or
`ovmf`) for UEFI mode.
