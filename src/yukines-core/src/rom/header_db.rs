//! Built-in NES 2.0 ROM database (`nes20db.bin`) for correcting legacy
//! misheadered iNES 1.0 ROMs and recognizing known headerless raw ROM dumps.
//!
//! `nes20db.bin` is generated offline from `nes20db.xml` via
//! `rust/tools/build-nes20db.py`. Each record is 16 bytes, sorted ascending by
//! payload CRC32 (`u32` little-endian), followed by bytes `4..16` of the
//! canonical NES 2.0 header.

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
    lookup_record(payload_crc32).or_else(|| {
        // These legacy revisions share the board and memory sizes of a
        // catalogued release. Keep the image's own CRC for saves and quirks.
        let reference = match payload_crc32 {
            0x9259_26BC => 0x5F03_249F,               // Coolboy II, reordered PRG
            0xBE88_D80E => 0xEABB_B630,               // Monster Maker, FS005
            0x22BD_BBA0 | 0x45BC_0480 => 0x62DD_E924, // Dragon Ball Z III, FS005
            0x51E9_CD33 => 0xE4A2_91CE,               // World Hero, VRC4
            0x9F1D_65B8 | 0x2611_F21F => 0xD786_38EC, // Dragon Quest, Dendy
            // Hanjuku Hero uses Dendy timing and a password instead of a battery.
            0xC943_11BE => {
                return Some(*b"NES\x1A\x10\x00\x40\x08\x00\x00\x07\x07\x03\x00\x00\x01")
            }
            _ => return None,
        };
        lookup_record(reference)
    })
}

fn lookup_record(payload_crc32: u32) -> Option<[u8; 16]> {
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
