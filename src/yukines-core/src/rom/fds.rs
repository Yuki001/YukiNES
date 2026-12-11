//! FDS / QuickDisk image loader: expands `.fds` (65500-byte sides, with or
//! without the 16-byte fwNES header) and Nintendo `.qd` (65536-byte sides with
//! inline block CRCs) into the physical byte stream seen by the RAM adapter.

use crate::error::{EmuError, EmuResult};

/// Size of one raw `.fds` disk side (without block CRCs).
pub const SIDE_SIZE: usize = 65500;
/// Size of one Nintendo `.qd` QuickDisk side (with 2-byte CRC per block).
pub const QD_SIDE_SIZE: usize = 65536;
/// FDS BIOS size.
pub const BIOS_SIZE: usize = 8192;
/// `*NINTENDO-HVC*` disk-side signature (14 bytes).
const DISK_SIGNATURE: &[u8; 14] = b"*NINTENDO-HVC*";

/// True when the image looks like a Nintendo QuickDisk (`.qd`) image.
pub fn is_qd(data: &[u8]) -> bool {
    data.len() >= QD_SIDE_SIZE
        && data.len() % QD_SIDE_SIZE == 0
        && data[0] == 1
        && &data[1..15] == DISK_SIGNATURE
}

/// True when the image looks like an FDS or QuickDisk image (with or without header).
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
    pub is_qd: bool,
}

/// Expands one raw 65500-byte `.fds` side into the drive's byte stream.
fn expand_fds(data: &[u8]) -> EmuResult<Vec<u8>> {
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

/// Expands one raw 65536-byte Nintendo `.qd` QuickDisk side into the drive's
/// byte stream. Each block in `.qd` is followed by its 2-byte CRC-16.
fn expand_qd(data: &[u8]) -> EmuResult<Vec<u8>> {
    if data.len() < 15 || data[0] != 1 || &data[1..15] != DISK_SIGNATURE {
        return Err(EmuError::invalid_rom("Invalid QuickDisk side signature."));
    }
    let mut stream: Vec<u8> = Vec::with_capacity(QD_SIDE_SIZE + 8192);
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
            // Remaining bytes are zero padding (or trailing nonstandard data).
            if data[pos..].iter().any(|&b| b != 0) {
                stream.push(0x80);
                stream.extend_from_slice(&data[pos..]);
            }
            break;
        }
        if pos + length + 2 > data.len() {
            return Err(EmuError::invalid_rom("Truncated QuickDisk block."));
        }
        if data[pos] == 3 {
            file_size = usize::from(data[pos + 13]) | (usize::from(data[pos + 14]) << 8);
        }
        stream.push(0x80);
        for &value in &data[pos..pos + length] {
            stream.push(value);
        }
        // Preserve the block's stored CRC verbatim so intentionally corrupt blocks
        // surface `$4030` CRC errors accurately.
        stream.push(data[pos + length]);
        stream.push(data[pos + length + 1]);
        stream.extend(std::iter::repeat_n(0u8, 976 / 8));
        pos += length + 2;
    }
    while stream.len() < SIDE_SIZE {
        stream.push(0);
    }
    Ok(stream)
}

/// Parses an `.fds` or `.qd` image with the given BIOS, computing the state fingerprint.
pub fn parse(data: &[u8], bios: &[u8]) -> EmuResult<FdsImage> {
    if bios.len() != BIOS_SIZE {
        return Err(EmuError::invalid_rom("FDS BIOS must be exactly 8192 bytes."));
    }
    let header = data.starts_with(b"FDS\x1a");
    let qd = !header && is_qd(data);
    let sides = if qd {
        let count = data.len() / QD_SIDE_SIZE;
        if count == 0 || count > 255 {
            return Err(EmuError::invalid_rom(
                "QuickDisk image must contain 1..=255 sides of 65536 bytes.",
            ));
        }
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            out.push(expand_qd(&data[i * QD_SIDE_SIZE..(i + 1) * QD_SIDE_SIZE])?);
        }
        out
    } else {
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
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            out.push(expand_fds(
                &data[offset + i * SIDE_SIZE..offset + (i + 1) * SIDE_SIZE],
            )?);
        }
        out
    };

    let mut hasher = crate::rom::sha256::Sha256::new();
    hasher.update(data);
    hasher.update(bios);
    let fingerprint = hasher.finish();

    Ok(FdsImage {
        sides,
        fingerprint,
        is_qd: qd,
    })
}
