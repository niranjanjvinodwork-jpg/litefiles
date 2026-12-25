//! Pure-Rust zero-dependency ZIP archive writer (STORED method + IEEE CRC-32).
//! Instant batch packing of any dropped files with zero external crates.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

/// Pack one or more files into a valid `.zip` archive using zero-overhead STORED entries.
pub fn write_zip(out_path: &Path, inputs: &[PathBuf]) -> io::Result<()> {
    let mut owned: Vec<(String, Vec<u8>)> = Vec::new();
    for input in inputs {
        if !input.is_file() {
            continue;
        }
        let name = input
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();
        let data = fs::read(input)?;
        owned.push((name, data));
    }
    let refs: Vec<(&str, &[u8])> = owned.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
    write_zip_entries(out_path, &refs)
}

/// Pack arbitrary in-memory `(archive_path, bytes)` entries into a valid `.zip` / OOXML archive.
pub fn write_zip_entries(out_path: &Path, entries: &[(&str, &[u8])]) -> io::Result<()> {
    let mut file = File::create(out_path)?;
    let mut central: Vec<u8> = Vec::new();
    let mut offset: u32 = 0;
    let mut count: u16 = 0;

    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let size = data.len() as u32;

        // Local file header (30 bytes + name)
        file.write_all(&0x0403_4b50_u32.to_le_bytes())?;
        file.write_all(&20_u16.to_le_bytes())?;
        file.write_all(&0_u16.to_le_bytes())?;
        file.write_all(&0_u16.to_le_bytes())?; // method = STORED
        file.write_all(&0_u16.to_le_bytes())?;
        file.write_all(&0_u16.to_le_bytes())?;
        file.write_all(&crc.to_le_bytes())?;
        file.write_all(&size.to_le_bytes())?;
        file.write_all(&size.to_le_bytes())?;
        file.write_all(&(name_bytes.len() as u16).to_le_bytes())?;
        file.write_all(&0_u16.to_le_bytes())?;
        file.write_all(name_bytes)?;
        file.write_all(data)?;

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
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);

        offset = offset
            .saturating_add(30)
            .saturating_add(name_bytes.len() as u32)
            .saturating_add(size);
        count = count.saturating_add(1);
    }

    let cd_size = central.len() as u32;
    file.write_all(&central)?;

    // End of central directory record (22 bytes)
    file.write_all(&0x0605_4b50_u32.to_le_bytes())?;
    file.write_all(&0_u16.to_le_bytes())?;
    file.write_all(&0_u16.to_le_bytes())?;
    file.write_all(&count.to_le_bytes())?;
    file.write_all(&count.to_le_bytes())?;
    file.write_all(&cd_size.to_le_bytes())?;
    file.write_all(&offset.to_le_bytes())?;
    file.write_all(&0_u16.to_le_bytes())?;
    Ok(())
}
