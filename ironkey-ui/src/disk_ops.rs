//! Background disk operations (wipe, clone, format, new partition table).
//!
//! Every destructive block-device operation runs on a dedicated OS thread so the
//! iced UI thread (and the async executor) is never blocked. Progress and the
//! final result are streamed back as [`DiskOpEvent`]s via [`spawn_disk_op`].

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use iced::futures::channel::mpsc;
use iced::Task;

use crate::app::Message;

/// Literal the user must type before any destructive operation runs.
pub const CONFIRM_WORD: &str = "CONFIRM";

/// Returns true when the typed confirmation text authorises the operation.
pub fn is_confirmed(text: &str) -> bool {
    text == CONFIRM_WORD
}

/// Progress / completion events emitted by a background disk operation.
#[derive(Debug, Clone)]
pub enum DiskOpEvent {
    Progress {
        fraction: f32,
        rate_bps: u64,
        eta_secs: Option<u64>,
    },
    /// Final outcome: `Ok(summary)` or `Err(error message)`.
    Finished(Result<String, String>),
}

/// Sink handed to the worker closure for reporting progress.
pub struct ProgressSink(mpsc::UnboundedSender<DiskOpEvent>);

impl ProgressSink {
    pub fn report(&self, fraction: f32, rate_bps: u64, eta_secs: Option<u64>) {
        let _ = self.0.unbounded_send(DiskOpEvent::Progress {
            fraction: fraction.clamp(0.0, 1.0),
            rate_bps,
            eta_secs,
        });
    }
}

/// Run `work` on a dedicated thread, streaming its progress and final result
/// back to the UI as `Message::DiskOp` events.
pub fn spawn_disk_op<F>(work: F) -> Task<Message>
where
    F: FnOnce(&ProgressSink) -> anyhow::Result<String> + Send + 'static,
{
    let (tx, rx) = mpsc::unbounded();
    let spawned = std::thread::Builder::new()
        .name("ironkey-disk-op".into())
        .spawn(move || {
            let sink = ProgressSink(tx);
            let result = work(&sink).map_err(|e| format!("{:#}", e));
            let _ = sink.0.unbounded_send(DiskOpEvent::Finished(result));
        });
    if let Err(e) = spawned {
        return Task::done(Message::DiskOp(DiskOpEvent::Finished(Err(format!(
            "Could not start worker thread: {}",
            e
        )))));
    }
    Task::run(rx, Message::DiskOp)
}

// ──────────────────────────────────────────────────────────────────────────────
// Clone target validation (pure)
// ──────────────────────────────────────────────────────────────────────────────

/// Where a clone should be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloneTarget {
    /// Raw block device, e.g. `/dev/sdc1`.
    Device(PathBuf),
    /// Regular image file, e.g. `/mnt/evidence/sda1.img`.
    Image(PathBuf),
}

impl CloneTarget {
    pub fn path(&self) -> &Path {
        match self {
            CloneTarget::Device(p) | CloneTarget::Image(p) => p,
        }
    }
}

/// Validate a user-entered clone destination for source partition
/// `source_dev` (short kernel name such as `sda1`).
///
/// `source_mountpoint` is where the source is mounted (if it is), used to
/// refuse writing an image onto the very filesystem being cloned.
///
/// This is a pure function: it does not touch the filesystem. Runtime checks
/// (device exists, dest mounted, size) happen separately.
pub fn validate_clone_target(
    source_dev: &str,
    dest: &str,
    source_mountpoint: Option<&Path>,
) -> Result<CloneTarget, String> {
    let dest = dest.trim();
    if dest.is_empty() {
        return Err("Enter a destination device (/dev/…) or image file path".into());
    }
    if dest.contains('\0') {
        return Err("Destination contains a NUL byte".into());
    }
    let path = Path::new(dest);
    if !path.is_absolute() {
        return Err("Destination must be an absolute path".into());
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("Destination must not contain '..'".into());
    }
    if dest.ends_with('/') {
        return Err("Destination must be a file or device, not a directory".into());
    }

    if let Some(name) = dest.strip_prefix("/dev/") {
        if name.is_empty() || name.contains('/') || name.starts_with('-') {
            return Err(format!("{} is not a valid block device path", dest));
        }
        if name == source_dev {
            return Err("Destination is the same device as the source".into());
        }
        if name == crate::app::drive_name_from_partition(source_dev) {
            return Err(format!(
                "Destination /dev/{} is the disk that contains the source /dev/{}",
                name, source_dev
            ));
        }
        return Ok(CloneTarget::Device(path.to_path_buf()));
    }

    if dest == "/dev" {
        return Err("Destination must be a file or device, not a directory".into());
    }
    if let Some(mp) = source_mountpoint {
        if mp != Path::new("/") && path.starts_with(mp) {
            return Err(format!(
                "Image would be written onto the source filesystem ({})",
                mp.display()
            ));
        }
    }
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if file_name.is_empty() || file_name.starts_with('-') {
        return Err("Destination image file name is invalid".into());
    }
    Ok(CloneTarget::Image(path.to_path_buf()))
}

/// Mapfile path for a ddrescue run. Images keep their mapfile alongside
/// (`foo.img` -> `foo.img.map`); device targets put it under `/tmp`.
pub fn ddrescue_mapfile(source_dev: &str, target: &CloneTarget) -> PathBuf {
    match target {
        CloneTarget::Image(p) => {
            let mut s = p.as_os_str().to_os_string();
            s.push(".map");
            PathBuf::from(s)
        }
        CloneTarget::Device(p) => {
            let dst = p.file_name().and_then(|n| n.to_str()).unwrap_or("dest");
            PathBuf::from(format!("/tmp/ironkey-clone-{}-to-{}.map", source_dev, dst))
        }
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Workers (run on the background thread)
// ──────────────────────────────────────────────────────────────────────────────

/// Single-pass zero-fill wipe of `device` (after clearing signatures).
pub fn run_wipe(device: &Path, sink: &ProgressSink) -> anyhow::Result<String> {
    ironkey_drives::ops::ensure_not_in_use(device)?;
    // Clear filesystem / RAID / partition-table signatures first (best effort;
    // the zero pass below overwrites them anyway).
    match Command::new("wipefs").arg("-a").arg(device).status() {
        Ok(s) if !s.success() => log::warn!("wipefs -a {} exited with {}", device.display(), s),
        Err(e) => log::warn!("wipefs unavailable: {}", e),
        _ => {}
    }
    ironkey_drives::ops::wipe_partition(device, ironkey_drives::WipeMode::Zeros, |p| {
        sink.report(p.fraction(), p.rate_bps, p.eta_secs)
    })?;
    Ok(format!("Wiped {} (zero fill, synced)", device.display()))
}

/// Clone `/dev/<source_dev>` to `target`, preferring ddrescue and falling back
/// to a plain block copy when ddrescue is not installed.
pub fn run_clone(
    source_dev: &str,
    source_size: u64,
    target: &CloneTarget,
    sink: &ProgressSink,
) -> anyhow::Result<String> {
    let source = PathBuf::from(format!("/dev/{}", source_dev));
    let dest = target.path();
    if let CloneTarget::Device(d) = target {
        ironkey_drives::ops::ensure_not_in_use(d)?;
    } else if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let mapfile = ddrescue_mapfile(source_dev, target);
    match target {
        // The map is named after the devices, not the disks. Left over from an
        // earlier clone, it would make ddrescue consider this one finished and
        // copy nothing.
        CloneTarget::Device(_) => match std::fs::remove_file(&mapfile) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                anyhow::bail!("Could not remove the old {}: {e}", mapfile.display())
            }
            _ => {}
        },
        CloneTarget::Image(_) => {
            for p in [dest, mapfile.as_path()] {
                if p.exists() {
                    anyhow::bail!("{} already exists; choose another name", p.display());
                }
            }
        }
    }
    let args = ironkey_recovery::recover::build_ddrescue_args(&source, dest, &mapfile);
    let spawned = Command::new("ddrescue")
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();

    let mut child = match spawned {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            log::warn!("ddrescue not found; falling back to block copy");
            return clone_fallback(&source, target, sink);
        }
        Err(e) => return Err(anyhow::anyhow!("Failed to start ddrescue: {}", e)),
    };

    // Drain stderr concurrently so a chatty child can never block on a full pipe.
    let stderr = child.stderr.take();
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = stderr {
            let _ = e.read_to_string(&mut s);
        }
        s
    });

    // ddrescue redraws its status with '\r', so split on both '\r' and '\n'.
    if let Some(mut out) = child.stdout.take() {
        let mut buf = [0u8; 4096];
        let mut line = Vec::new();
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 {
                break;
            }
            for &b in &buf[..n] {
                if b == b'\n' || b == b'\r' {
                    let l = String::from_utf8_lossy(&line);
                    if let Some(p) =
                        ironkey_recovery::recover::parse_ddrescue_progress(&l, source_size)
                    {
                        sink.report(p.fraction, 0, None);
                    }
                    line.clear();
                } else {
                    line.push(b);
                }
            }
        }
    }

    let status = child.wait()?;
    let stderr_text = err_reader.join().unwrap_or_default();
    if !status.success() {
        anyhow::bail!("ddrescue exited with {}: {}", status, stderr_text.trim());
    }
    let unread = ironkey_recovery::recover::unread_bytes(&mapfile);
    if unread > 0 {
        anyhow::bail!(
            "{unread} bytes of {} could not be read; the rest was cloned to {} (mapfile {})",
            source.display(),
            dest.display(),
            mapfile.display()
        );
    }
    Ok(format!(
        "Cloned {} -> {} with ddrescue (mapfile {})",
        source.display(),
        dest.display(),
        mapfile.display()
    ))
}

fn clone_fallback(
    source: &Path,
    target: &CloneTarget,
    sink: &ProgressSink,
) -> anyhow::Result<String> {
    match target {
        CloneTarget::Device(d) => {
            ironkey_drives::ops::clone_partition(source, d, |p| {
                sink.report(p.fraction(), p.rate_bps, p.eta_secs)
            })?;
            Ok(format!(
                "Cloned {} -> {} (block copy)",
                source.display(),
                d.display()
            ))
        }
        CloneTarget::Image(img) => {
            let status = Command::new("dd")
                .arg(format!("if={}", source.display()))
                .arg(format!("of={}", img.display()))
                .args(["bs=4M", "conv=fsync,noerror,sync", "status=none"])
                .status()
                .map_err(|e| anyhow::anyhow!("Failed to start dd: {}", e))?;
            if !status.success() {
                anyhow::bail!("dd exited with {}", status);
            }
            sink.report(1.0, 0, None);
            Ok(format!(
                "Imaged {} -> {} (dd)",
                source.display(),
                img.display()
            ))
        }
    }
}

/// Create a fresh GPT label on `/dev/<drive>` with parted.
pub fn run_new_table(drive: &str) -> anyhow::Result<String> {
    let dev = format!("/dev/{}", drive);
    ironkey_drives::ops::ensure_not_in_use(Path::new(&dev))?;
    let out = Command::new("parted")
        .args(["--script", &dev, "mklabel", "gpt"])
        .output()
        .map_err(|e| anyhow::anyhow!("Failed to run parted: {}", e))?;
    if !out.status.success() {
        anyhow::bail!(
            "parted failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(format!("New GPT partition table created on {}", dev))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirm_word_must_match_exactly() {
        assert!(is_confirmed("CONFIRM"));
        assert!(!is_confirmed("confirm"));
        assert!(!is_confirmed(" CONFIRM"));
        assert!(!is_confirmed(""));
    }

    #[test]
    fn clone_rejects_empty_relative_and_traversal() {
        assert!(validate_clone_target("sda1", "", None).is_err());
        assert!(validate_clone_target("sda1", "   ", None).is_err());
        assert!(validate_clone_target("sda1", "image.img", None).is_err());
        assert!(validate_clone_target("sda1", "/mnt/../dev/sda1", None).is_err());
        assert!(validate_clone_target("sda1", "/mnt/out/", None).is_err());
        assert!(validate_clone_target("sda1", "/dev", None).is_err());
        assert!(validate_clone_target("sda1", "/dev/", None).is_err());
    }

    #[test]
    fn clone_rejects_same_device_and_parent_disk() {
        assert!(validate_clone_target("sda1", "/dev/sda1", None).is_err());
        assert!(validate_clone_target("sda1", " /dev/sda1 ", None).is_err());
        assert!(validate_clone_target("sda1", "/dev/sda", None).is_err());
        assert!(validate_clone_target("nvme0n1p2", "/dev/nvme0n1", None).is_err());
        assert!(validate_clone_target("sda1", "/dev/-rf", None).is_err());
        assert!(validate_clone_target("sda1", "/dev/disk/by-id/x", None).is_err());
    }

    #[test]
    fn clone_accepts_other_device() {
        assert_eq!(
            validate_clone_target("sda1", "/dev/sdb1", None),
            Ok(CloneTarget::Device(PathBuf::from("/dev/sdb1")))
        );
        assert_eq!(
            validate_clone_target("sda1", "/dev/sda2", None),
            Ok(CloneTarget::Device(PathBuf::from("/dev/sda2")))
        );
    }

    #[test]
    fn clone_image_paths() {
        assert_eq!(
            validate_clone_target("sda1", "/mnt/evidence/sda1.img", None),
            Ok(CloneTarget::Image(PathBuf::from("/mnt/evidence/sda1.img")))
        );
        // Refuse writing the image onto the source's own filesystem.
        let mp = Path::new("/mnt/ironkey/sda1");
        assert!(validate_clone_target("sda1", "/mnt/ironkey/sda1/img.dd", Some(mp)).is_err());
        assert!(validate_clone_target("sda1", "/mnt/other/img.dd", Some(mp)).is_ok());
    }

    #[test]
    fn mapfile_locations() {
        let img = CloneTarget::Image(PathBuf::from("/mnt/e/sda1.img"));
        assert_eq!(
            ddrescue_mapfile("sda1", &img),
            PathBuf::from("/mnt/e/sda1.img.map")
        );
        let dev = CloneTarget::Device(PathBuf::from("/dev/sdb1"));
        assert_eq!(
            ddrescue_mapfile("sda1", &dev),
            PathBuf::from("/tmp/ironkey-clone-sda1-to-sdb1.map")
        );
    }
}
