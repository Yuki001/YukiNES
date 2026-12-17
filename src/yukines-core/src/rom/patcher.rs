//! Soft patches and deterministic same-stem sidecar discovery.

use crate::error::{EmuError, EmuResult};
use std::path::{Path, PathBuf};

mod vcdiff;
pub use vcdiff::apply_vcdiff;

const EXTENSIONS: [&str; 6] = ["ips", "ups", "bps", "xdelta", "xdelta3", "vcdiff"];

fn priority(path: &Path) -> Option<usize> {
    let ext = path.extension()?.to_str()?;
    EXTENSIONS.iter().position(|s| s.eq_ignore_ascii_case(ext))
}

pub fn patch_format(path: &Path) -> Option<u32> {
    priority(path).map(|i| i.min(3) as u32)
}

/// Enumerate each directory entry once, retaining dots in the ROM stem.
pub fn find_auto_patches(path: &Path) -> EmuResult<Vec<PathBuf>> {
    let Some(stem) = path.file_stem() else {
        return Ok(Vec::new());
    };
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let entries = match std::fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let candidate = entry?.path();
        if priority(&candidate).is_some()
            && candidate
                .file_stem()
                .is_some_and(|name| name.eq_ignore_ascii_case(stem))
            && candidate.is_file()
        {
            paths.push(candidate);
        }
    }
    paths.sort_by(|a, b| priority(a).cmp(&priority(b)).then_with(|| a.cmp(b)));
    Ok(paths)
}

pub fn apply_patch_by_path(rom: &[u8], path: &Path) -> EmuResult<Vec<u8>> {
    let patch = std::fs::read(path)?;
    match patch_format(path) {
        Some(0) => apply_ips(rom, &patch),
        Some(1) => apply_ups(rom, &patch),
        Some(2) => apply_bps(rom, &patch),
        Some(3) => apply_vcdiff(rom, &patch),
        _ => Err(EmuError::invalid_patch("Unknown patch extension.")),
    }
}

pub fn try_auto_patch(rom: &[u8], rom_path: &str) -> EmuResult<Vec<u8>> {
    match find_auto_patches(Path::new(rom_path))?.first() {
        Some(path) => apply_patch_by_path(rom, path),
        None => Ok(rom.to_vec()),
    }
}

/// Applies an IPS patch (`PATCH` header, records, `EOF`, optional truncate size).
pub fn apply_ips(rom: &[u8], patch: &[u8]) -> EmuResult<Vec<u8>> {
    if patch.len() < 8 || &patch[0..5] != b"PATCH" {
        return Err(EmuError::invalid_patch("Not an IPS patch."));
    }

    let mut out = rom.to_vec();
    let mut pos = 5usize;
    while pos + 3 <= patch.len() {
        if &patch[pos..pos + 3] == b"EOF" {
            pos += 3;
            if pos + 3 <= patch.len() {
                let trunc =
                    ((patch[pos] as usize) << 16) | ((patch[pos + 1] as usize) << 8) | patch[pos + 2] as usize;
                out.resize(trunc, 0);
            }
            return Ok(out);
        }
        if pos + 5 > patch.len() {
            return Err(EmuError::invalid_patch("Truncated IPS record header."));
        }
        let offset = ((patch[pos] as usize) << 16) | ((patch[pos + 1] as usize) << 8) | patch[pos + 2] as usize;
        let size = ((patch[pos + 3] as usize) << 8) | patch[pos + 4] as usize;
        pos += 5;
        ensure_size(&mut out, offset + size.max(1));
        if size == 0 {
            // RLE record
            if pos + 3 > patch.len() {
                return Err(EmuError::invalid_patch("Truncated IPS RLE record."));
            }
            let rle_size = ((patch[pos] as usize) << 8) | patch[pos + 1] as usize;
            let value = patch[pos + 2];
            pos += 3;
            ensure_size(&mut out, offset + rle_size);
            for i in 0..rle_size {
                out[offset + i] = value;
            }
        } else {
            if pos + size > patch.len() {
                return Err(EmuError::invalid_patch("Truncated IPS record body."));
            }
            out[offset..offset + size].copy_from_slice(&patch[pos..pos + size]);
            pos += size;
        }
    }
    Ok(out)
}

/// Applies a UPS patch (`UPS1` header, XOR-differential hunks, 12-byte CRCs).
pub fn apply_ups(rom: &[u8], patch: &[u8]) -> EmuResult<Vec<u8>> {
    if patch.len() < 18 || &patch[0..4] != b"UPS1" {
        return Err(EmuError::invalid_patch("Not a UPS patch."));
    }

    let mut pos = 4usize;
    decode_varint(patch, &mut pos)?; // input size
    decode_varint(patch, &mut pos)?; // output size

    let mut out = rom.to_vec();
    let mut offset: u32 = 0;
    while pos + 12 < patch.len() {
        // relative offset includes a +1 skip after each hunk
        offset = offset
            .wrapping_add(decode_varint(patch, &mut pos)?)
            .wrapping_add(1);
        while pos + 12 < patch.len() {
            let x = patch[pos];
            pos += 1;
            if offset >= 1 && (offset - 1) < out.len() as u32 {
                out[(offset - 1) as usize] ^= x;
            }
            offset = offset.wrapping_add(1);
            if x == 0 {
                break;
            }
        }
    }
    Ok(out)
}

/// Applies a BPS patch (`BPS1` header, SourceRead/TargetRead/SourceCopy/TargetCopy).
pub fn apply_bps(rom: &[u8], patch: &[u8]) -> EmuResult<Vec<u8>> {
    if patch.len() < 19 || &patch[0..4] != b"BPS1" {
        return Err(EmuError::invalid_patch("Not a BPS patch."));
    }

    let mut pos = 4usize;
    decode_varint(patch, &mut pos)?; // source size
    let target_size = decode_varint(patch, &mut pos)? as usize;
    let metadata_size = decode_varint(patch, &mut pos)? as usize;
    pos = pos
        .checked_add(metadata_size)
        .ok_or_else(|| EmuError::invalid_patch("BPS metadata size overflow."))?;
    if pos > patch.len() {
        return Err(EmuError::invalid_patch("Truncated BPS metadata."));
    }

    let mut target = vec![0u8; target_size];
    let mut out_off = 0usize;
    let mut src_rel: i64 = 0;
    let mut tgt_rel: i64 = 0;

    while pos + 12 < patch.len() {
        let data = decode_varint(patch, &mut pos)?;
        let action = data & 3;
        let length = ((data >> 2) + 1) as usize;
        match action {
            // SourceRead
            0 => {
                for i in 0..length {
                    let idx = out_off + i;
                    if idx >= target.len() {
                        return Err(EmuError::invalid_patch("BPS SourceRead overruns target."));
                    }
                    target[idx] = if idx < rom.len() { rom[idx] } else { 0 };
                }
                out_off += length;
            }
            // TargetRead
            1 => {
                if out_off + length > target.len() || pos + length > patch.len() {
                    return Err(EmuError::invalid_patch("BPS TargetRead overruns buffer."));
                }
                target[out_off..out_off + length].copy_from_slice(&patch[pos..pos + length]);
                pos += length;
                out_off += length;
            }
            // SourceCopy
            2 => {
                let off = decode_varint(patch, &mut pos)? as i64;
                if (off & 1) != 0 {
                    src_rel -= off >> 1;
                } else {
                    src_rel += off >> 1;
                }
                for _ in 0..length {
                    if src_rel < 0 || src_rel as usize >= rom.len() || out_off >= target.len() {
                        return Err(EmuError::invalid_patch("BPS SourceCopy overruns source."));
                    }
                    target[out_off] = rom[src_rel as usize];
                    out_off += 1;
                    src_rel += 1;
                }
            }
            // TargetCopy
            _ => {
                let off = decode_varint(patch, &mut pos)? as i64;
                if (off & 1) != 0 {
                    tgt_rel -= off >> 1;
                } else {
                    tgt_rel += off >> 1;
                }
                for _ in 0..length {
                    if tgt_rel < 0 || tgt_rel as usize >= target.len() || out_off >= target.len() {
                        return Err(EmuError::invalid_patch("BPS TargetCopy overruns target."));
                    }
                    target[out_off] = target[tgt_rel as usize];
                    out_off += 1;
                    tgt_rel += 1;
                }
            }
        }
    }
    Ok(target)
}

/// BPS/UPS variable-length integer (7-bit groups, self-synchronizing).
fn decode_varint(data: &[u8], pos: &mut usize) -> EmuResult<u32> {
    let mut value: u32 = 0;
    let mut shift: u32 = 1;
    while *pos < data.len() {
        let x = data[*pos];
        *pos += 1;
        value = value.wrapping_add(((x & 0x7F) as u32).wrapping_mul(shift));
        if (x & 0x80) != 0 {
            break;
        }
        shift = shift.wrapping_shl(7);
        value = value.wrapping_add(shift);
    }
    Ok(value)
}

fn ensure_size(buf: &mut Vec<u8>, size: usize) {
    if buf.len() < size {
        buf.resize(size, 0);
    }
}

/// CRC32 (IEEE, reflected) of the concatenated PRG+CHR payload
/// `RomLoader.ComputeCrc32` bit-by-bit implementation.
pub fn crc32(parts: &[&[u8]]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for data in parts {
        for value in *data {
            crc ^= *value as u32;
            for _ in 0..8 {
                crc = (crc >> 1) ^ if (crc & 1) != 0 { 0xEDB8_8320 } else { 0 };
            }
        }
    }
    !crc
}
