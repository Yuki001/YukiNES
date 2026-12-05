//! FDS image loader: expands header-less disk sides into the byte stream the
//! RAM adapter sees (physical gaps, block marks and CRCs added, mirroring
//! expanding raw `.fds` sides into gap/CRC-framed disk tracks.

use crate::error::{EmuError, EmuResult};

/// Size of one expanded disk side.
pub const SIDE_SIZE: usize = 65500;
/// FDS BIOS size.
pub const BIOS_SIZE: usize = 8192;
/// `*NINTENDO-HVC*` disk-side signature (14 bytes).
const DISK_SIGNATURE: &[u8; 14] = b"*NINTENDO-HVC*";

/// True when the image looks like an FDS disk (with or without the header).
pub fn is_fds(data: &[u8]) -> bool {
    data.starts_with(b"FDS\x1a")
        || (data.len() >= 15 && data[0] == 1 && &data[1..15] == DISK_SIGNATURE)
}

/// FDS CRC-16 (polynomial 0x8408), as used by the disk format.
pub fn crc(mut crc: u16, value: u8) -> u16 {
    crc ^= u16::from(value);
    for _ in 0..8 {
        crc = (crc >> 1) ^ if (crc & 1) != 0 { 0x8408 } else { 0 };
    }
    crc
}

/// A parsed FDS image: expanded sides plus a fingerprint of image + BIOS.
#[derive(Clone, Debug)]
pub struct FdsImage {
    pub sides: Vec<Vec<u8>>,
    pub fingerprint: [u8; 32],
}

/// Expands one raw 65500-byte side into the drive's byte stream.
fn expand(data: &[u8]) -> EmuResult<Vec<u8>> {
    if data.len() < 15 || data[0] != 1 || &data[1..15] != DISK_SIGNATURE {
        return Err(EmuError::invalid_rom("Invalid FDS disk-side signature."));
    }
    let mut stream: Vec<u8> = Vec::with_capacity(SIDE_SIZE + 8192);
    stream.extend(std::iter::repeat_n(0u8, 28300 / 8));
    let mut file_size = 0usize;
    let mut pos = 0usize;
    while pos < data.len() {
        let length = match data[pos] {
            1 => 56,
            2 => 2,
            3 => 16,
            4 => file_size + 1,
            _ => 0,
        };
        if length == 0 {
            // Preserve nonstandard trailing data.
            stream.push(0x80);
            stream.extend_from_slice(&data[pos..]);
            break;
        }
        if pos + length > data.len() {
            return Err(EmuError::invalid_rom("Truncated FDS block."));
        }
        if data[pos] == 3 {
            file_size = usize::from(data[pos + 13]) | (usize::from(data[pos + 14]) << 8);
        }
        let mut side_crc = crc(0, 0x80);
        stream.push(0x80);
        for &value in &data[pos..pos + length] {
            stream.push(value);
            side_crc = crc(side_crc, value);
        }
        stream.push(side_crc as u8);
        stream.push((side_crc >> 8) as u8);
        stream.extend(std::iter::repeat_n(0u8, 976 / 8));
        pos += length;
    }
    while stream.len() < SIDE_SIZE {
        stream.push(0);
    }
    Ok(stream)
}

/// Parses an FDS image with the given BIOS, computing the state fingerprint.
pub fn parse(data: &[u8], bios: &[u8]) -> EmuResult<FdsImage> {
    if bios.len() != BIOS_SIZE {
        return Err(EmuError::invalid_rom("FDS BIOS must be exactly 8192 bytes."));
    }
    let header = data.starts_with(b"FDS\x1a");
    let offset = if header { 16 } else { 0 };
    if data.len() < offset {
        return Err(EmuError::invalid_rom("Truncated FDS header."));
    }
    let count = if header {
        usize::from(data[4])
    } else {
        data.len() / SIDE_SIZE
    };
    if count == 0 || count > 255 || data.len() != offset + count * SIDE_SIZE {
        return Err(EmuError::invalid_rom(
            "FDS image must contain complete 65500-byte sides matching its header.",
        ));
    }
    let mut sides = Vec::with_capacity(count);
    for i in 0..count {
        sides.push(expand(&data[offset + i * SIDE_SIZE..offset + (i + 1) * SIDE_SIZE])?);
    }

    let mut hasher = crate::rom::sha256::Sha256::new();
    hasher.update(data);
    hasher.update(bios);
    let fingerprint = hasher.finish();

    Ok(FdsImage {
        sides,
        fingerprint,
    })
}
