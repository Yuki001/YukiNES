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
            0xA762_2FBB => 0xA7B0_536C,               // Wario Bros. 2, Don Doko Don 2 (TC0190FMC+IRQ)
            0xB8D3_A0DF => 0xE40B_4973,               // PepsiMan, Metro-Cross (Namco 108)
            0xE09A_CAE2 => 0x4049_8C2C,               // Fancy Bros. with one trailing NUL
            0x9259_26BC => 0x5F03_249F,               // Coolboy II, reordered PRG
            0xBE88_D80E => 0xEABB_B630,               // Monster Maker, FS005
            0x22BD_BBA0 | 0x45BC_0480 => 0x62DD_E924, // Dragon Ball Z III, FS005
            0x51E9_CD33 => 0xE4A2_91CE,               // World Hero, VRC4
            0x9F1D_65B8 | 0x2611_F21F => 0xD786_38EC, // Dragon Quest, Dendy
            // Hanjuku Hero uses Dendy timing and a password instead of a battery.
            0xC943_11BE => {
                return Some(*b"NES\x1A\x10\x00\x40\x08\x00\x00\x07\x07\x03\x00\x00\x01")
            }
            _ => return playchoice_without_prom(payload_crc32),
        };
        lookup_record(reference)
    })
}

// Legacy PlayChoice-10 images retaining the 8 KiB instruction ROM but
// missing the two 16-byte PROMs. Match the entire payload: a home cartridge
// can have identical PRG and CHR. The full record supplies the board, input
// device and actual CHR size even if iNES included the instruction ROM in CHR.
fn playchoice_without_prom(payload_crc32: u32) -> Option<[u8; 16]> {
    let reference = match payload_crc32 {
        0x9615_209F => 0x47AB_4D52, // 1942
        0x04D0_D47C => 0x3FD9_420A, // Balloon Fight
        0x0DE4_E22C => 0xBE19_1844, // Baseball
        0x1EED_0D38 => 0xD624_E908, // Baseball Stars
        0xFFF2_24B4 => 0x1248_895C, // Captain Skyhawk
        0xB200_01F4 => 0x7F87_79F4, // Castlevania
        0xFA14_597E => 0x5C16_DC2F, // Chip 'n Dale: Rescue Rangers
        0xA86E_3704 => 0xD431_825B, // Contra
        0x80C2_27AD => 0x0E00_4847, // Double Dragon
        0x08B0_4364 => 0x1074_05C7, // Double Dribble
        0x5348_65C6 => 0x141F_F4EE, // Dr. Mario
        0x4C9B_6D43 => 0x9E09_371D, // Duck Hunt
        0xFFEF_86C8 => 0x2C25_A6E0, // Excitebike
        0x941B_A912 => 0x806E_5CD7, // Fester's Quest
        0xFDB1_917E => 0x3519_3823, // Gauntlet
        0x6E2E_53C3 => 0xE855_1F28, // Golf
        0x801A_6D23 => 0xAD0B_71E2, // The Goonies
        0xA308_A153 => 0x5ACB_D785, // Gradius (rev1)
        0x0D8A_30A2 => 0xA080_E7E1, // Gradius (rev0)
        0xFE35_D144 => 0x70E4_39DA, // Hogan's Alley
        0x4665_2449 => 0x8D9F_4989, // Kung Fu
        0x0783_8EF9 => 0x407D_C088, // Mario Bros.
        0x1C55_4D9B => 0x3125_DB22, // Mario's Open Golf
        0x2754_87E8 => 0x863F_DEB8, // Mega Man III
        0x3409_413F => 0x6CF3_116A, // Metroid
        0x580A_A5E7 => 0xB690_0E4F, // Mike Tyson's Punch-Out!!
        0xBB4B_6DF7 => 0xA2E6_4E5E, // Ninja Gaiden
        0x35F9_9BC3 => 0x5C9D_57DA, // Ninja Gaiden II - The Dark Sword of Chaos
        0xCCF6_BDB2 => 0xC958_9199, // Ninja Gaiden III - The Ancient Ship of Doom
        0x8EE9_8523 => 0x5EA8_DEF3, // Nintendo World Cup
        0x5BD2_5A65 => 0xAA9A_34A4, // Odd Mario Bros. 3
        0xF539_9C3C => 0xB71C_79A7, // Pin*Bot
        0xEFF2_F2BC => 0x2AC4_817F, // Power Blade
        0xBE9C_42C9 => 0x29B2_F488, // Pro Wrestling
        0x6988_5E71 => 0xE841_518E, // R.C. Pro-Am
        0x900C_F570 => 0x44B0_5F06, // Rad Racer
        0x9B8B_B2F2 => 0x998B_FC08, // Rad Racer 2
        0x3F21_D4B3 => 0xA1B9_158D, // Rockin' Kats
        0xB24A_BC55 => 0xEFE2_D423, // Rush'n Attack
        0x3197_30E3 => 0xC883_37AE, // Rygar
        0x83FA_64D7 => 0x2D41_7253, // Solar Jetman: Hunt for the Golden Warpship
        0x78BD_F588 => 0xCD47_382E, // Super C
        0xF21A_F99C => 0xB99F_6CD0, // Super Mario Bros.
        0x5EFC_27D6 => 0x8BC5_88CB, // Super Mario Bros. 2
        0xED67_811E => 0xAA9A_34A4, // Super Mario Bros. 3
        0xBF7D_A720 => 0x8026_71E0, // Tecmo Bowl
        0x250A_8EAA => 0xB04C_53F1, // Teenage Mutant Ninja Turtles
        0x839F_2F71 => 0x0496_DD98, // Teenage Mutant Ninja Turtles II: The Arcade Game
        0x832C_3B9F => 0x04EF_48F1, // Tennis
        0xFB7F_90FA => 0x167C_5EDB, // Track & Field
        0x8B0E_1235 => 0x989B_AF84, // Trojan
        0xBBC4_4E39 => 0x6A51_9A5E, // Volleyball
        0xFA46_C411 => 0x32F7_CC4E, // Wild Gunman
        0xE9B7_DBA7 => 0x17EA_92A8, // Yo! Noid
        _ => return None,
    };
    let mut header = lookup_record(reference)?;
    header[14] = 1; // Only the instruction ROM is present.
    Some(header)
}

/// Only request a full payload checksum for a known malformed NES 2.0
/// header. A missing instruction ROM alone does not rule out an arcade board.
pub fn lookup_nes2_correction(
    header: &[u8; 16],
    checksum: impl FnOnce() -> u32,
) -> Option<[u8; 16]> {
    let expected = match &header[4..] {
        // Caltron 9-in-1 prototype encodes both sizes one nibble too high.
        [0, 0, 0x50, 0x88, 1, 0x12, 0, 0, 0, 0, 0, 0] => 0xC4B9_4BD5,
        // Super Mario & Sonik 2 rev0 also circulates with the database header.
        [8, 16, 0xB0, 0x58, 0, 0, 0, 0, 0, 0, 0, 1] => 0xA4AF_5B7B,
        // These home releases have a spurious PlayChoice flag and a stray
        // console code in byte 13. Preserve their board and RAM declarations.
        [_, _, _, 0x0A, 0, 0, 0, 7, 0, 2, 0, 0] => {
            match (checksum(), &header[4..7]) {
                (0x4D95_416E, [8, 0, 0x21]) // Castlevania Improved Controls v1.1
                | (0x49E0_BD58, [16, 0, 0x21]) // Contra Aoi v1.8
                | (0xBDA6_72A1, [16, 0, 0x21]) // Contra Red Falcon War v2.1
                | (0xD975_1295, [8, 16, 0x10]) => {} // Ninja Gaiden Dragon Scroll v1.0
                _ => return None,
            }
            let mut clean = *header;
            clean[7] &= !3;
            clean[13] = 0;
            return Some(clean);
        }
        _ => return None,
    };
    if checksum() != expected {
        return None;
    }
    lookup_record(expected)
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
            // Super Mario & Sonik 2 rev0 draws the sprite-zero background
            // in the vertical pair. Horizontal mirroring stalls at $C206.
            if payload_crc32 == 0xA4AF_5B7B {
                header[6] |= 1;
            }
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
