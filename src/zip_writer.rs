//! Pure-Rust zero-dependency ZIP archive writer (STORED method + IEEE CRC-32).
//! Instant batch packing of any dropped files with zero external crates.

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut j = 0;
        while j < 8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
            j += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        let idx = ((crc ^ u32::from(b)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC32_TABLE[idx];
    }
    !crc
}

fn checked_u32(val: usize, what: &str) -> io::Result<u32> {
    u32::try_from(val).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{what} exceeds 4 GiB ZIP limit"),
        )
    })
}

fn checked_u16(val: usize, what: &str) -> io::Result<u16> {
    u16::try_from(val).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{what} exceeds 65535 ZIP limit"),
        )
    })
}

fn write_entry<W: Write>(
    writer: &mut W,
    central: &mut Vec<u8>,
    offset: &mut u32,
    count: &mut u16,
    name: &str,
    data: &[u8],
) -> io::Result<()> {
    let name_bytes = name.as_bytes();
    let name_len = checked_u16(name_bytes.len(), "Archive entry name length")?;
    let size = checked_u32(data.len(), "Archive entry size")?;
    let crc = crc32(data);

    // Local file header (30 bytes + name)
    writer.write_all(&0x0403_4b50_u32.to_le_bytes())?;
    writer.write_all(&20_u16.to_le_bytes())?;
    writer.write_all(&0_u16.to_le_bytes())?;
    writer.write_all(&0_u16.to_le_bytes())?; // method = STORED
    writer.write_all(&0_u16.to_le_bytes())?;
    writer.write_all(&0_u16.to_le_bytes())?;
    writer.write_all(&crc.to_le_bytes())?;
    writer.write_all(&size.to_le_bytes())?;
    writer.write_all(&size.to_le_bytes())?;
    writer.write_all(&name_len.to_le_bytes())?;
    writer.write_all(&0_u16.to_le_bytes())?;
    writer.write_all(name_bytes)?;
    writer.write_all(data)?;

    // Central directory header (46 bytes + name)
    central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
    central.extend_from_slice(&20_u16.to_le_bytes());
    central.extend_from_slice(&20_u16.to_le_bytes());
    central.extend_from_slice(&0_u16.to_le_bytes());
    central.extend_from_slice(&0_u16.to_le_bytes());
    central.extend_from_slice(&0_u16.to_le_bytes());
    central.extend_from_slice(&0_u16.to_le_bytes());
    central.extend_from_slice(&crc.to_le_bytes());
    central.extend_from_slice(&size.to_le_bytes());
    central.extend_from_slice(&size.to_le_bytes());
    central.extend_from_slice(&name_len.to_le_bytes());
    central.extend_from_slice(&0_u16.to_le_bytes());
    central.extend_from_slice(&0_u16.to_le_bytes());
    central.extend_from_slice(&0_u16.to_le_bytes());
    central.extend_from_slice(&0_u16.to_le_bytes());
    central.extend_from_slice(&0_u32.to_le_bytes());
    central.extend_from_slice(&offset.to_le_bytes());
    central.extend_from_slice(name_bytes);

    *offset = offset
        .checked_add(30)
        .and_then(|v| v.checked_add(u32::from(name_len)))
        .and_then(|v| v.checked_add(size))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "ZIP archive offset exceeds 4 GiB limit",
            )
        })?;
    *count = count.checked_add(1).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "ZIP archive exceeds 65535 entry limit",
        )
    })?;
    Ok(())
}

fn finish_zip<W: Write>(
    writer: &mut W,
    central: &[u8],
    offset: u32,
    count: u16,
) -> io::Result<()> {
    let cd_size = checked_u32(central.len(), "Central directory size")?;
    writer.write_all(central)?;

    // End of central directory record (22 bytes)
    writer.write_all(&0x0605_4b50_u32.to_le_bytes())?;
    writer.write_all(&0_u16.to_le_bytes())?;
    writer.write_all(&0_u16.to_le_bytes())?;
    writer.write_all(&count.to_le_bytes())?;
    writer.write_all(&count.to_le_bytes())?;
    writer.write_all(&cd_size.to_le_bytes())?;
    writer.write_all(&offset.to_le_bytes())?;
    writer.write_all(&0_u16.to_le_bytes())?;
    writer.flush()
}

/// Pack one or more files into a valid `.zip` archive using zero-overhead STORED entries.
/// Reads and writes one file at a time to keep peak memory usage minimal.
pub fn write_zip(out_path: &Path, inputs: &[PathBuf]) -> io::Result<()> {
    let mut writer = BufWriter::new(File::create(out_path)?);
    let mut central: Vec<u8> = Vec::new();
    let mut offset: u32 = 0;
    let mut count: u16 = 0;
    let mut data = Vec::new();

    for input in inputs {
        if !input.is_file() {
            continue;
        }
        let name = input
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        data.clear();
        fs::File::open(input)?.read_to_end(&mut data)?;
        write_entry(&mut writer, &mut central, &mut offset, &mut count, name, &data)?;
    }

    finish_zip(&mut writer, &central, offset, count)
}

/// Pack arbitrary in-memory `(archive_path, bytes)` entries into a valid `.zip` / OOXML archive.
pub fn write_zip_entries(out_path: &Path, entries: &[(&str, &[u8])]) -> io::Result<()> {
    let mut writer = BufWriter::new(File::create(out_path)?);
    let mut central: Vec<u8> = Vec::new();
    let mut offset: u32 = 0;
    let mut count: u16 = 0;

    for &(name, data) in entries {
        write_entry(&mut writer, &mut central, &mut offset, &mut count, name, data)?;
    }

    finish_zip(&mut writer, &central, offset, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_ieee_vector() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0x0000_0000);
    }

    #[test]
    fn write_zip_entries_produces_valid_header_and_eocd() {
        let dir = std::env::temp_dir().join("litefiles_zip_test");
        let _ = fs::create_dir_all(&dir);
        let out = dir.join("multi.zip");
        write_zip_entries(&out, &[("a.txt", b"hello"), ("sub/b.txt", b"world")]).unwrap();
        let bytes = fs::read(&out).unwrap();
        assert!(bytes.starts_with(b"PK\x03\x04"));
        let eocd = bytes.windows(4).rposition(|w| w == b"PK\x05\x06").unwrap();
        let total_entries = u16::from_le_bytes([bytes[eocd + 10], bytes[eocd + 11]]);
        assert_eq!(total_entries, 2);
        let _ = fs::remove_dir_all(&dir);
    }
}
