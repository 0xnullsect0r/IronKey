//! Evidence integrity: streaming SHA-256 + MD5 hashing and
//! `sha256sum`-compatible manifests.
//!
//! Hashing streams through a 1 MiB buffer so it works on multi-terabyte images
//! and raw block devices (`/dev/sdb`) without loading them into memory.

use anyhow::{Context, Result};
use md5::Md5;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Size of the streaming read buffer (1 MiB).
pub const HASH_BUF_SIZE: usize = 1024 * 1024;

/// Conventional manifest file name written alongside extracted evidence.
pub const MANIFEST_SHA256: &str = "MANIFEST.sha256";
/// MD5 companion manifest (`md5sum -c` compatible).
pub const MANIFEST_MD5: &str = "MANIFEST.md5";

/// Digests of a byte stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hashes {
    /// Lower-case hex SHA-256.
    pub sha256: String,
    /// Lower-case hex MD5.
    pub md5: String,
    /// Number of bytes hashed.
    pub bytes: u64,
}

/// Incremental SHA-256 + MD5 hasher, usable as a tee while copying.
#[derive(Default, Clone)]
pub struct MultiHasher {
    sha256: Sha256,
    md5: Md5,
    bytes: u64,
}

impl MultiHasher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, data: &[u8]) {
        self.sha256.update(data);
        self.md5.update(data);
        self.bytes += data.len() as u64;
    }

    pub fn finish(self) -> Hashes {
        Hashes {
            sha256: hex::encode(self.sha256.finalize()),
            md5: hex::encode(self.md5.finalize()),
            bytes: self.bytes,
        }
    }
}

/// Hash everything readable from `reader` (until EOF).
pub fn hash_reader<R: Read>(mut reader: R) -> Result<Hashes> {
    let mut hasher = MultiHasher::new();
    let mut buf = vec![0u8; HASH_BUF_SIZE];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e).context("Reading data to hash"),
        };
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finish())
}

/// Hash a file or block device by path.
pub fn hash_file(path: &Path) -> Result<Hashes> {
    let f = std::fs::File::open(path)
        .with_context(|| format!("Opening {} for hashing", path.display()))?;
    hash_reader(f).with_context(|| format!("Hashing {}", path.display()))
}

/// Copy `src` to `dst` while hashing the bytes read from `src`.
/// Permissions are copied best-effort. Returns the source hashes.
pub fn copy_and_hash(src: &Path, dst: &Path) -> Result<Hashes> {
    let mut input =
        std::fs::File::open(src).with_context(|| format!("Opening {}", src.display()))?;
    let mut output =
        std::fs::File::create(dst).with_context(|| format!("Creating {}", dst.display()))?;
    let mut hasher = MultiHasher::new();
    let mut buf = vec![0u8; HASH_BUF_SIZE];
    loop {
        let n = match input.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e).with_context(|| format!("Reading {}", src.display())),
        };
        hasher.update(&buf[..n]);
        output
            .write_all(&buf[..n])
            .with_context(|| format!("Writing {}", dst.display()))?;
    }
    output
        .sync_all()
        .with_context(|| format!("Syncing {}", dst.display()))?;
    if let Ok(meta) = input.metadata() {
        let _ = std::fs::set_permissions(dst, meta.permissions());
    }
    Ok(hasher.finish())
}

/// Escape a relative path the way GNU `sha256sum` does: paths containing a
/// backslash or newline get `\\` / `\n` escapes and the line is prefixed with
/// a backslash. Path separators are normalised to `/`.
fn escape_manifest_path(rel: &Path) -> (bool, String) {
    let s = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    if s.contains('\\') || s.contains('\n') || s.contains('\r') {
        let esc = s
            .replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\r', "\\r");
        (true, esc)
    } else {
        (false, s)
    }
}

/// Format one checksum line: `<hex>  <relpath>\n` (GNU coreutils text mode).
pub fn checksum_line(hex_digest: &str, rel: &Path) -> String {
    let (escaped, path) = escape_manifest_path(rel);
    format!(
        "{}{}  {}\n",
        if escaped { "\\" } else { "" },
        hex_digest,
        path
    )
}

/// Write a `sha256sum -c` compatible manifest of `entries` to `path`.
pub fn write_sha256_manifest(path: &Path, entries: &[(PathBuf, Hashes)]) -> Result<()> {
    let body: String = entries
        .iter()
        .map(|(rel, h)| checksum_line(&h.sha256, rel))
        .collect();
    std::fs::write(path, body).with_context(|| format!("Writing {}", path.display()))
}

/// Write a `md5sum -c` compatible manifest of `entries` to `path`.
pub fn write_md5_manifest(path: &Path, entries: &[(PathBuf, Hashes)]) -> Result<()> {
    let body: String = entries
        .iter()
        .map(|(rel, h)| checksum_line(&h.md5, rel))
        .collect();
    std::fs::write(path, body).with_context(|| format!("Writing {}", path.display()))
}

/// Re-hash every entry of a `sha256sum`-format manifest relative to `root`.
/// Returns the relative paths that are missing or do not match (empty = OK).
pub fn verify_sha256_manifest(root: &Path, manifest: &Path) -> Result<Vec<String>> {
    let text = std::fs::read_to_string(manifest)
        .with_context(|| format!("Reading {}", manifest.display()))?;
    let mut bad = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let (escaped, line) = match line.strip_prefix('\\') {
            Some(rest) => (true, rest),
            None => (false, line),
        };
        let Some((digest, path)) = line.split_once("  ") else {
            bad.push(line.to_string());
            continue;
        };
        let path = if escaped {
            path.replace("\\n", "\n")
                .replace("\\r", "\r")
                .replace("\\\\", "\\")
        } else {
            path.to_string()
        };
        match hash_file(&root.join(&path)) {
            Ok(h) if h.sha256.eq_ignore_ascii_case(digest) => {}
            _ => bad.push(path),
        }
    }
    Ok(bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const EMPTY_MD5: &str = "d41d8cd98f00b204e9800998ecf8427e";
    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const ABC_MD5: &str = "900150983cd24fb0d6963f7d28e17f72";

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!("ironkey-evidence-test-{tag}-{nanos}"));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn empty_vector() {
        let h = hash_reader(&b""[..]).unwrap();
        assert_eq!(h.sha256, EMPTY_SHA256);
        assert_eq!(h.md5, EMPTY_MD5);
        assert_eq!(h.bytes, 0);
    }

    #[test]
    fn abc_vector() {
        let h = hash_reader(&b"abc"[..]).unwrap();
        assert_eq!(h.sha256, ABC_SHA256);
        assert_eq!(h.md5, ABC_MD5);
        assert_eq!(h.bytes, 3);
    }

    #[test]
    fn multi_buffer_stream() {
        // 1,000,000 x 'a' is a standard NIST vector; make it span >1 buffer
        // by hashing it 3 times = 3,000,000 bytes vs one-shot digest.
        let data = vec![b'a'; 1_000_000];
        let h = hash_reader(&data[..]).unwrap();
        assert_eq!(
            h.sha256,
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
        assert_eq!(h.md5, "7707d6ae4e027c70eea2a935c2296f21");
        let big = vec![0x5au8; 3 * HASH_BUF_SIZE + 17];
        let streamed = hash_reader(&big[..]).unwrap();
        assert_eq!(streamed.sha256, hex::encode(Sha256::digest(&big)));
        assert_eq!(streamed.bytes, big.len() as u64);
    }

    #[test]
    fn file_and_copy_hash() {
        let dir = temp_dir("file");
        let src = dir.join("a.txt");
        std::fs::write(&src, b"abc").unwrap();
        assert_eq!(hash_file(&src).unwrap().sha256, ABC_SHA256);
        let dst = dir.join("b.txt");
        let h = copy_and_hash(&src, &dst).unwrap();
        assert_eq!(h.md5, ABC_MD5);
        assert_eq!(std::fs::read(&dst).unwrap(), b"abc");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn checksum_line_format_and_escape() {
        assert_eq!(
            checksum_line("abcd", Path::new("dir/file.txt")),
            "abcd  dir/file.txt\n"
        );
        assert_eq!(checksum_line("abcd", Path::new("a\nb")), "\\abcd  a\\nb\n");
    }

    #[test]
    fn manifest_roundtrip_detects_tamper() {
        let dir = temp_dir("manifest");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("x"), b"abc").unwrap();
        std::fs::write(dir.join("sub/y"), b"").unwrap();
        let entries = vec![
            (PathBuf::from("x"), hash_file(&dir.join("x")).unwrap()),
            (
                PathBuf::from("sub/y"),
                hash_file(&dir.join("sub/y")).unwrap(),
            ),
        ];
        let m = dir.join(MANIFEST_SHA256);
        write_sha256_manifest(&m, &entries).unwrap();
        let text = std::fs::read_to_string(&m).unwrap();
        assert_eq!(text, format!("{ABC_SHA256}  x\n{EMPTY_SHA256}  sub/y\n"));
        assert!(verify_sha256_manifest(&dir, &m).unwrap().is_empty());
        std::fs::write(dir.join("x"), b"abd").unwrap();
        assert_eq!(
            verify_sha256_manifest(&dir, &m).unwrap(),
            vec!["x".to_string()]
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
