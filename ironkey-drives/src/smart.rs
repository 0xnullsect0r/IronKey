//! SMART (Self-Monitoring, Analysis and Reporting Technology) data retrieval.
//!
//! Uses direct ATA passthrough ioctl (`HDIO_DRIVE_CMD` / `SG_IO`) on Linux
//! to read SMART attributes without requiring `smartmontools`.

use anyhow::Result;
use serde::{Deserialize, Serialize};

/// A summary of a drive's SMART health.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartData {
    /// Overall SMART self-assessment: true = PASSED, false = FAILED
    pub overall_health: bool,
    /// Drive temperature in Celsius (if available)
    pub temperature_celsius: Option<u8>,
    /// Reallocated sector count (non-zero indicates physical damage)
    pub reallocated_sectors: u64,
    /// Total power-on hours
    pub power_on_hours: u64,
    /// Pending sector count (sectors waiting to be reallocated)
    pub pending_sectors: u64,
    /// Uncorrectable sector count
    pub uncorrectable_sectors: u64,
}

impl SmartData {
    /// Returns a human-readable health label.
    pub fn health_label(&self) -> &'static str {
        if self.overall_health {
            "PASSED"
        } else {
            "FAILED"
        }
    }
}

/// Read SMART data from `device_path` (e.g. `/dev/sda`).
///
/// Returns `None` if SMART is not supported or cannot be read.
pub fn read_smart(_device_path: &std::path::Path) -> Result<Option<SmartData>> {
    #[cfg(target_os = "linux")]
    {
        read_smart_linux(_device_path)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(None)
    }
}

#[cfg(target_os = "linux")]
fn read_smart_linux(device_path: &std::path::Path) -> Result<Option<SmartData>> {
    use std::fs::OpenOptions;
    use std::os::unix::io::AsRawFd;

    let file = match OpenOptions::new().read(true).write(true).open(device_path) {
        Ok(f) => f,
        Err(_) => return Ok(None),
    };
    let fd = file.as_raw_fd();

    // HDIO_DRIVE_CMD: 0x031f
    // Command bytes: [cmd, sector_count, feature, sector_number]
    // SMART READ DATA: cmd=0xB0, feature=0xD0, sector_count=1, LBA_MID=0x4F, LBA_HIGH=0xC2
    const HDIO_DRIVE_CMD: u64 = 0x031f;
    const SMART_READ_DATA: u8 = 0xD0;
    const SMART_CMD: u8 = 0xB0;

    // 4 header bytes + 512 bytes of SMART data
    let mut buf = [0u8; 516];
    buf[0] = SMART_CMD;
    buf[1] = 1; // sector count
    buf[2] = SMART_READ_DATA;
    buf[3] = 1; // sector number

    let ret = unsafe { libc_ioctl(fd, HDIO_DRIVE_CMD, buf.as_mut_ptr()) };
    if ret != 0 {
        return Ok(None);
    }

    // SMART data starts at offset 4 (after the 4-byte header)
    let data = &buf[4..];
    let smart = parse_smart_data(data);
    Ok(Some(smart))
}

#[cfg(target_os = "linux")]
unsafe fn libc_ioctl(fd: std::os::unix::io::RawFd, request: u64, arg: *mut u8) -> i32 {
    extern "C" {
        fn ioctl(fd: std::ffi::c_int, request: u64, ...) -> std::ffi::c_int;
    }
    ioctl(fd, request, arg)
}

/// Parse raw 512-byte SMART data blob into `SmartData`.
#[allow(unused_variables)]
fn parse_smart_data(data: &[u8]) -> SmartData {
    if data.len() < 512 {
        return SmartData {
            overall_health: false,
            temperature_celsius: None,
            reallocated_sectors: 0,
            power_on_hours: 0,
            pending_sectors: 0,
            uncorrectable_sectors: 0,
        };
    }

    // SMART attribute table starts at offset 2 in the 512-byte data block.
    // Each attribute is 12 bytes: [id, flags(2), current, worst, raw(6), reserved]
    // Temperature can be reported under attribute 194 (0xC2, Temperature_Celsius)
    // or, on some drives, 190 (0xBE, Airflow_Temperature). Prefer 194 and only
    // fall back to 190 if 194 is absent. The old code also treated 0xF0
    // (Head_Flying_Hours) and 0xE7 (SSD_Life_Left) as temperature, which is
    // incorrect and produced garbage readings.
    let mut temp_primary: Option<u8> = None;
    let mut temp_fallback: Option<u8> = None;
    let mut reallocated_sectors: u64 = 0;
    let mut power_on_hours: u64 = 0;
    let mut pending_sectors: u64 = 0;
    let mut uncorrectable_sectors: u64 = 0;

    let attr_table_offset = 2usize;
    let num_attrs = 30;

    for i in 0..num_attrs {
        let offset = attr_table_offset + i * 12;
        if offset + 12 > data.len() {
            break;
        }
        let id = data[offset];
        if id == 0 {
            continue;
        }
        // Raw value is 6 bytes starting at offset+5 (little-endian)
        let raw = u64::from_le_bytes([
            data[offset + 5],
            data[offset + 6],
            data[offset + 7],
            data[offset + 8],
            data[offset + 9],
            data[offset + 10],
            0,
            0,
        ]);

        match id {
            0x05 => reallocated_sectors = raw & 0xFFFF, // Reallocated Sector Count
            0xC5 => pending_sectors = raw & 0xFFFF,     // Current Pending Sector Count
            0xC6 => uncorrectable_sectors = raw & 0xFFFF, // Uncorrectable Sector Count
            0xC2 => temp_primary = Some((raw & 0xFF) as u8), // 194 Temperature_Celsius
            0xBE => temp_fallback = Some((raw & 0xFF) as u8), // 190 Airflow_Temperature
            // Power-On Hours routinely exceeds 65 535 (≈7.5 years), so mask to
            // 32 bits rather than 16 to avoid truncating the real value.
            0x09 => power_on_hours = raw & 0xFFFF_FFFF, // Power-On Hours
            _ => {}
        }
    }

    let temperature = temp_primary.or(temp_fallback);

    // Byte 169 in the raw SMART data is the self-test result from SMART STATUS.
    // For a basic check: if reallocated or uncorrectable sectors are high, mark failed.
    let overall_health =
        reallocated_sectors == 0 && uncorrectable_sectors == 0 && pending_sectors < 100;

    SmartData {
        overall_health,
        temperature_celsius: temperature,
        reallocated_sectors,
        power_on_hours,
        pending_sectors,
        uncorrectable_sectors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_label_passed() {
        let s = SmartData {
            overall_health: true,
            temperature_celsius: Some(35),
            reallocated_sectors: 0,
            power_on_hours: 1000,
            pending_sectors: 0,
            uncorrectable_sectors: 0,
        };
        assert_eq!(s.health_label(), "PASSED");
    }

    #[test]
    fn health_label_failed() {
        let s = SmartData {
            overall_health: false,
            temperature_celsius: None,
            reallocated_sectors: 5,
            power_on_hours: 50000,
            pending_sectors: 0,
            uncorrectable_sectors: 1,
        };
        assert_eq!(s.health_label(), "FAILED");
    }

    /// Build a 512-byte SMART data block containing the given attributes.
    /// Each attribute is `(id, raw_value)`; raw is written as 6 LE bytes at
    /// `offset + 5`, matching the real on-disk layout.
    fn make_smart_block(attrs: &[(u8, u64)]) -> [u8; 512] {
        let mut buf = [0u8; 512];
        for (i, (id, raw)) in attrs.iter().enumerate() {
            let offset = 2 + i * 12;
            buf[offset] = *id;
            let bytes = raw.to_le_bytes();
            buf[offset + 5..offset + 11].copy_from_slice(&bytes[..6]);
        }
        buf
    }

    #[test]
    fn parse_short_buffer_is_graceful() {
        let s = parse_smart_data(&[0u8; 10]);
        assert!(!s.overall_health);
        assert_eq!(s.power_on_hours, 0);
        assert_eq!(s.temperature_celsius, None);
    }

    #[test]
    fn parse_empty_attribute_table_is_healthy() {
        let s = parse_smart_data(&[0u8; 512]);
        // No reallocated / uncorrectable / pending sectors → healthy.
        assert!(s.overall_health);
        assert_eq!(s.reallocated_sectors, 0);
    }

    #[test]
    fn parse_basic_attributes() {
        let block = make_smart_block(&[
            (0x09, 5000), // power-on hours
            (0xC2, 42),   // temperature 42 C
            (0x05, 0),    // reallocated
        ]);
        let s = parse_smart_data(&block);
        assert_eq!(s.power_on_hours, 5000);
        assert_eq!(s.temperature_celsius, Some(42));
        assert_eq!(s.reallocated_sectors, 0);
        assert!(s.overall_health);
    }

    #[test]
    fn parse_power_on_hours_above_16bit() {
        // 100_000 hours would be truncated to 34_464 by a 16-bit mask.
        let block = make_smart_block(&[(0x09, 100_000)]);
        let s = parse_smart_data(&block);
        assert_eq!(s.power_on_hours, 100_000);
    }

    #[test]
    fn parse_reallocated_sectors_marks_unhealthy() {
        let block = make_smart_block(&[(0x05, 7)]);
        let s = parse_smart_data(&block);
        assert_eq!(s.reallocated_sectors, 7);
        assert!(!s.overall_health);
    }

    #[test]
    fn parse_high_pending_sectors_marks_unhealthy() {
        let block = make_smart_block(&[(0xC5, 150)]);
        let s = parse_smart_data(&block);
        assert_eq!(s.pending_sectors, 150);
        assert!(!s.overall_health);
    }

    #[test]
    fn parse_airflow_temp_used_as_fallback() {
        // Only attribute 190 present → used as temperature.
        let block = make_smart_block(&[(0xBE, 37)]);
        let s = parse_smart_data(&block);
        assert_eq!(s.temperature_celsius, Some(37));
    }

    #[test]
    fn parse_prefers_194_over_190_for_temperature() {
        let block = make_smart_block(&[(0xBE, 30), (0xC2, 45)]);
        let s = parse_smart_data(&block);
        assert_eq!(s.temperature_celsius, Some(45));
    }

    #[test]
    fn parse_ignores_head_flying_hours_for_temperature() {
        // 0xF0 (head flying hours) must NOT be treated as temperature.
        let block = make_smart_block(&[(0xF0, 12345)]);
        let s = parse_smart_data(&block);
        assert_eq!(s.temperature_celsius, None);
    }
}
