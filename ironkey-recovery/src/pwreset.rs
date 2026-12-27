//! Local-account password reset for Windows and Linux installs.
//!
//! * Windows: uses `chntpw` operating directly on the SAM/SYSTEM registry hives
//!   of a mounted (read-write) Windows volume. We can list accounts (`chntpw -l`)
//!   and clear a chosen account's password.
//! * Linux: either sets a new password by `chroot`-ing into a mounted root and
//!   piping `chpasswd`, or clears the password by editing `/etc/shadow` in place.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

// ──────────────────────────────────────────────────────────────────────────────
// Public types
// ──────────────────────────────────────────────────────────────────────────────

/// A local Windows account as reported by `chntpw -l`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowsAccount {
    /// Relative identifier, hex as printed by chntpw (e.g. "01f4").
    pub rid: String,
    /// Account username.
    pub username: String,
    /// Whether chntpw flagged the account as an administrator.
    pub admin: bool,
    /// Whether the account is disabled or locked.
    pub locked_or_disabled: bool,
}

/// Result of a password reset that backed up the files it modified.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PasswordResetOutcome {
    /// Backup copies made before modification (SAM + SYSTEM, or shadow).
    pub backups: Vec<PathBuf>,
}

impl PasswordResetOutcome {
    /// The first (primary) backup path — SAM for Windows, shadow for Linux.
    pub fn backup_path(&self) -> Option<&Path> {
        self.backups.first().map(|p| p.as_path())
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Backups
// ──────────────────────────────────────────────────────────────────────────────

/// Sibling backup path for `original` with the given UTC stamp:
/// `<dir>/<name>.ironkey-backup-<stamp>`.
pub fn backup_path_for(original: &Path, stamp: &str) -> PathBuf {
    let mut name = original
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(format!(".ironkey-backup-{stamp}"));
    original.with_file_name(name)
}

/// Copy `original` to a timestamped sibling backup (never overwriting an
/// existing file), preserving permissions, and audit-log it. Returns the
/// backup's path.
pub fn backup_file(original: &Path) -> Result<PathBuf> {
    let stamp = crate::audit::utc_stamp();
    let mut dest = backup_path_for(original, &stamp);
    let mut n = 1;
    while dest.exists() {
        dest = backup_path_for(original, &format!("{stamp}-{n}"));
        n += 1;
    }
    let bytes = std::fs::copy(original, &dest)
        .with_context(|| format!("Backing up {} -> {}", original.display(), dest.display()))?;
    let sha256 = crate::evidence::hash_file(&dest)
        .map(|h| h.sha256)
        .unwrap_or_default();
    crate::audit::record_default(
        "pwreset_backup",
        serde_json::json!({
            "original": original.display().to_string(),
            "backup": dest.display().to_string(),
            "bytes": bytes,
            "sha256": sha256,
        }),
    );
    log::info!("Backed up {} to {}", original.display(), dest.display());
    Ok(dest)
}

// ──────────────────────────────────────────────────────────────────────────────
// Path helpers (pure)
// ──────────────────────────────────────────────────────────────────────────────

/// Locate the SAM hive inside a mounted Windows volume, tolerating the common
/// case variations seen on NTFS mounts (`Windows` vs `WINDOWS`, etc.).
pub fn find_sam_hive(windows_mount: &Path) -> Option<PathBuf> {
    find_hive(windows_mount, "SAM")
}

/// Locate the SYSTEM hive inside a mounted Windows volume.
pub fn find_system_hive(windows_mount: &Path) -> Option<PathBuf> {
    find_hive(windows_mount, "SYSTEM")
}

fn find_hive(windows_mount: &Path, hive: &str) -> Option<PathBuf> {
    // config dir may be any case; search the realistic combinations.
    for win in ["Windows", "WINDOWS", "windows"] {
        for sys in ["System32", "system32", "SYSTEM32"] {
            for cfg in ["config", "Config", "CONFIG"] {
                for name in [hive.to_string(), hive.to_lowercase()] {
                    let candidate = windows_mount.join(win).join(sys).join(cfg).join(&name);
                    if candidate.exists() {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    None
}

// ──────────────────────────────────────────────────────────────────────────────
// Windows account listing (pure parser + runner)
// ──────────────────────────────────────────────────────────────────────────────

/// Parse the table printed by `chntpw -l <SAM>`.
///
/// The relevant rows look like:
/// ```text
/// | RID -|---------- Username ------------| Admin? |- Lock? --|
/// | 01f4 | Administrator                  | ADMIN  | dis/lock |
/// | 03e8 | user                           | ADMIN  |          |
/// ```
pub fn parse_chntpw_userlist(output: &str) -> Vec<WindowsAccount> {
    let mut accounts = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if !line.starts_with('|') {
            continue;
        }
        let cols: Vec<&str> = line.split('|').map(|c| c.trim()).collect();
        // cols[0] is empty (before first '|'); real columns start at index 1.
        if cols.len() < 5 {
            continue;
        }
        let rid = cols[1];
        // Skip the header row and any separator rows.
        if rid.eq_ignore_ascii_case("RID") || rid.is_empty() {
            continue;
        }
        // A data row's RID is a hex number.
        if !rid.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let username = cols[2].to_string();
        if username.is_empty() {
            continue;
        }
        let admin = cols[3].to_ascii_uppercase().contains("ADMIN");
        let locked_or_disabled = cols[4].to_ascii_lowercase().contains("lock")
            || cols[4].to_ascii_lowercase().contains("dis");
        accounts.push(WindowsAccount {
            rid: rid.to_string(),
            username,
            admin,
            locked_or_disabled,
        });
    }
    accounts
}

/// List local Windows accounts by running `chntpw -l` on the SAM hive of a
/// mounted Windows volume.
#[cfg(target_os = "linux")]
pub fn list_windows_accounts(windows_mount: &Path) -> Result<Vec<WindowsAccount>> {
    use std::process::Command;

    let sam = find_sam_hive(windows_mount).with_context(|| {
        format!(
            "Could not find a SAM hive under {} (is this a mounted Windows volume?)",
            windows_mount.display()
        )
    })?;

    let output = Command::new("chntpw")
        .arg("-l")
        .arg(&sam)
        .output()
        .context("Failed to execute chntpw (is it installed?)")?;

    // chntpw prints the listing to stdout even on a zero exit.
    let stdout = String::from_utf8_lossy(&output.stdout);
    let accounts = parse_chntpw_userlist(&stdout);
    if accounts.is_empty() && !output.status.success() {
        bail!(
            "chntpw -l failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(accounts)
}

#[cfg(not(target_os = "linux"))]
pub fn list_windows_accounts(_windows_mount: &Path) -> Result<Vec<WindowsAccount>> {
    bail!("Windows account listing is only supported on Linux");
}

// ──────────────────────────────────────────────────────────────────────────────
// Windows password clear
// ──────────────────────────────────────────────────────────────────────────────

/// The scripted keystrokes fed to `chntpw -u <user> <SAM>` to clear a password.
///
/// chntpw's interactive "User Edit Menu" uses:
/// * `1` — Clear (blank) user password
/// * `q` — quit (then it asks to write hive changes)
/// * `y` — confirm write
pub fn chntpw_clear_script() -> &'static str {
    "1\nq\ny\n"
}

/// Did a scripted `chntpw` run actually write the modified hive?
///
/// chntpw exits non-zero (2) even after a successful edit, so the exit code
/// can't be trusted. A successful write ends with a line like
/// `0  <…/SAM> - OK`; a failed write prints `- FAILED`.
pub fn chntpw_write_succeeded(stdout: &str) -> bool {
    stdout.contains("Write hive files")
        && stdout.lines().any(|l| l.trim_end().ends_with("> - OK"))
        && !stdout.contains("FAILED")
}

/// Clear (blank) the password of a local Windows account.
///
/// Operates on the mounted volume's SAM hive via `chntpw`. The volume must be
/// mounted **read-write**. SAM and SYSTEM are backed up first; see
/// [`clear_windows_password_with_backup`].
pub fn clear_windows_password(windows_mount: &Path, username: &str) -> Result<()> {
    clear_windows_password_with_backup(windows_mount, username).map(|_| ())
}

/// Clear a Windows account password, first backing up the SAM and SYSTEM
/// hives to `<hive>.ironkey-backup-<UTC>` siblings. Audit events are recorded.
#[cfg(target_os = "linux")]
pub fn clear_windows_password_with_backup(
    windows_mount: &Path,
    username: &str,
) -> Result<PasswordResetOutcome> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let sam = find_sam_hive(windows_mount).with_context(|| {
        format!(
            "Could not find a SAM hive under {}",
            windows_mount.display()
        )
    })?;

    let mut outcome = PasswordResetOutcome::default();
    outcome.backups.push(backup_file(&sam)?);
    if let Some(system) = find_system_hive(windows_mount) {
        outcome.backups.push(backup_file(&system)?);
    }

    let mut child = Command::new("chntpw")
        .arg("-u")
        .arg(username)
        .arg(&sam)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Failed to spawn chntpw (is it installed?)")?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(chntpw_clear_script().as_bytes())
            .context("Writing chntpw script to stdin")?;
    }

    let output = child
        .wait_with_output()
        .context("Waiting for chntpw to finish")?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let success = chntpw_write_succeeded(&stdout);
    crate::audit::record_default(
        "pwreset_windows_clear",
        serde_json::json!({
            "mount": windows_mount.display().to_string(),
            "sam": sam.display().to_string(),
            "username": username,
            "success": success,
            "backups": outcome.backups.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
        }),
    );
    if !success {
        let tail: Vec<&str> = stdout.lines().rev().take(4).collect();
        bail!(
            "chntpw did not write the SAM hive for {} (exit {}): {} {}",
            username,
            output.status,
            tail.into_iter().rev().collect::<Vec<_>>().join(" | "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    log::info!("Cleared Windows password for account '{}'", username);
    Ok(outcome)
}

#[cfg(not(target_os = "linux"))]
pub fn clear_windows_password_with_backup(
    _windows_mount: &Path,
    _username: &str,
) -> Result<PasswordResetOutcome> {
    bail!("Windows password clear is only supported on Linux");
}

// ──────────────────────────────────────────────────────────────────────────────
// Linux password reset
// ──────────────────────────────────────────────────────────────────────────────

/// Build the single line of input `chpasswd` expects on stdin.
pub fn chpasswd_input(username: &str, new_password: &str) -> String {
    format!("{}:{}\n", username, new_password)
}

/// Rewrite the contents of an `/etc/shadow` file so that `username`'s password
/// field is blank (i.e. the account has no password).
///
/// Returns the new file contents. Errors if the user is not present.
pub fn clear_shadow_password_field(contents: &str, username: &str) -> Result<String> {
    let mut found = false;
    let mut out = String::with_capacity(contents.len());
    // Preserve a trailing newline only if the original had one.
    let ends_with_newline = contents.ends_with('\n');
    let line_count = contents.lines().count();
    for (i, line) in contents.lines().enumerate() {
        let mut fields: Vec<&str> = line.split(':').collect();
        if fields.first() == Some(&username) && fields.len() >= 2 {
            fields[1] = "";
            out.push_str(&fields.join(":"));
            found = true;
        } else {
            out.push_str(line);
        }
        if i + 1 < line_count || ends_with_newline {
            out.push('\n');
        }
    }
    if !found {
        bail!("User '{}' not found in shadow file", username);
    }
    Ok(out)
}

/// Reset a Linux local account's password on a mounted root filesystem.
///
/// * `Some(password)` — `chroot` into `linux_root_mount` and pipe
///   `username:password` to `chpasswd` (so hashing honours the target system's
///   policy).
/// * `None` — blank the password directly by editing `<mount>/etc/shadow`.
///
/// `/etc/shadow` is backed up first; see [`reset_linux_password_with_backup`].
pub fn reset_linux_password(
    linux_root_mount: &Path,
    username: &str,
    new_password: Option<&str>,
) -> Result<()> {
    reset_linux_password_with_backup(linux_root_mount, username, new_password).map(|_| ())
}

/// Like [`reset_linux_password`], returning the `/etc/shadow` backup path
/// (`shadow.ironkey-backup-<UTC>`). The password itself is never logged.
pub fn reset_linux_password_with_backup(
    linux_root_mount: &Path,
    username: &str,
    new_password: Option<&str>,
) -> Result<PasswordResetOutcome> {
    match new_password {
        Some(password) => {
            let shadow = linux_root_mount.join("etc").join("shadow");
            if !shadow.exists() {
                bail!(
                    "{} does not look like a Linux root (no etc/shadow)",
                    linux_root_mount.display()
                );
            }
            let outcome = PasswordResetOutcome {
                backups: vec![backup_file(&shadow)?],
            };
            let result = chroot_chpasswd(linux_root_mount, username, password);
            audit_linux_reset(
                linux_root_mount,
                username,
                "chpasswd",
                result.is_ok(),
                &outcome,
            );
            result.map(|_| outcome)
        }
        None => blank_shadow_password(linux_root_mount, username),
    }
}

/// Blank `username`'s password in `<mount>/etc/shadow`, after backing the file
/// up. Pure filesystem operation (no external tools).
pub fn blank_shadow_password(
    linux_root_mount: &Path,
    username: &str,
) -> Result<PasswordResetOutcome> {
    let shadow = linux_root_mount.join("etc").join("shadow");
    let contents = std::fs::read_to_string(&shadow)
        .with_context(|| format!("Reading {}", shadow.display()))?;
    // Validate before touching anything so a missing user leaves no backup.
    let updated = clear_shadow_password_field(&contents, username)?;
    let outcome = PasswordResetOutcome {
        backups: vec![backup_file(&shadow)?],
    };
    let result =
        std::fs::write(&shadow, updated).with_context(|| format!("Writing {}", shadow.display()));
    audit_linux_reset(
        linux_root_mount,
        username,
        "shadow_blank",
        result.is_ok(),
        &outcome,
    );
    result?;
    log::info!("Blanked Linux password for '{}' via /etc/shadow", username);
    Ok(outcome)
}

fn audit_linux_reset(
    mount: &Path,
    username: &str,
    method: &str,
    success: bool,
    outcome: &PasswordResetOutcome,
) {
    crate::audit::record_default(
        "pwreset_linux",
        serde_json::json!({
            "mount": mount.display().to_string(),
            "username": username,
            "method": method,
            "success": success,
            "backups": outcome.backups.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
        }),
    );
}

#[cfg(target_os = "linux")]
fn chroot_chpasswd(linux_root_mount: &Path, username: &str, password: &str) -> Result<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    if !linux_root_mount.join("etc").join("shadow").exists() {
        bail!(
            "{} does not look like a Linux root (no etc/shadow)",
            linux_root_mount.display()
        );
    }

    let mut child = Command::new("chroot")
        .arg(linux_root_mount)
        .arg("chpasswd")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Failed to spawn chroot chpasswd")?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(chpasswd_input(username, password).as_bytes())
            .context("Writing credentials to chpasswd")?;
    }

    let output = child
        .wait_with_output()
        .context("Waiting for chpasswd to finish")?;
    if !output.status.success() {
        bail!(
            "chpasswd failed for {}: {}",
            username,
            String::from_utf8_lossy(&output.stderr)
        );
    }
    log::info!(
        "Reset Linux password for '{}' via chroot chpasswd",
        username
    );
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn chroot_chpasswd(_linux_root_mount: &Path, _username: &str, _password: &str) -> Result<()> {
    bail!("chroot chpasswd is only supported on Linux");
}

// ──────────────────────────────────────────────────────────────────────────────
// Tests
// ──────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_userlist_basic() {
        let out = "\
chntpw version 1.00
| RID -|---------- Username ------------| Admin? |- Lock? --|
| 01f4 | Administrator                  | ADMIN  | dis/lock |
| 01f5 | Guest                          |        | dis/lock |
| 03e8 | ari                            | ADMIN  |          |
";
        let accounts = parse_chntpw_userlist(out);
        assert_eq!(accounts.len(), 3);
        assert_eq!(accounts[0].username, "Administrator");
        assert_eq!(accounts[0].rid, "01f4");
        assert!(accounts[0].admin);
        assert!(accounts[0].locked_or_disabled);

        assert_eq!(accounts[1].username, "Guest");
        assert!(!accounts[1].admin);

        assert_eq!(accounts[2].username, "ari");
        assert!(accounts[2].admin);
        assert!(!accounts[2].locked_or_disabled);
    }

    #[test]
    fn parse_userlist_ignores_noise() {
        let out = "random text\nno pipes here\n";
        assert!(parse_chntpw_userlist(out).is_empty());
    }

    #[test]
    fn chntpw_success_detected_from_output_not_exit_code() {
        // Real chntpw 1.00 transcript tail (it exits 2 here).
        let ok = " 1 - Clear (blank) user password\nSelect: [q] > \nHives that have changed:\n #  Name\n 0  </mnt/w/Windows/System32/config/SAM>\nWrite hive files? (y/n) [n] :  0  </mnt/w/Windows/System32/config/SAM> - OK\n";
        assert!(chntpw_write_succeeded(ok));
        let failed =
            "Write hive files? (y/n) [n] :  0  </mnt/w/SAM> - FAILED!! (Read-only file system)\n";
        assert!(!chntpw_write_succeeded(failed));
        assert!(!chntpw_write_succeeded("Select: [q] > \n"));
    }

    #[test]
    fn chpasswd_input_format() {
        assert_eq!(chpasswd_input("root", "hunter2"), "root:hunter2\n");
    }

    #[test]
    fn clear_shadow_blanks_field() {
        let shadow = "root:$6$abc$def:19000:0:99999:7:::\nari:$6$xyz$uvw:19000:0:99999:7:::\n";
        let out = clear_shadow_password_field(shadow, "ari").unwrap();
        assert!(out.contains("ari::19000:0:99999:7:::"));
        // root untouched
        assert!(out.contains("root:$6$abc$def:"));
        // trailing newline preserved
        assert!(out.ends_with('\n'));
    }

    #[test]
    fn clear_shadow_missing_user_errors() {
        let shadow = "root:x:19000:0:99999:7:::\n";
        assert!(clear_shadow_password_field(shadow, "nobody").is_err());
    }

    fn temp_root(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("ironkey-pwreset-test-{tag}-{nanos}"));
        std::fs::create_dir_all(root.join("etc")).unwrap();
        root
    }

    #[test]
    fn backup_path_format() {
        let p = backup_path_for(Path::new("/mnt/etc/shadow"), "20261225T120000Z");
        assert_eq!(
            p,
            PathBuf::from("/mnt/etc/shadow.ironkey-backup-20261225T120000Z")
        );
    }

    #[test]
    fn blank_shadow_backs_up_original() {
        let root = temp_root("blank");
        let shadow = root.join("etc/shadow");
        let original = "root:$6$abc$def:19000:0:99999:7:::\nari:$6$xyz$uvw:19000:0:99999:7:::\n";
        std::fs::write(&shadow, original).unwrap();

        let outcome = blank_shadow_password(&root, "ari").unwrap();
        let backup = outcome.backup_path().unwrap();
        assert_eq!(backup.parent(), shadow.parent());
        assert!(backup
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("shadow.ironkey-backup-"));
        assert_eq!(std::fs::read_to_string(backup).unwrap(), original);
        assert!(std::fs::read_to_string(&shadow)
            .unwrap()
            .contains("ari::19000"));

        // A second backup in the same second must not overwrite the first.
        let second = backup_file(&shadow).unwrap();
        assert_ne!(second, backup);
        assert_eq!(std::fs::read_to_string(backup).unwrap(), original);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn blank_shadow_missing_user_leaves_no_backup() {
        let root = temp_root("missing");
        std::fs::write(root.join("etc/shadow"), "root:x:1:0:99999:7:::\n").unwrap();
        assert!(blank_shadow_password(&root, "nobody").is_err());
        let count = std::fs::read_dir(root.join("etc")).unwrap().count();
        assert_eq!(count, 1);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn clear_script_is_stable() {
        assert_eq!(chntpw_clear_script(), "1\nq\ny\n");
    }
}
