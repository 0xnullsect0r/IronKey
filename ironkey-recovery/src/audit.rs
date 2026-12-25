//! Append-only JSON-lines audit log of acquisitions and modifying operations.
//!
//! Each call to [`AuditLog::record`] appends exactly one line:
//!
//! ```text
//! {"ts":"2026-12-25T12:00:00.123Z","event":"ddrescue_acquire","host":"ironkey","pid":1234,"fields":{...}}
//! ```
//!
//! IronKey boots a stateless live OS, so the default location
//! (`/var/log/ironkey`, or `$IRONKEY_AUDIT_DIR`) is lost on reboot unless that
//! directory is backed by persistent storage. Use [`AuditLog::export_to`] to
//! copy the log next to recovered evidence before shutting down.

use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Environment variable overriding the audit directory.
pub const AUDIT_DIR_ENV: &str = "IRONKEY_AUDIT_DIR";
/// Default audit directory on the live system.
pub const DEFAULT_AUDIT_DIR: &str = "/var/log/ironkey";
/// File name of the log inside the audit directory.
pub const AUDIT_FILE_NAME: &str = "audit.jsonl";

/// Current UTC time as RFC 3339 with millisecond precision (`...Z`).
pub fn utc_now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Current UTC time in a filename-safe compact form, e.g. `20261225T120000Z`.
pub fn utc_stamp() -> String {
    chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string()
}

/// Handle to an append-only audit log file.
#[derive(Debug, Clone)]
pub struct AuditLog {
    path: PathBuf,
}

impl AuditLog {
    /// Open (creating if necessary) `dir/audit.jsonl`.
    pub fn open_in(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("Creating audit dir {}", dir.display()))?;
        let path = dir.join(AUDIT_FILE_NAME);
        // Touch the file now so permission problems surface at open time.
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("Opening audit log {}", path.display()))?;
        Ok(Self { path })
    }

    /// The directory [`open_default`](Self::open_default) uses:
    /// `$IRONKEY_AUDIT_DIR` if set and non-empty, else `/var/log/ironkey`.
    pub fn default_dir() -> PathBuf {
        match std::env::var_os(AUDIT_DIR_ENV) {
            Some(v) if !v.is_empty() => PathBuf::from(v),
            _ => PathBuf::from(DEFAULT_AUDIT_DIR),
        }
    }

    /// Open the log in [`default_dir`](Self::default_dir). If that is not
    /// writable (e.g. running unprivileged), falls back to
    /// `$TMPDIR/ironkey-audit` and logs a warning.
    pub fn open_default() -> Result<Self> {
        let dir = Self::default_dir();
        match Self::open_in(&dir) {
            Ok(log) => Ok(log),
            Err(e) => {
                let fallback = std::env::temp_dir().join("ironkey-audit");
                log::warn!(
                    "Audit dir {} unusable ({e:#}); falling back to {}",
                    dir.display(),
                    fallback.display()
                );
                Self::open_in(&fallback)
            }
        }
    }

    /// Path of the underlying JSON-lines file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Append one event. `fields` should be a JSON object (any value is
    /// accepted and stored under `"fields"`).
    pub fn record(&self, event: &str, fields: Value) -> Result<()> {
        let entry = json!({
            "ts": utc_now_rfc3339(),
            "event": event,
            "host": hostname(),
            "pid": std::process::id(),
            "fields": fields,
        });
        let mut line = serde_json::to_string(&entry)?;
        line.push('\n');
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .with_context(|| format!("Opening audit log {}", self.path.display()))?;
        // Single write of a complete line under O_APPEND keeps lines atomic.
        f.write_all(line.as_bytes())
            .with_context(|| format!("Appending to {}", self.path.display()))?;
        f.sync_data().ok();
        Ok(())
    }

    /// Read back every entry (malformed lines are skipped).
    pub fn entries(&self) -> Result<Vec<Value>> {
        let text = std::fs::read_to_string(&self.path)
            .with_context(|| format!("Reading {}", self.path.display()))?;
        Ok(text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect())
    }

    /// Copy the log into `dest_dir` as `ironkey-audit-<UTC>.jsonl` (e.g. next
    /// to recovered evidence on persistent media). Returns the copy's path.
    pub fn export_to(&self, dest_dir: &Path) -> Result<PathBuf> {
        std::fs::create_dir_all(dest_dir)
            .with_context(|| format!("Creating {}", dest_dir.display()))?;
        let dest = dest_dir.join(format!("ironkey-audit-{}.jsonl", utc_stamp()));
        std::fs::copy(&self.path, &dest).with_context(|| {
            format!("Copying {} -> {}", self.path.display(), dest.display())
        })?;
        Ok(dest)
    }
}

/// Best-effort: record `event` in the default audit log. Failures are logged
/// but never propagated, so auditing can't break a recovery operation.
pub fn record_default(event: &str, fields: Value) {
    match AuditLog::open_default().and_then(|l| l.record(event, fields)) {
        Ok(()) => {}
        Err(e) => log::warn!("Failed to write audit event '{event}': {e:#}"),
    }
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("ironkey-audit-test-{tag}-{nanos}"))
    }

    #[test]
    fn records_are_appended_as_json_lines() {
        let dir = temp_dir("append");
        let log = AuditLog::open_in(&dir).unwrap();
        log.record("first", json!({"a": 1})).unwrap();
        log.record("second", json!({"b": "x"})).unwrap();

        let text = std::fs::read_to_string(log.path()).unwrap();
        assert_eq!(text.lines().count(), 2);
        let entries = log.entries().unwrap();
        assert_eq!(entries[0]["event"], "first");
        assert_eq!(entries[0]["fields"]["a"], 1);
        assert_eq!(entries[1]["event"], "second");
        let ts = entries[0]["ts"].as_str().unwrap();
        assert!(ts.ends_with('Z'), "timestamp must be UTC: {ts}");
        assert!(chrono::DateTime::parse_from_rfc3339(ts).is_ok());

        // Re-opening appends rather than truncating.
        let again = AuditLog::open_in(&dir).unwrap();
        again.record("third", json!({})).unwrap();
        assert_eq!(again.entries().unwrap().len(), 3);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn export_copies_log() {
        let dir = temp_dir("export-src");
        let out = temp_dir("export-dst");
        let log = AuditLog::open_in(&dir).unwrap();
        log.record("acquire", json!({"src": "/dev/sdb"})).unwrap();
        let copy = log.export_to(&out).unwrap();
        assert!(copy.starts_with(&out));
        assert_eq!(
            std::fs::read(&copy).unwrap(),
            std::fs::read(log.path()).unwrap()
        );
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&out).ok();
    }

    #[test]
    fn stamp_is_filename_safe() {
        let s = utc_stamp();
        assert_eq!(s.len(), 16);
        assert!(s.ends_with('Z'));
        assert!(!s.contains(':'));
    }
}
