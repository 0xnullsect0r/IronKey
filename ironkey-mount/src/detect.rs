//! Filesystem type detection by magic bytes (superblock signatures).

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;

/// All filesystem types IronKey can mount or detect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FsType {
    /// Auto-detect (not a real filesystem type; triggers detection)
    Auto,
    // ── Kernel-native ────────────────────────────────────────────────────────
    Ext2,
    Ext3,
    Ext4,
    /// FAT12 / FAT16 / FAT32
    Vfat,
    ExFat,
    Ntfs,
    Btrfs,
    Xfs,
    /// Apple HFS+
    HfsPlus,
    Iso9660,
    F2fs,
    // ── Encrypted ────────────────────────────────────────────────────────────
    Luks,
    BitLocker,
    VeraCrypt,
    // ── Volume manager ───────────────────────────────────────────────────────
    /// LVM physical volume: holds logical volumes, not a filesystem
    Lvm,
    // ── FUSE / userspace ─────────────────────────────────────────────────────
    Apfs,
    Zfs,
    // ── Fallback ─────────────────────────────────────────────────────────────
    Unknown,
}

impl FsType {
    /// Returns the Linux kernel filesystem type string (for `mount(2)`).
    pub fn kernel_name(&self) -> Option<&'static str> {
        match self {
            Self::Ext2 => Some("ext2"),
            Self::Ext3 => Some("ext3"),
            Self::Ext4 => Some("ext4"),
            Self::Vfat => Some("vfat"),
            Self::ExFat => Some("exfat"),
            Self::Ntfs => Some("ntfs3"),
            Self::Btrfs => Some("btrfs"),
            Self::Xfs => Some("xfs"),
            Self::HfsPlus => Some("hfsplus"),
            Self::Iso9660 => Some("iso9660"),
            Self::F2fs => Some("f2fs"),
            _ => None,
        }
    }

    /// Human-readable label shown in the UI.
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Ext2 => "ext2",
            Self::Ext3 => "ext3",
            Self::Ext4 => "ext4",
            Self::Vfat => "FAT",
            Self::ExFat => "exFAT",
            Self::Ntfs => "NTFS",
            Self::Btrfs => "btrfs",
            Self::Xfs => "XFS",
            Self::HfsPlus => "HFS+",
            Self::Iso9660 => "ISO 9660",
            Self::F2fs => "F2FS",
            Self::Luks => "LUKS",
            Self::BitLocker => "BitLocker",
            Self::VeraCrypt => "VeraCrypt",
            Self::Lvm => "LVM",
            Self::Apfs => "APFS",
            Self::Zfs => "ZFS",
            Self::Unknown => "unknown",
        }
    }
}

/// Detect the filesystem on `device_path` by reading its superblock magic bytes.
pub fn detect_filesystem(device_path: &Path) -> Result<FsType> {
    let mut f = std::fs::File::open(device_path)?;

    // Read enough bytes to cover all superblock signatures. The btrfs
    // superblock magic lives at offset 0x10040 (65600), so the buffer must be
    // larger than 64 KiB or btrfs can never be detected.
    let mut buf = vec![0u8; 0x11000]; // 68 KiB
                                      // A single `read` may short-read; loop until the buffer is full or EOF.
    let mut n = 0usize;
    loop {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => {
                n += k;
                if n == buf.len() {
                    break;
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        }
    }
    if n < 512 {
        return Ok(FsType::Unknown);
    }

    Ok(detect_by_magic(&buf[..n]))
}

/// BitLocker's volume identifier, 4967d63b-2e29-4ad8-8399-f6a339e3d001.
const BITLOCKER_GUID: &[u8] = b"\x3b\xd6\x67\x49\x29\x2e\xd8\x4a\x83\x99\xf6\xa3\x39\xe3\xd0\x01";

/// Pure-function magic-byte detection (testable without a real device).
pub fn detect_by_magic(buf: &[u8]) -> FsType {
    macro_rules! sig_at {
        ($offset:expr, $magic:expr) => {
            buf.len() > $offset + $magic.len() && &buf[$offset..$offset + $magic.len()] == $magic
        };
    }

    // Encryption comes first: BitLocker's boot sector also says "FAT32".
    // LUKS: "LUKS\xBA\xBE" at offset 0
    if sig_at!(0, b"LUKS\xBA\xBE") {
        return FsType::Luks;
    }
    // BitLocker: "-FVE-FS-" at offset 3; BitLocker To Go (USB sticks) has its
    // identifier, a GUID, at offset 424 instead.
    if sig_at!(3, b"-FVE-FS-") || sig_at!(424, BITLOCKER_GUID) {
        return FsType::BitLocker;
    }

    // ext2/3/4: magic 0xEF53 (little-endian) at offset 0x438 (1080).
    if buf.len() > 0x439 && buf[0x438] == 0x53 && buf[0x439] == 0xEF {
        // The feature flags sit at 0x45C..0x464. Only read them if the buffer
        // actually extends that far; otherwise fall back to the generic ext4
        // driver (which mounts ext2/3/4) rather than indexing out of bounds.
        if buf.len() > 0x463 {
            // Distinguish ext2/3/4 by the journal/extents feature flags.
            let feat_compat = u32::from_le_bytes([buf[0x45C], buf[0x45D], buf[0x45E], buf[0x45F]]);
            let feat_incompat =
                u32::from_le_bytes([buf[0x460], buf[0x461], buf[0x462], buf[0x463]]);
            if feat_incompat & 0x40 != 0 {
                // INCOMPAT_EXTENTS → ext4
                return FsType::Ext4;
            } else if feat_compat & 0x04 != 0 {
                // COMPAT_HAS_JOURNAL → ext3
                return FsType::Ext3;
            } else {
                return FsType::Ext2;
            }
        }
        return FsType::Ext4;
    }

    // btrfs: "_BHRfS_M" at offset 0x10040 (65600) — need larger buffer
    // Check in first 64 KiB if available
    if buf.len() > 0x10048 && &buf[0x10040..0x10048] == b"_BHRfS_M" {
        return FsType::Btrfs;
    }

    // XFS: "XFSB" at offset 0
    if sig_at!(0, b"XFSB") {
        return FsType::Xfs;
    }

    // NTFS: "NTFS    " at offset 3
    if buf.len() > 11 && &buf[3..11] == b"NTFS    " {
        return FsType::Ntfs;
    }

    // exFAT: "EXFAT   " at offset 3
    if buf.len() > 11 && &buf[3..11] == b"EXFAT   " {
        return FsType::ExFat;
    }

    // FAT32: "FAT32   " at offset 82
    if buf.len() > 90 && &buf[82..90] == b"FAT32   " {
        return FsType::Vfat;
    }
    // FAT16: "FAT16   " at offset 54
    if buf.len() > 62 && &buf[54..62] == b"FAT16   " {
        return FsType::Vfat;
    }
    // FAT12: "FAT12   " at offset 54
    if buf.len() > 62 && &buf[54..62] == b"FAT12   " {
        return FsType::Vfat;
    }

    // HFS+: "H+" at offset 1024
    if buf.len() > 1026 && &buf[1024..1026] == b"H+" {
        return FsType::HfsPlus;
    }
    // HFSX: "HX" at offset 1024
    if buf.len() > 1026 && &buf[1024..1026] == b"HX" {
        return FsType::HfsPlus;
    }

    // ISO 9660: "CD001" at offset 0x8001 (32769)
    if buf.len() > 0x8006 && &buf[0x8001..0x8006] == b"CD001" {
        return FsType::Iso9660;
    }

    // APFS: "NXSB" at offset 32
    if buf.len() > 36 && &buf[32..36] == b"NXSB" {
        return FsType::Apfs;
    }

    // F2FS: magic 0xF2F52010 at offset 1024
    if buf.len() > 1028 {
        let magic = u32::from_le_bytes([buf[1024], buf[1025], buf[1026], buf[1027]]);
        if magic == 0xF2F52010 {
            return FsType::F2fs;
        }
    }

    // LVM: "LABELONE" in one of the first four sectors, type "LVM2 001" 24 bytes in
    if (0..4).any(|sector| {
        let at = sector * 512;
        sig_at!(at, b"LABELONE") && sig_at!(at + 24, b"LVM2 001")
    }) {
        return FsType::Lvm;
    }

    // ZFS and VeraCrypt are intentionally not magic-detected here: ZFS labels
    // live at 128 KiB offsets and VeraCrypt volumes have no cleartext magic.

    FsType::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_ext4_magic() {
        let mut buf = [0u8; 0x470];
        buf[0x438] = 0x53;
        buf[0x439] = 0xEF;
        // Set INCOMPAT_EXTENTS (bit 6 = 0x40)
        buf[0x460] = 0x40;
        assert_eq!(detect_by_magic(&buf), FsType::Ext4);
    }

    #[test]
    fn detect_ntfs_magic() {
        let mut buf = [0u8; 512];
        buf[3..11].copy_from_slice(b"NTFS    ");
        assert_eq!(detect_by_magic(&buf), FsType::Ntfs);
    }

    #[test]
    fn detect_luks_magic() {
        let mut buf = [0u8; 512];
        buf[0..6].copy_from_slice(b"LUKS\xBA\xBE");
        assert_eq!(detect_by_magic(&buf), FsType::Luks);
    }

    #[test]
    fn bitlocker_is_not_mistaken_for_fat() {
        // As written by Windows, on an internal disk and on a USB stick.
        let mut disk = [0u8; 512];
        disk[3..11].copy_from_slice(b"-FVE-FS-");
        disk[82..90].copy_from_slice(b"FAT32   ");
        assert_eq!(detect_by_magic(&disk), FsType::BitLocker);

        let mut stick = [0u8; 512];
        stick[3..11].copy_from_slice(b"MSWIN4.1");
        stick[82..90].copy_from_slice(b"FAT32   ");
        stick[424..440].copy_from_slice(BITLOCKER_GUID);
        assert_eq!(detect_by_magic(&stick), FsType::BitLocker);
    }

    #[test]
    fn detect_lvm_label_in_the_second_sector() {
        let mut buf = [0u8; 4096];
        buf[512..520].copy_from_slice(b"LABELONE");
        buf[536..544].copy_from_slice(b"LVM2 001");
        assert_eq!(detect_by_magic(&buf), FsType::Lvm);
    }

    #[test]
    fn detect_ext3_and_ext2() {
        // ext3: HAS_JOURNAL (compat 0x04), no extents.
        let mut buf = [0u8; 0x470];
        buf[0x438] = 0x53;
        buf[0x439] = 0xEF;
        buf[0x45C] = 0x04;
        assert_eq!(detect_by_magic(&buf), FsType::Ext3);

        // ext2: magic only, no journal, no extents.
        let mut buf = [0u8; 0x470];
        buf[0x438] = 0x53;
        buf[0x439] = 0xEF;
        assert_eq!(detect_by_magic(&buf), FsType::Ext2);
    }

    #[test]
    fn detect_ext_truncated_superblock_no_panic() {
        // Magic present but buffer ends before the feature flags (0x45C..0x464).
        // Must not panic and should fall back to ext4.
        let mut buf = [0u8; 0x440];
        buf[0x438] = 0x53;
        buf[0x439] = 0xEF;
        assert_eq!(detect_by_magic(&buf), FsType::Ext4);
    }

    #[test]
    fn detect_btrfs_magic() {
        // Superblock magic at offset 0x10040 — requires a >64 KiB buffer.
        let mut buf = vec![0u8; 0x10050];
        buf[0x10040..0x10048].copy_from_slice(b"_BHRfS_M");
        assert_eq!(detect_by_magic(&buf), FsType::Btrfs);
    }

    #[test]
    fn detect_xfs_exfat_hfs_bitlocker_apfs_f2fs() {
        let mut buf = [0u8; 0x8010];

        buf[..4].copy_from_slice(b"XFSB");
        assert_eq!(detect_by_magic(&buf), FsType::Xfs);
        buf[..4].fill(0);

        buf[3..11].copy_from_slice(b"EXFAT   ");
        assert_eq!(detect_by_magic(&buf), FsType::ExFat);
        buf[3..11].fill(0);

        buf[1024..1026].copy_from_slice(b"H+");
        assert_eq!(detect_by_magic(&buf), FsType::HfsPlus);
        buf[1024..1026].fill(0);

        buf[3..11].copy_from_slice(b"-FVE-FS-");
        assert_eq!(detect_by_magic(&buf), FsType::BitLocker);
        buf[3..11].fill(0);

        buf[32..36].copy_from_slice(b"NXSB");
        assert_eq!(detect_by_magic(&buf), FsType::Apfs);
        buf[32..36].fill(0);

        buf[1024..1028].copy_from_slice(&0xF2F52010u32.to_le_bytes());
        assert_eq!(detect_by_magic(&buf), FsType::F2fs);
    }

    #[test]
    fn detect_fat_variants() {
        let mut buf = [0u8; 512];
        buf[82..90].copy_from_slice(b"FAT32   ");
        assert_eq!(detect_by_magic(&buf), FsType::Vfat);

        let mut buf = [0u8; 512];
        buf[54..62].copy_from_slice(b"FAT16   ");
        assert_eq!(detect_by_magic(&buf), FsType::Vfat);
    }

    #[test]
    fn detect_short_buffer_is_unknown() {
        // Below any usable superblock; must not panic.
        let buf = [0u8; 16];
        assert_eq!(detect_by_magic(&buf), FsType::Unknown);
    }

    #[test]
    fn detect_unknown() {
        let buf = [0u8; 4096];
        assert_eq!(detect_by_magic(&buf), FsType::Unknown);
    }

    #[test]
    fn kernel_names_for_mountable_types() {
        assert_eq!(FsType::Ext4.kernel_name(), Some("ext4"));
        assert_eq!(FsType::Ntfs.kernel_name(), Some("ntfs3"));
        assert_eq!(FsType::ExFat.kernel_name(), Some("exfat"));
        // Encrypted / FUSE types have no direct kernel driver.
        assert_eq!(FsType::Luks.kernel_name(), None);
        assert_eq!(FsType::Apfs.kernel_name(), None);
        assert_eq!(FsType::Auto.kernel_name(), None);
    }

    #[test]
    fn fstype_display_names() {
        assert_eq!(FsType::Ext4.display_name(), "ext4");
        assert_eq!(FsType::Ntfs.display_name(), "NTFS");
        assert_eq!(FsType::Luks.display_name(), "LUKS");
    }
}
