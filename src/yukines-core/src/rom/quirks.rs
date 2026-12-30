//! Cartridge-specific recognition and compatibility rules.
//!
//! Header rules see the whole payload. Board construction uses the original
//! PRG and CHR identity even after a verified in-memory repair. Multicarts
//! can change the visible game later, when their PRG windows are remapped.

use super::header_db::{lookup_header, lookup_record};
use super::patcher::crc32;
use super::repair::Repair;
use super::CartData;
use crate::ppu::Mirroring;

// Revisions used at more than one stage of loading.
const PEPSIMAN: u32 = 0xB8D3_A0DF;
const COOLBOY_II: u32 = 0x9259_26BC;
const FANCY_BROS: u32 = 0x4049_8C2C;
const SUPER_MARIO_SONIK_2_REV0: u32 = 0xA4AF_5B7B;
const BT686_BIOS: u32 = 0xB430_0B49;
const BT686_BT040: u32 = 0xC52D_BBB9;
const PEC9388_T1037: u32 = 0xA385_B194;
const PEC9588: u32 = 0xFE31_765B;
const PEC9588_PB: u32 = 0xE44A_C322;
const SHUQIYU_LESSONS: [u32; 3] = [0x2D91_EC4A, 0x8E51_97E9, 0xCE7D_2A16];

// Header corrections ---------------------------------------------------------

/// Known raw firmware revisions without a database entry or an iNES header.
pub(super) fn headerless_fallback(path: &str, len: usize) -> Option<[u8; 16]> {
    if len == 512 * 1024
        && std::path::Path::new(path)
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("SB2000.BIN"))
    {
        return Some(*b"NES\x1a\x20\x00\xa0\x5b\x02\x00\x07\x0d\x03\x0b\x00\x41");
    }
    None
}

pub(super) fn adjust_database_header(payload_crc32: u32, header: &mut [u8; 16]) {
    // Super Mario & Sonik 2 rev0 draws the sprite-zero background
    // in the vertical pair. Horizontal mirroring stalls at $C206.
    if payload_crc32 == SUPER_MARIO_SONIK_2_REV0 {
        header[6] |= 1;
    }
}

/// Called only after an exact database lookup failed.
pub(super) fn legacy_header(payload_crc32: u32) -> Option<[u8; 16]> {
    // These legacy revisions share the board and memory sizes of a
    // catalogued release. Keep the image's own CRC for saves and quirks.
    let reference = match payload_crc32 {
        0xA762_2FBB => 0xA7B0_536C, // Wario Bros. 2, Don Doko Don 2 (TC0190FMC+IRQ)
        PEPSIMAN => 0xE40B_4973,    // PepsiMan, Metro-Cross (Namco 108)
        0xE09A_CAE2 => FANCY_BROS,  // Fancy Bros. with one trailing NUL
        COOLBOY_II => 0x5F03_249F,  // Coolboy II, reordered PRG
        0xBE88_D80E => 0xEABB_B630, // Monster Maker, FS005
        0x22BD_BBA0 | 0x45BC_0480 => 0x62DD_E924, // Dragon Ball Z III, FS005
        0x51E9_CD33 => 0xE4A2_91CE, // World Hero, VRC4
        0x9F1D_65B8 | 0x2611_F21F => 0xD786_38EC, // Dragon Quest, Dendy
        // Hanjuku Hero uses Dendy timing and a password instead of a battery.
        0xC943_11BE => return Some(*b"NES\x1A\x10\x00\x40\x08\x00\x00\x07\x07\x03\x00\x00\x01"),
        _ => return playchoice_without_prom(payload_crc32),
    };
    lookup_record(reference)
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
        // Both PEC-9588 systems boot from a fixed last 16 KiB bank. They
        // and their PB expansion card were distributed as PEC-586 (257).
        [16 | 32, 0, 0x11, 8, 1, 0, 7, 7, 3, 0, 0, 0x24] => {
            if !matches!(
                (header[4], checksum()),
                (32, PEC9588 | 0x8E6B_53DA) | (16, PEC9588_PB)
            ) {
                return None;
            }
            let mut corrected = lookup_record(PEC9588)?;
            corrected[4] = header[4];
            return Some(corrected);
        }
        // Caltron 9-in-1 prototype encodes both sizes one nibble too high.
        [0, 0, 0x50, 0x88, 1, 0x12, 0, 0, 0, 0, 0, 0] => 0xC4B9_4BD5,
        // Super Mario & Sonik 2 rev0 also circulates with the database header.
        [8, 16, 0xB0, 0x58, 0, 0, 0, 0, 0, 0, 0, 1] => SUPER_MARIO_SONIK_2_REV0,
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

/// A King Kong 2 conversion underreports CHR on the independent-slot trainer board.
pub(super) fn adjust_trainer_chr_size(header: &mut [u8; 16], payload_len: usize) {
    if header[5] == 8 && payload_len == 512 + usize::from(header[4]) * 16384 + 128 * 1024 {
        header[5] = 16;
    }
}

/// Only for legacy images without an authoritative header or a known trainer.
pub(super) fn legacy_prg_header(header: &[u8; 16], payload: &[u8]) -> Option<[u8; 16]> {
    // Expanded Tenchi o Kurau II revisions labeled as MMC3 still run code
    // from $5000-$5FFF. The fixed interrupt routines at $EF69-$F0D5 identify
    // the matching 198/199 board and distinguish the PAL and NTSC releases.
    if !matches!(header[4], 40 | 64) || header[5..8] != [0, 0x43, 0] {
        return None;
    }
    let prg = payload.get(..usize::from(header[4]) * 16384)?;
    if !prg.ends_with(&[0xD8, 0xFF, 0xD6, 0xF0]) {
        return None;
    }
    let fixed = prg.last_chunk::<16384>()?;
    let reference = match (header[4], crc32(&[&fixed[0x2F69..0x30D6]])) {
        (40, 0x2E81_525D) => 0xE9F8_E01C,
        (40, 0x4179_19B7) => 0xAD73_0AF3,
        (64, 0xBADF_DC13) => 0x19B9_E732,
        _ => return None,
    };
    lookup_header(reference)
}

// Board and program compatibility --------------------------------------------

fn computer_image(cart: &CartData) -> bool {
    !cart.from_unif
        && !cart.trainer
        && !cart.battery
        && cart.submapper == 0
        && cart.chr_is_ram
        && cart.chr_rom_size == 0
        && cart.console_type == 0
        && cart.misc_rom.is_empty()
}

fn legacy_computer(cart: &CartData, mirroring: Mirroring) -> bool {
    !cart.nes2 && cart.input_device == 0 && cart.mirroring == mirroring && computer_image(cart)
}

fn pec_image(cart: &CartData) -> bool {
    cart.nes2
        && cart.mirroring == Mirroring::Vertical
        && cart.tv_system == 3
        && cart.input_device == 0x24
        && cart.chr_ram_size == 8192
        && cart.prg_ram_size == 8192
        && cart.chr_ram_save_size == 0
        && cart.prg_ram_save_size == 0
        && computer_image(cart)
}

/// Keep the selected image's checksum and save path. Present the motherboard
/// ROM on the main bus and the inserted card on the expansion bus.
pub(super) fn pair_learning_card(cart: &mut CartData) -> crate::error::EmuResult<()> {
    let (name, size, crc) = match cart.quirk {
        RomQuirk::Pec9388Card => ("Pyramid PEC-9388 (T1037)", 256 * 1024, PEC9388_T1037),
        RomQuirk::Pec9588Card => ("Pyramid PEC-9588", 512 * 1024, PEC9588),
        RomQuirk::Batong if cart.rom_crc32 == BT686_BT040 => {
            // BT040 has a built-in System V3.0 behind the second chip select.
            cart.misc_rom = cart.prg.split_off(512 * 1024);
            return Ok(());
        }
        RomQuirk::Batong if cart.rom_crc32 != BT686_BIOS => {
            ("[BIOS] Batong BT-686", 512 * 1024, BT686_BIOS)
        }
        _ => return Ok(()),
    };
    let bios = super::loader::companion_prg(&cart.rom_path, name, size, crc)?;
    cart.misc_rom = std::mem::replace(&mut cart.prg, bios);
    Ok(())
}

impl CartData {
    /// PRG size of the file whose path and checksum the frontend reports.
    /// Pairing a card with a motherboard ROM changes the CPU-visible chip.
    pub fn source_prg_len(&self) -> usize {
        match self.quirk {
            RomQuirk::Batong if self.rom_crc32 == BT686_BT040 => {
                self.prg.len() + self.misc_rom.len()
            }
            RomQuirk::Batong | RomQuirk::Pec9388Card | RomQuirk::Pec9588Card
                if !self.misc_rom.is_empty() =>
            {
                self.misc_rom.len()
            }
            _ => self.prg.len(),
        }
    }
}

/// A verified hardware or program difference for one family of ROM revisions.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum RomQuirk {
    #[default]
    None,
    MiniMixBionicCommando,
    MiniMixStrider,
    MiniMixInx,
    Mmc1ResetToBankZero,
    Mmc1ClockBothRmwWrites,
    Mmc1FiveBitPrg,
    InnerChrA17,
    ResetToFirstPrg,
    InhibitBootFrameIrq,
    InhibitFirstFieldPpuWrites,
    InhibitFrameIrqOnStrobe,
    Mmc5FirstRamSocket,
    Mmc5MaskPcmEndIrq,
    FfeResetMapping,
    Vrc4WorkRam2K,
    Vrc7BootRam,
    SolderPadOne,
    BoogermanWiring,
    DirectMmc3Prg,
    Fk23NromMenu,
    FixedWorkRam,
    Fs005Mmc3Mirroring,
    SeedFrameReady,
    SwappedPrgGroups,
    Batong,
    BbkVoice,
    Pec9388,
    Pec9388Card,
    Pec9588Card,
    ShuQiYuSpeech,
    Zoson,
    FixedChrRamPages,
    N163MenuRam,
    Namco340,
    RegionSolderPad,
    RestoreJyMenu,
    Mapper242Sub3,
    RotatedPrgFragments,
    BandaiGpio,
    Mapper45Latch,
    InvertChrA18,
    InvertChrA19,
    Mapper280Latch,
    InvertPrgA20,
    InvertPrgA21,
    SoccerPrgOrder,
    SevenGameChipOrder,
    /// The original board number still identifies states and movie files.
    RepairedDump {
        board: u16,
    },
}

impl RomQuirk {
    /// The program in the expansion socket isn't included in the snapshot.
    /// Other boards under these mapper numbers also have different state layouts.
    pub(super) fn needs_computer_id(self) -> bool {
        matches!(
            self,
            Self::Batong | Self::BbkVoice | Self::Pec9388Card | Self::Pec9588Card | Self::Zoson
        )
    }

    pub(crate) fn prepare(cart: &mut CartData) -> Self {
        use RomQuirk::*;

        if let Some(board) = repair_dump(cart) {
            return RepairedDump { board };
        }

        match (cart.mapper_number, cart.rom_crc32) {
            // Voice No. 2 (Yingyongti Daquan): a 1 MiB base program and
            // 512 KiB lessons. Its reset vector selects 8 KiB page $7F.
            (171, 0xF370_4FC0)
                if legacy_computer(cart, Mirroring::Vertical) && cart.prg.len() == 1536 * 1024 =>
            {
                cart.input_device = 0x26;
                cart.tv_system = 3;
                BbkVoice
            }
            // G2002 starts in the last BIOS bank and executes code copied
            // to $4800. The iNES number is shared with an address-latch multicart.
            (174, 0xBCE1_B56C)
                if legacy_computer(cart, Mirroring::Horizontal) && cart.prg.len() == 128 * 1024 =>
            {
                cart.input_device = 0x24;
                cart.tv_system = 3;
                Zoson
            }
            // PEC-9588 PB learning card, selected by the host's slot 2 entry.
            (164, PEC9588_PB) if pec_image(cart) && cart.prg.len() == 256 * 1024 => Pec9588Card,
            // BT-686 uses address strobes at $4100 and a $4500 bank latch.
            // The BIOS scans a parallel keyboard and has no Yuxing adapter.
            (169, crc)
                if legacy_computer(cart, Mirroring::Horizontal)
                    && matches!(
                        (crc, cart.prg.len()),
                        (BT686_BIOS | 0x0A30_4C7A | 0xE797_6C10 | 0xEA66_AC41 | 0x0481_68E4, 0x80000)
                            | (BT686_BT040 | 0xDBD1_A903, 0x100000)
                    ) =>
            {
                cart.input_device = 0x26;
                cart.tv_system = 3;
                Batong
            }
            // ShuQiYu 36-pin cards with a minimal host. They multiplex
            // PS/2 clock and data on $4017 D0 while scanning D1-D4.
            (178, crc)
                if (SHUQIYU_LESSONS.contains(&crc) || matches!(crc, 0xE3D2_99BE | 0x36F4_6ED6))
                    && legacy_computer(cart, Mirroring::Vertical)
                    && cart.prg.len() == 1024 * 1024 =>
            {
                cart.input_device = 0x40;
                cart.tv_system = 3;
                // The three information technology lessons feed the PE
                // decoder a nibble at a time at $5800.
                if SHUQIYU_LESSONS.contains(&crc) {
                    ShuQiYuSpeech
                } else {
                    None
                }
            }
            // The PEC-9388 host has the sparse menu wiring of the larger
            // board, but its dump omits the separate expansion sockets.
            (257, PEC9388_T1037 | 0xF137_1ED2)
                if pec_image(cart) && cart.prg.len() == 256 * 1024 => Pec9388,
            // PEC-9388 PB, Knowledge, and the two Chinese editor cards.
            // The short 96 KiB dump has no fourth bank.
            (257, crc)
                if pec_image(cart)
                    && matches!(
                        (crc, cart.prg.len()),
                        (0x875B_F4A7, 0x10000)
                            | (0x2BCD_4E88 | 0xB16E_4F14, 0x20000)
                            | (0xD805_50AE, 0x18000)
                    ) => Pec9388Card,
            // Mini Mix handheld releases substitute host opcodes for NES instructions.
            (1, 0xF540_474E) => MiniMixBionicCommando,
            (1, 0x5EC8_86A4) => MiniMixStrider,
            (4, 0xA55F_66D7) => MiniMixInx, // Mighty Final Fight

            // Reset vectors depend on the initial bank before the first register write.
            (1, 0xD73F_6974 | 0x63EE_59F8) => Mmc1ResetToBankZero, // Nm vs. Ji, both builds
            (2, 0x6D61_8DDD) => ResetToFirstPrg, // Wolfling 1.1 copies code from $898D
            (34, 0xAE1A_88A9) => ResetToFirstPrg, // Little Encyclopedia 2-in-1 menu
            (6, 0xA140_09AF) => FfeResetMapping, // F4067 Sangokushi checks $8000 after $42FF
            (281, 0xE7D7_FA3C) => RestoreJyMenu, // JY-088 Super HiK 5-in-1 needs its $FF00 vector

            // These conversions enable interrupts before configuring $4017.
            (3, 0x189A_CA12) // Fami-kan
            | (4, 0xFFB3_E74A) // Colour 2001 Streetfighter II
            | (4, 0x08F3_544B) // The King of Fighters '99
            | (4, 0x2CC4_08D8) // Sonic 3D Blast 6, MMC3 conversion
            | (45, 0x1C8E_23CE) // VT-414 5-in-1
            | (134, 0x12E6_C142) // Super 6-in-1
            | (176, 0x1CA0_423E | 0x7ACD_65D3 | 0x7CC9_5A3E | 0x40ED_9C3B) // YH-702/605/713/714
            | (256, 0x100F_2760 | 0x0688_6D00) => InhibitBootFrameIrq, // Explorer / Square
            // Shot Put (VT03 SDK). CLI at $F49D lets a pending APU frame IRQ
            // re-enter $F480 after every RTI. The handler acknowledges only $4103.
            (256, 0x5B00_5C61) if cart.nes2 && !cart.from_unif && cart.submapper == 0
                && cart.console_kind == super::ConsoleKind::Vt03 && !cart.trainer && !cart.battery
                && cart.prg.len() == 32 * 1024 && cart.chr_rom_size == 0
                && cart.misc_rom.is_empty() => InhibitBootFrameIrq,
            // The fighting game in these compilations only acknowledges
            // the mapper at $FB0E. A pending frame IRQ immediately re-enters.
            (45, 0x05EA_FB72) // JY-307 Super 3-in-1
            | (45, 0x8C5F_FBBD) // K-7006 Super HiK 7-in-1
            | (45, 0xA970_0964) // K-12B PCB 3-in-1, third game
            | (45, 0x5A88_0850) // VT4279 4-in-1
            | (45, 0xD9AB_1ED0) // QL408 3-in-1
            | (45, 0x4856_C270) // KB00LPCB 3-in-1
            | (45, 0x570E_31F2) // JY313 3-in-1
            // YH-322 Super 3-in-1 enters the first game's $C143 IRQ
            // handler before the indirect vector at $009C is initialized.
            | (134, 0xE902_B515)
                if cart.submapper == 0 && cart.prg.len() == 0x80000
                    && cart.chr_rom_size == 0x80000 => InhibitBootFrameIrq,
            (3, 0x5550_42B3) => InhibitFirstFieldPpuWrites, // Taabou rev. 0 enables NMI early
            // Super Snake (PD and 菜菜学堂 Chinese) polls both pads with STA
            // $4016,X. The write to $4017 would re-enable unhandled frame IRQs.
            (4, 0x75FA_C84A | 0x32AD_F32F) => InhibitFrameIrqOnStrobe,
            (1, 0x9A4B_D541) => Mmc1ClockBothRmwWrites, // Polynes clocks five bits with three instructions

            // TPU Hitler no Fukkatsu (Chinese, 288 KiB) selects font banks
            // $0F/$10 via $E000 and keeps its reset code in page $11.
            (1, 0x74FC_4122) if !cart.nes2 && cart.chr_is_ram
                && cart.prg.len() == 18 * 16384 => Mmc1FiveBitPrg,

            // JY802 7-in-1 uses $80/$30/$1F/$B0 for its menu and then
            // selects $31 and $B3. A17 must come from the inner registers
            // to show both the blank tile in $131 and the font in $1B3.
            (45, 0x10E3_D721) if !cart.nes2 && !cart.from_unif && cart.submapper == 0
                && cart.prg.len() == 0x100000 && cart.chr_rom_size == 0x100000 => InnerChrA17,
            // Battletoads & Double Dragon 4 Players v0.9 (NakeuD2007).
            // The bank trampoline calls JMP ($6000) after saving A/X/Y at
            // $6002-$6004. The published header omits this RAM chip.
            (7, 0x31CB_CD41) if cart.nes2 && !cart.from_unif && !cart.battery
                && cart.submapper == 2 && !cart.trainer && cart.console_type == 0
                && cart.prg.len() == 512 * 1024 && cart.chr_is_ram
                && cart.prg_ram_size == 0 && cart.prg_ram_save_size == 0 => FixedWorkRam,

            // 神秘金三角 (The Hyrule Fantasy), FS005 restorations rev0/rev1
            // and the MMC3-labelled dump. All three need four battery pages
            // but write $0F/$0E for horizontal/vertical scrolling. Treating
            // D1 as single-screen loses the sprite-zero tile at the room edge.
            (176, 0xF07C_21E3 | 0xA87D_862F) | (4, 0x2C3A_D058)
                if cart.nes2 && !cart.from_unif && cart.console_type == 0
                    && cart.battery && !cart.trainer && cart.prg.len() == 128 * 1024
                    && cart.chr_is_ram && cart.chr_ram_size == 8192 && cart.prg_ram_size == 0
                    && matches!((cart.mapper_number, cart.submapper, cart.prg_ram_save_size),
                        (176, 2, 32768) | (4, 0, 8192)) => Fs005Mmc3Mirroring,

            // Go-Go! Ice Challenge Ultimate 1.0 keeps a bank index at $606B.
            (5, 0xE6A5_AF64) if cart.nes2 && !cart.battery
                && cart.prg_ram_size == 0 && cart.prg_ram_save_size == 0 => Mmc5FirstRamSocket,
            // Saint Seiya: Ougon Densetsu (Chinese 1.0, 汉化你妹) ends
            // the intro with $5010=$FF at $8959. The next zero byte trips
            // a PCM IRQ before the game initializes its vector at $7C07.
            (5, 0xFD45_5096) if !cart.nes2 && !cart.from_unif && cart.battery
                && cart.prg.len() == 0x100000 && cart.chr_rom_size == 0x40000 => Mmc5MaskPcmEndIrq,
            // FC Music 25-in-1 (Namcot 163, 2023-08-14) selects sound RAM
            // with $F800=$80 but still uses $6000 as its menu copy counter.
            // Protecting that window leaves DEC $6000 / BNE at $8920 spinning.
            (19, 0x2DC8_AFF7) if cart.nes2 && cart.submapper == 0
                && cart.prg.len() == 512 * 1024 && cart.chr_rom_size == 8192
                && cart.prg_ram_size == 8192 && cart.prg_ram_save_size == 0 => N163MenuRam,
            // Parodius (English) reads $6200-$67FF despite omitting the RAM size.
            (23, 0xA24C_6E22) if cart.submapper == 2
                && cart.prg_ram_size == 0 && cart.prg_ram_save_size == 0 => Vrc4WorkRam2K,
            // Street Blaster V Turbo 20 and the alternate Cony dump need pad 1 for title data.
            (83, 0x3903_73DA | 0x797E_B9FB) => SolderPadOne,
            // Lagrange Point (Chinese 1.1, 未名 + 汉化你妹) dispatches
            // through $6409 at $8A0F before the first write to $E000.
            (85, 0xBEEE_D987) if cart.nes2 && cart.submapper == 0 && cart.battery
                && cart.prg.len() == 0x100000 && cart.chr_is_ram
                && cart.prg_ram_save_size == 8192 && cart.chr_ram_size == 32768 => Vrc7BootRam,
            // Boogerman and the matching test image predate the submapper assignment.
            (114, 0x80EB_1839 | 0x071E_4EE8) if !cart.nes2 => BoogermanWiring,
            // Rockman 5 bilingual (2023-05-12) has reset vectors only in the upper half.
            (115 | 248, 0x81EB_D060) if !cart.nes2 => DirectMmc3Prg,
            // YHC-FK8141-00 4-in-1 starts in the first 512 KiB. Its $FB80
            // trampoline sets $5FF0-$5FF2 before entering the upper NROM menu.
            // The menu's $FD/$FE writes must leave pages 0/1 selected for
            // King of Mandola's $B499 reset entry in its second 8 KiB page.
            (176, 0xD4C4_7179) if !cart.nes2 && !cart.from_unif && !cart.battery
                && cart.prg.len() == 0x100000 && cart.chr.len() == 0x100000 => Fk23NromMenu,
            // These FK23 menus need $6000 RAM while $A001.7 is clear.
            // The board also checks the effective subtype after iNES size detection.
            (176, 0x5D06_1E04 | 0xD2A4_A9C6 | 0x3597_4F2C) // YH-602
            | (176, 0x0F05_C0E6 | 0x80F1_E11E) // YH-701
            | (176, 0x5B17_FB27 | 0x0881_169E) // YH-801
            | (176, 0x05E4_3745 | 0x31CA_DEF3) => FixedWorkRam, // YH-904 and [h1]
            (178, 0x0EBB_AE77) if cart.submapper == 0 => SeedFrameReady, // S18 4-in-1 waits on $07FE
            // GameStar Y2K Education Computer 32-in-1 and the two Coolboy
            // 宠物小精灵 releases store 32 KiB PRG pages in group-major order.
            (178, 0xF834_F634) if cart.nes2 && !cart.from_unif && cart.submapper == 0
                && cart.prg.len() == 1024 * 1024 && cart.chr_is_ram
                && !cart.trainer && cart.input_device == 0x28 => SwappedPrgGroups,
            // Coolboy II (traditional) and IV (simplified).
            (178, COOLBOY_II | 0xB0B1_3DBD) if cart.submapper == 0
                && cart.prg.len() == 1024 * 1024 => SwappedPrgGroups,
            // Captain Tsubasa II (protection #2 and the two Waixing translations)
            // uploads and reads back the same glyphs after switching to CHR $80.
            (195, 0x396A_5F92 | 0x9277_7B79 | 0x6595_D2D1) => FixedChrRamPages,
            (210, 0xBD52_3011) if cart.submapper == 1 => Namco340, // Dream Master, early 175 header
            (264, 0xC5FA_FE2C) => RegionSolderPad, // Master Fighter VI' selects the pad by TV system
            // The Bandai ZR1313 advertises standard pads but polls GPIO at $4026.
            (405, 0xE2FB_B532) if cart.input_device == 1 => BandaiGpio,

            // Early multicart numbers still identify the original save files.
            (301, 0x4AE9_EE7D) => Mapper242Sub3, // CK-001/002 4-in-1
            (411, 0xC1A0_E1F2) => Mapper45Latch, // JY-212 Super 6-in-1
            (454, 0x45FA_B9D7) => Mapper280Latch, // K-3017 100-in-1

            // Select the address lines used by early dumps without altering the image.
            // 126 must inspect the current chips. They may already have been
            // reordered on an earlier build of this same cartridge.
            (126, _) if !cart.chr_is_ram && cart.chr.len() >= 0x100000
                && inverted_chr_a18(crc32(&[&cart.prg, &cart.chr]), cart.chr.len())
                => InvertChrA18,
            (347, 0xFA4D_AC91) => RotatedPrgFragments, // Kaiser Doki Doki Panic
            (538, 0xA8C6_D77D) => SoccerPrgOrder, // Super Soccer Champion
            // BS-400/300 and GD-106 multicarts store the 512 KiB CHR halves in reverse order.
            (422, 0x6D61_FE21 | 0x3FF4_6175 | 0xA3FF_9D9B | 0x2BDD_0FC2 |
                0x5789_017D | 0x46A0_1871 | 0x2466_B80A) if cart.chr.len() == 0x100000 => InvertChrA19,
            // BS-4040 revisions reverse the two halves of the populated PRG chip.
            (534, 0x871C_FD16) if cart.prg.len() == 0x200000 => InvertPrgA20,
            (534, 0xB272_4618 | 0x42A9_219D) if cart.prg.len() == 0x400000 => InvertPrgA21,
            // 超年度 7-in-1 組合卡 (3927.0) needs both 512 KiB chips restored to reset order.
            (3927, 0xED2E_AE53) => SevenGameChipOrder,
            _ => None,
        }
    }

    /// Mini Mix handhelds encode host operations in place of a serial
    /// write, a wait and a delay loop. Only decode the affected PRG sites.
    #[inline]
    pub(crate) fn mmc1_prg_byte(self, offset: usize, value: u8) -> u8 {
        use RomQuirk::{MiniMixBionicCommando, MiniMixStrider};
        match (self, offset, value) {
            (MiniMixBionicCommando, 0x3DCAA, 0xFB) | (MiniMixStrider, 0x3C130, 0xFB) => 0x8D, // STA abs
            (MiniMixBionicCommando, 0x3C123, 0xFF) | (MiniMixStrider, 0x3C161, 0xFF) => 0xA5, // LDA zp
            (MiniMixBionicCommando, 0x3C7BA..=0x3C7BF, 0xFA | 0xEA) => {
                // DEY/BNE then DEX/BNE, counting down Y for each X.
                [0x88, 0xD0, 0xFD, 0xCA, 0xD0, 0xFA][offset - 0x3C7BA]
            }
            _ => value,
        }
    }

    /// Mini Mix replaces the first INX of a four-byte stride in the fixed page.
    #[inline]
    pub(crate) fn mmc3_prg_override(self, addr: u16, prg: &[u8]) -> Option<u8> {
        (addr == 0xFEC9 && self == Self::MiniMixInx && prg.get(0x1FEC9) == Some(&0xFC))
            .then_some(0xE8)
    }

    /// Only accept a complete pair of reordered chips.
    pub(crate) fn ordered_chip_crcs(self) -> Option<(u32, u32)> {
        (self == Self::SevenGameChipOrder).then_some((0xAB21_B5EA, 0xB49C_3951))
    }
}

/// Gamezone 118-in-1 AT-207 and Power Joy 84-in-1 PJ-008 invert CHR A18.
/// Mapper 126 checks the chips as supplied, even when the header CRC is absent.
pub(crate) fn inverted_chr_a18(prg_chr_crc: u32, chr_len: usize) -> bool {
    chr_len >= 0x100000 && matches!(prg_chr_crc, 0xEAD8_0031 | 0x6FCB_C309)
}

// Multicart game identification ---------------------------------------------

pub(crate) const MMC3_EXTRA_IRQ_SCANLINE: i32 = 238;

/// Kick Master and Shougi Meikan need an extra IRQ clock only while their
/// code is visible. Read through the current PRG windows on each remap.
pub(crate) fn mmc3_extra_irq_clock(read_prg: impl Fn(u16) -> u8) -> bool {
    read_prg(0xF885) == 0xA2
        && read_prg(0xF886) == 0x08
        && read_prg(0xF887) == 0xCA
        && read_prg(0xF888) == 0xD0
        && read_prg(0xF894) == 0x20
        && read_prg(0xF895) == 0xA7
        && read_prg(0xF896) == 0xFA
        && read_prg(0xF897) == 0xAD
}

// Verified dump repairs ------------------------------------------------------

// Repairs apply to the in-memory chips before the board sees them. The
// original CRC, FM2 digest and mapper number continue to identify the file.
fn repair_dump(cart: &mut CartData) -> Option<u16> {
    use Repair::*;

    if cart.from_unif || cart.console_type != 0 || !cart.misc_rom.is_empty() {
        return None;
    }
    let mapper = cart.mapper_number;
    let prg = cart.prg.len();
    let chr = cart.chr_rom_size;
    if prg % 1024 != 0 || chr % 1024 != 0 || chr > cart.chr.len() || cart.chr_is_ram != (chr == 0) {
        return None;
    }
    let key = (
        mapper,
        cart.submapper,
        prg / 1024,
        chr / 1024,
        cart.rom_crc32,
    );
    if cart.trainer {
        // The ROM CRC excludes the trainer. Both the PRG/CHR pair and the
        // actual 512-byte conversion program must match.
        if cart.nes2 || cart.trainer_data.len() != 512 {
            return None;
        }
        match key {
            // Jarinko Chie [hM04]. The copier reset vector still points to
            // $5810 but the trainer's page setup stub now lives at $7010.
            (100, 0, 128, 256, 0x1BD5_EFEF)
                if !cart.battery && crc32(&[&cart.trainer_data]) == 0x70D7_4469 =>
            {
                return Repair::Bytes(&[(0x1FFFD, 0x70)]).apply(cart, 0x571B_7E5A);
            }
            // Minelvaton Saga [hM04]. Nine entry points share a page setter
            // at $7100. Its STA $2001 enables rendering while $F533 copies
            // code via $2007 into $0500. BIT preserves the instruction length
            // and cycles without changing PPUMASK. PLA/CMP replace its flags.
            (4, 0, 128, 128, 0xC405_4957)
                if cart.battery && crc32(&[&cart.prg, &cart.chr]) == cart.rom_crc32 =>
            {
                match crc32(&[&cart.trainer_data]) {
                    0xD750_6261 => cart.trainer_data[0x103] = 0x2C,
                    0xA261_8A3E => {} // Already repaired on an earlier build.
                    _ => return None,
                }
                return Some(100);
            }
            _ => return None,
        }
    }
    if !cart.nes2 || !cart.trainer_data.is_empty() {
        return None;
    }
    // Match the effective header after ordinary database correction. Sizes
    // are in KiB. Each entry also pins the complete result of the repair.
    #[rustfmt::skip]
    let (expected, repair) = match key {
        // Early Waixing/Nanjing dumps crossed PRG A15/A16, plus A19/A20
        // on 2 MiB carts. The original 162/163 labels also vary by dump.
        // Each result below is the CRC of the corresponding linear image.
        (163, 0, 2048, 0, 0x2DA3_A49C) => (0x99FE_9AB5, Waixing), // 时空斗士 - Pegasus Senya
        (163, 0, 2048, 0, 0x3869_DB94) => (0x82F2_04AE, Waixing), // 梁山英雄
        (163, 0, 2048, 0, 0x8F9B_2B38) => (0x8589_652D, Waixing), // 农场小精灵
        (162 | 163, 0, 512, 0, 0x4CE0_82F8) => (0xBBAB_3A61, Nanjing), // 拳皇R-1 - 最强格斗王
        (162 | 163, 0, 1024, 0, 0x5741_4FB6) => (0x222A_136A, Nanjing), // 武侠天地
        (162 | 163, 0, 2048, 0, 0x9792_39DE) => (0xEBC6_E2E2, Nanjing), // 毁灭之神
        (162 | 163, 0, 1024, 0, 0xEFF9_6E8A) => (0xE08A_B52E, Nanjing), // 魔兽世界 - 恶魔猎人
        (163, 0, 1024, 0, 0x0544_44A0) => (0xB35B_E92F, Nanjing), // 圣斗士星矢 - 北欧突击篇
        (163, 0, 2048, 0, 0x5E66_E6C4) => (0xD6CB_B05D, Nanjing), // Naruto RPG - 火影忍者
        (163, 0, 1024, 0, 0x63C4_1F82) => (0xD7CD_5EFD, Nanjing), // World of Warcraft - Demon Hunter (pacnsacdave)
        (163, 0, 2048, 0, 0x696D_98E3) => (0x8C60_CECF, Nanjing), // 三国志 - 吕布传
        (163, 0, 2048, 0, 0x7829_C3A9) => (0x5108_AB7F, Nanjing), // 口袋宝石 - 金
        (163, 0, 2048, 0, 0x852B_DB36) => (0xA026_AE52, Nanjing), // 口袋宝石 - 红
        (163, 0, 2048, 0, 0x915C_5179) => (0x9826_6D3A, Nanjing), // 傲视三国志
        (163, 0, 2048, 0, 0x975F_64E2) => (0xA319_3C51, Nanjing), // 倚天屠龙记
        (163, 0, 1024, 0, 0x9BA5_18BA) => (0x15E5_0ECD, Nanjing), // 宠物高达战记
        (163, 0, 1024, 0, 0x9D8A_A034) => (0x6F94_C5E5, Nanjing), // Final Fantasy IV - 最终幻想4 - 光与暗 水晶纷争
        (163, 0, 1024, 0, 0x9DE1_0A91) => (0xD7A4_CBA5, Nanjing), // 七龙珠大冒险 - Dragon Ball
        (163, 0, 2048, 0, 0x9F19_7F2B) => (0x44AC_9C8E, Nanjing), // 三国群侠传
        (163, 0, 2048, 0, 0xA9C4_712A) => (0xA667_56AD, Nanjing), // 口袋钻石
        (163, 0, 2048, 0, 0xB41C_F445) => (0xB6F7_2A18, Nanjing), // 口袋宝石 - 蓝
        (163, 0, 2048, 0, 0xBC38_3C09) => (0x8EB1_B4CF, Nanjing), // 口袋水晶
        (163, 0, 1024, 0, 0xC2B0_2B71) => (0x3A61_3060, Nanjing), // 吞食天地 VI - 刘备传
        (163, 0, 1024, 0, 0xFC20_9609) => (0xDF27_B96C, Nanjing), // 三国大乱斗 - 战国 - Orochi

        // Super HiK SC-01. The first four 256 KiB CHR pages were rotated.
        (45, 0, 1024, 2048, 0x5FCA_83D0) =>
            (0x8256_5E4F, Chr(45, &[0, 2, 3, 1, 4, 5, 6, 7])),
        // YH-705 and ML-600. The middle two CHR quarters are transposed.
        (52, 0, 1024, 1024, 0x68FE_207F) => (0xB035_01F2, Chr(52, &[0, 2, 1, 3])),
        (52, 0, 1024, 1024, 0xE5D4_5FD6) => (0xDAC1_0E6C, Chr(52, &[0, 2, 1, 3])),
        // 戰國四川省 (Idea-Tek). The linear image uses the TXC Y output for CHR A14.
        (132, 0, 32, 32, 0x2A5F_4C5A) => (0xA915_4BBD, Chr(173, &[2, 1, 3, 0])),
        // Poker III 5-in-1. Both PRG revisions have the same scrambled CHR.
        // The 74LS374N uses register 6 for the two low CHR bank bits.
        (243, 0, 64, 64, 0x19C1_ED51) => (0xBE17_E27B, Chr(150, &[0, 2, 4, 6, 1, 3, 5, 7])),
        (243, 0, 64, 64, 0xF56D_6D46) => (0x52BB_626C, Chr(150, &[0, 2, 4, 6, 1, 3, 5, 7])),
        // Honey Peach. Interleave the two sets of eight 8 KiB CHR pages;
        // preserve this revision's distinct tile data.
        (243, 0, 32, 128, 0x695C_C180) =>
            (0xAC9D_4752, Chr(243, &[0, 8, 1, 9, 2, 10, 3, 11, 4, 12, 5, 13, 6, 14, 7, 15])),
        // Prima Soft 9999999-in-1. It is the PRG halves that need interleaving.
        (319, 0, 128, 64, 0xE5B9_AB1F) => (0xBBEC_4067, Prg(&[0, 4, 1, 5, 2, 6, 3, 7])),
        // 快打金卡终极挑战. The menu page is correct but the games follow in chip order.
        (344, 0, 512, 512, 0xD1CB_4336) => (0x090A_FA23, Prg(&[0, 3, 1, 2])),
        // JY-016 1997 Super Game 7-in-1. Each 256 KiB PRG chip was read twice
        // and the two 512 KiB CHR chips were read in reverse order.
        // A second board construction sees the de-duplicated 512 KiB PRG.
        (358, 0, 512 | 1024, 1024, 0x9FA0_AB3E) => (0xB551_1DA4, Jy016),

        // These NROM edits left sprite zero transparent over the counter
        // at X=88. Supply a single overlapping pixel for the $8150 wait.
        (0, 0, 32, 8, 0x3000_8503) => (0xC4FC_A68C, Bytes(&[(0x8FF5, 0x10)])), // Hänsel & Gretel
        (0, 0, 32, 8, 0xC376_EAC6) => (0xA664_6878, Bytes(&[(0x8FF5, 0x41)])), // TMTN Bros.
        // The Lost Levels 2 (2000-03-07) also has CPX instead of INC
        // at $91CD. On death, the remaining operand becomes a BRK.
        (0, 0, 32, 8, 0x187E_9D07) => (0xFF79_565C, Bytes(&[(0x8FF2, 8), (0x11CD, 0xEE)])),
        // PepsiMan (Metro-Cross). Tile 1 lost the single sprite-zero pixel
        // at X=0, Y=190 that signals the status-bar split at $C8C9.
        (206, 1, 32, 32, PEPSIMAN) => (0xAB11_A401, Bytes(&[(0xC016, 0x80), (0xC01E, 0x80)])),
        // Mad City (Wii U Virtual Console). Restore LDX #1 and RTS in the
        // vehicle update, leaving the revised graphics and colors intact.
        (1, 0, 128, 128, 0x1BFE_42AB) => (0x57D7_BD3C, Bytes(&[(0x15D8F, 0xA2), (0x15DB5, 0x60)])),
        // Fancy Bros still starts with a write to the multicart latch at $984F.
        // Rejoin the NROM initialization at LDA #$10 / STA $2000.
        (0, 0, 32, 8, FANCY_BROS) => (0xFAA3_F86C, Bytes(&[(0, 0x78), (1, 0xD8), (2, 0xA9)])),
        // The Bugs Bunny Birthday Bash (USA beta). Three damaged bytes
        // break the shift-by-two path of the attribute decoder at $8600.
        (4, 0, 128, 128, 0x85D0_2CD4) => (0x68DC_C78A, Bytes(&[
            (0x10600, 0xA5), (0x10604, 0x4C), (0x10608, 0x69),
        ])),
        // Girl Fighting. At Game Over a damaged STA $0302 at $BF0E
        // decodes as NOP / SLO / JMP $184A. The following BNE must reach
        // the RTS at $BF24. The resulting image matches the intact release.
        (116, 0, 128, 512, 0x3EAF_D012) => (0xBFDE_180C, Bytes(&[
            (0xBF0E, 0x8D), (0xBF0F, 0x02), (0xBF1E, 0x05),
        ])),
        // Magic Imp (3810) still vectors to an absent menu. Use the game's
        // reset and IRQ entries at $C0C2 and $C0C0.
        (176, 0, 128, 128, 0x2AD3_3909) => (0x1F09_FC2B, Bytes(&[
            (0x1FFFC, 0xC2), (0x1FFFD, 0xC0), (0x1FFFE, 0xC0), (0x1FFFF, 0xC0),
        ])),
        // Ganbare Goemon 2 (Virtual Console). Restore the nine substituted opcodes.
        (23, 3, 128, 128, 0x599B_6378) => (0x0CC9_FFEC, Bytes(&[
            (0x1098B, 0x20), (0x1C203, 0xAD), (0x1C208, 0xAD), (0x1D7BE, 0xAD),
            (0x1D7E7, 0x8D), (0x1D96C, 0x20), (0x1D972, 0xA9), (0x1F77D, 0x60),
            (0x1F782, 0x60),
        ])),
        // Ganbare Goemon Gaiden (Virtual Console). Four host opcodes differ from rev 1.
        (25, 3, 256, 256, 0x089B_6CCE) => (0x36D2_2AD5, Bytes(&[
            (0x0104B, 0xA9), (0x01057, 0x60), (0x3E650, 0xA2), (0x3E69C, 0x60),
        ])),
        // Gimmick! (Memorial Series). Restore only the substituted load
        // instructions. The last 24 CHR bytes belong to this specific dump.
        (69, 0, 256, 128, 0xC354_97E4) => (0x055B_285A, Bytes(&[
            (0x209FF, 0xB5), (0x340FA, 0xA5), (0x37263, 0xA5), (0x3A469, 0xA5),
            (0x3C006, 0xA5), (0x3D0C0, 0xA0), (0x3F051, 0xA9), (0x3F05E, 0xA9),
            (0x3F29A, 0xA5), (0x3F2A3, 0xA5), (0x3F2CB, 0xA6), (0x3F390, 0xA5),
            (0x3F39C, 0xA9), (0x3F3D3, 0xA0), (0x3F40E, 0xB9), (0x3F468, 0xA9),
            (0x3F4CA, 0xB1), (0x3F52F, 0xB1), (0x3F596, 0xB5), (0x3F601, 0xB9),
            (0x3F6FE, 0xA0), (0x3F88C, 0xB5), (0x3F8D7, 0xB5), (0x3FF13, 0xB9),
        ])),
        _ => return None,
    };
    repair.apply(cart, expected)
}
