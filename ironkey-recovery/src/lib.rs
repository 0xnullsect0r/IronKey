//! ironkey-recovery — Full recovery tooling for IronKey.
//!
//! Wraps battle-tested forensics / recovery utilities behind a typed Rust API:
//!
//! * [`pwreset`] — Windows local-account password clear (via `chntpw` on a
//!   mounted SAM/SYSTEM hive) and Linux local-account password reset (via
//!   `chroot` + `chpasswd`, or by editing `/etc/shadow`).
//! * [`recover`] — file recovery / carving wrappers that drive `ddrescue`,
//!   `testdisk`, `photorec`, and `foremost`.
//! * [`extract`] — bulk copy of every file from a mounted (read-only) volume to
//!   a destination directory, with a byte-level progress callback.
//! * [`evidence`] — streaming SHA-256/MD5 hashing and `sha256sum`-compatible
//!   manifests for acquired evidence.
//! * [`audit`] — append-only JSON-lines log of acquisitions and modifying
//!   operations (`$IRONKEY_AUDIT_DIR` or `/var/log/ironkey`; exportable).
//! * [`bootos`] — detection of operating systems installed on the machine's
//!   disks (via `os-prober`) and a best-effort `kexec` boot of a chosen Linux
//!   install.
//!
//! All functions that shell out to external tools or touch the kernel are gated
//! behind `#[cfg(target_os = "linux")]`; on other platforms they `bail!` with a
//! clear message so the workspace still builds everywhere. The pure helpers
//! (argument builders, output parsers, progress maths) are always compiled and
//! unit-tested.

pub mod audit;
pub mod bootos;
pub mod evidence;
pub mod extract;
pub mod pwreset;
pub mod recover;

pub use bootos::{detect_installed_oses, parse_os_prober, DetectedOs, OsKind};
pub use audit::AuditLog;
pub use evidence::{hash_file, hash_reader, Hashes};
pub use extract::{
    extract_all, extract_all_verified, scan_source, ExtractProgress, ExtractReport,
    ExtractSummary,
};
pub use pwreset::{
    clear_windows_password, clear_windows_password_with_backup, list_windows_accounts,
    reset_linux_password, reset_linux_password_with_backup, PasswordResetOutcome,
    WindowsAccount,
};
pub use recover::{run_carve, run_carve_verified, CarveReport, CarveTool, RecoverProgress};
