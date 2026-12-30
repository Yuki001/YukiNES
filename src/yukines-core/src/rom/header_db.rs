//! Built-in NES 2.0 ROM database (`nes20db.bin`) for correcting legacy
//! misheadered iNES 1.0 ROMs and recognizing known headerless raw ROM dumps.
//!
//! `nes20db.bin` is generated offline from `nes20db.xml` via
//! `rust/tools/build-nes20db.py`. Each record is 16 bytes, sorted ascending by
//! payload CRC32 (`u32` little-endian), followed by bytes `4..16` of the
//! canonical NES 2.0 header.

use super::quirks;

pub use super::quirks::lookup_nes2_correction;

/// Compiled NES 2.0 lookup table: `[u32 crc32_le, [u8; 12] nes2_header_tail]` per record.
const NES20DB: &[u8] = include_bytes!("nes20db.bin");
const RECORD_SIZE: usize = 16;

/// Number of ROM entries compiled into the built-in NES 2.0 database.
pub const fn record_count() -> usize {
    NES20DB.len() / RECORD_SIZE
}

/// Looks up the canonical 16-byte NES 2.0 header for a ROM payload CRC32
/// (computed over all post-header bytes: trainer + PRG + CHR + misc ROM).
pub fn lookup_header(payload_crc32: u32) -> Option<[u8; 16]> {
    lookup_record(payload_crc32).or_else(|| quirks::legacy_header(payload_crc32))
}

/// Look up a single database key, without following any revision aliases.
pub(super) fn lookup_record(payload_crc32: u32) -> Option<[u8; 16]> {
    let count = record_count();
    let mut lo = 0usize;
    let mut hi = count;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let off = mid * RECORD_SIZE;
        let crc = u32::from_le_bytes([
            NES20DB[off],
            NES20DB[off + 1],
            NES20DB[off + 2],
            NES20DB[off + 3],
        ]);
        if crc == payload_crc32 {
            let mut header = [0u8; 16];
            header[0..4].copy_from_slice(b"NES\x1a");
            header[4..16].copy_from_slice(&NES20DB[off + 4..off + 16]);
            quirks::adjust_database_header(payload_crc32, &mut header);
            return Some(header);
        }
        if crc < payload_crc32 {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    None
}
