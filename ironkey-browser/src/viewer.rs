//! File content viewer: plain text, hex dump, metadata.

use anyhow::{Context, Result};
use std::io::Read;
use std::path::Path;

/// How to view a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewMode {
    /// Plain text (UTF-8)
    Text,
    /// Hex dump with ASCII column
    Hex,
    /// Binary blob (no rendering)
    Binary,
}

/// A chunk of viewed file content.
#[derive(Debug, Clone)]
pub struct ViewedContent {
    pub mode: ViewMode,
    /// Plain text content (for Text mode)
    pub text: Option<String>,
    /// Hex dump lines (for Hex mode): (offset, hex_part, ascii_part)
    pub hex_lines: Vec<HexLine>,
    /// Total file size in bytes
    pub file_size: u64,
    /// How many bytes were actually read
    pub bytes_read: usize,
    /// Whether the file was truncated (more bytes available)
    pub truncated: bool,
}

/// A single line of a hex dump.
#[derive(Debug, Clone)]
pub struct HexLine {
    pub offset: u64,
    pub bytes: Vec<u8>,
}

impl HexLine {
    /// Returns the hex representation, e.g. "48 65 6C 6C 6F"
    pub fn hex_str(&self) -> String {
        self.bytes
            .iter()
            .map(|b| format!("{:02X}", b))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Returns the ASCII representation, replacing non-printable with '.'
    pub fn ascii_str(&self) -> String {
        self.bytes
            .iter()
            .map(|&b| {
                if b.is_ascii_graphic() || b == b' ' {
                    b as char
                } else {
                    '.'
                }
            })
            .collect()
    }
}

/// Maximum bytes to read in one view operation (prevents RAM exhaustion).
const MAX_VIEW_BYTES: usize = 512 * 1024; // 512 KiB

/// Read and render file content for the viewer panel.
pub fn view_file(path: &Path) -> Result<ViewedContent> {
    let meta = std::fs::metadata(path).with_context(|| format!("Stat {}", path.display()))?;
    let file_size = meta.len();

    let f = std::fs::File::open(path).with_context(|| format!("Opening {}", path.display()))?;

    // Read at most MAX_VIEW_BYTES regardless of the reported size. Using a
    // length-limited reader + read_to_end avoids two bugs: a single `read()`
    // can return a short count (leaving most of the buffer unfilled), and the
    // reported size can be wrong or zero for special files (block devices,
    // procfs). The cap guarantees we never allocate more than MAX_VIEW_BYTES,
    // so opening a 100 GB file cannot exhaust memory.
    let mut buf = Vec::new();
    let mut limited = f.take(MAX_VIEW_BYTES as u64);
    let bytes_read = limited
        .read_to_end(&mut buf)
        .with_context(|| format!("Reading {}", path.display()))?;

    // We treat the view as truncated whenever we stopped at the cap; there may
    // be more data beyond it.
    let truncated = bytes_read >= MAX_VIEW_BYTES || file_size > bytes_read as u64;

    // Decide render mode
    if is_text_content(&buf) {
        let text = String::from_utf8_lossy(&buf).to_string();
        Ok(ViewedContent {
            mode: ViewMode::Text,
            text: Some(text),
            hex_lines: Vec::new(),
            file_size,
            bytes_read,
            truncated,
        })
    } else {
        let hex_lines = build_hex_dump(&buf);
        Ok(ViewedContent {
            mode: ViewMode::Hex,
            text: None,
            hex_lines,
            file_size,
            bytes_read,
            truncated,
        })
    }
}

/// Returns `true` if the buffer looks like UTF-8 text (heuristic: <5% non-ASCII).
fn is_text_content(buf: &[u8]) -> bool {
    if buf.is_empty() {
        return true;
    }
    // Check for null bytes (binary indicator)
    if buf.contains(&0) {
        return false;
    }
    // Count high-bytes
    let non_ascii = buf.iter().filter(|&&b| b > 0x7E).count();
    let ratio = non_ascii as f64 / buf.len() as f64;
    // Also try UTF-8 parsing
    std::str::from_utf8(buf).is_ok() && ratio < 0.10
}

/// Build a hex dump from raw bytes (16 bytes per line).
fn build_hex_dump(buf: &[u8]) -> Vec<HexLine> {
    buf.chunks(16)
        .enumerate()
        .map(|(i, chunk)| HexLine {
            offset: (i * 16) as u64,
            bytes: chunk.to_vec(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_line_rendering() {
        let line = HexLine {
            offset: 0,
            bytes: vec![0x48, 0x65, 0x6C, 0x6C, 0x6F],
        };
        assert_eq!(line.hex_str(), "48 65 6C 6C 6F");
        assert_eq!(line.ascii_str(), "Hello");
    }

    #[test]
    fn hex_line_non_printable() {
        let line = HexLine {
            offset: 0,
            bytes: vec![0x00, 0x01, 0x41],
        };
        assert_eq!(line.ascii_str(), "..A");
    }

    #[test]
    fn text_detection() {
        assert!(is_text_content(b"hello world\n"));
        assert!(!is_text_content(b"\x00\x01\x02\x03"));
    }

    #[test]
    fn view_text_file() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("hello.txt");
        std::fs::write(&f, b"hello ironkey\n").unwrap();

        let content = view_file(&f).unwrap();
        assert_eq!(content.mode, ViewMode::Text);
        assert_eq!(content.text.as_deref(), Some("hello ironkey\n"));
        assert_eq!(content.file_size, 14);
        assert!(!content.truncated);
    }

    #[test]
    fn view_binary_file_uses_hex() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("blob.bin");
        std::fs::write(&f, [0x00, 0x01, 0x02, 0xFF, 0x41]).unwrap();

        let content = view_file(&f).unwrap();
        assert_eq!(content.mode, ViewMode::Hex);
        assert!(content.text.is_none());
        assert!(!content.hex_lines.is_empty());
    }

    #[test]
    fn view_caps_bytes_read_and_marks_truncated() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("big.bin");
        // One byte larger than the cap.
        let data = vec![0x41u8; MAX_VIEW_BYTES + 1];
        std::fs::write(&f, &data).unwrap();

        let content = view_file(&f).unwrap();
        // Never read (or allocate) more than the cap, even for a bigger file.
        assert_eq!(content.bytes_read, MAX_VIEW_BYTES);
        assert!(content.truncated);
        assert_eq!(content.file_size, (MAX_VIEW_BYTES + 1) as u64);
    }

    #[test]
    fn view_missing_file_is_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(view_file(&dir.path().join("absent")).is_err());
    }
}
