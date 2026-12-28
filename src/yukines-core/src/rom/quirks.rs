//! Cartridge-specific wiring and boot behaviour, selected when the board is built.
//!
//! These profiles describe the actual PRG/CHR payload, independently of the
//! canonical header in `header_db`. They never replace the image identity or
//! enter a save state. Rebuilding the mapper also refreshes the profile.

use super::CartData;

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
    RealtecSplitLatch,
    OuterPrgA18,
    ResetToFirstPrg,
    InhibitBootFrameIrq,
    InhibitFirstFieldPpuWrites,
    InhibitFrameIrqOnStrobe,
    WritableTrainer,
    Mmc5FirstRamSocket,
    FfeResetMapping,
    Vrc4WorkRam2K,
    SolderPadOne,
    BoogermanWiring,
    DirectMmc3Prg,
    Fs005,
    Fk23NromMenu,
    FixedWorkRam,
    SeedFrameReady,
    SwappedPrgGroups,
    FixedChrRamPages,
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
}

impl RomQuirk {
    pub(crate) fn resolve(cart: &CartData) -> Self {
        use RomQuirk::*;

        match (cart.mapper_number, cart.rom_crc32) {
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
            (3, 0x5550_42B3) => InhibitFirstFieldPpuWrites, // Taabou rev. 0 enables NMI early
            // Super Snake (PD and 菜菜学堂 Chinese) polls both pads with STA
            // $4016,X. The write to $4017 would re-enable unhandled frame IRQs.
            (4, 0x75FA_C84A | 0x32AD_F32F) => InhibitFrameIrqOnStrobe,
            // Tiny Toon Adventures (infinite jump, A+B invincibility) disables
            // WRAM before JSR $70B0. Its trainer also updates $71FE/$71FF.
            (4, 0x0142_6D34) if !cart.nes2 && cart.trainer => WritableTrainer,
            (1, 0x9A4B_D541) => Mmc1ClockBothRmwWrites, // Polynes clocks five bits with three instructions

            // TPU Hitler no Fukkatsu (Chinese, 288 KiB) selects font banks
            // $0F/$10 via $E000 and keeps its reset code in page $11.
            (1, 0x74FC_4122) if !cart.nes2 && cart.chr_is_ram
                && cart.prg.len() == 18 * 16384 => Mmc1FiveBitPrg,
            // 14-in-1 Classic Games (Music C) sets outer PRG A18 with
            // the inner mask open. JSR $8000 then expects $2B, not $0B.
            (45, 0xD468_F1B5) if !cart.nes2 && cart.prg.len() == 0x200000
                && cart.chr_rom_size == 255 * 8192 => OuterPrgA18,
            // Legacy 52.2 Super Cards SPC002 (a1), SPC003, K006 and K007 (a1).
            // Two A4-selected latches like 395, with A18-A20 in dump order.
            (52, 0xF66F_31C1 | 0x2BE2_EE59 | 0x4B7B_E1BF | 0xD367_038B)
                if cart.nes2 && cart.submapper == 2 && cart.prg.len() == 0x200000
                    && cart.chr_rom_size == 0x200000 => RealtecSplitLatch,

            // Go-Go! Ice Challenge Ultimate 1.0 keeps a bank index at $606B.
            (5, 0xE6A5_AF64) if cart.nes2 && !cart.battery
                && cart.prg_ram_size == 0 && cart.prg_ram_save_size == 0 => Mmc5FirstRamSocket,
            // Parodius (English) reads $6200-$67FF despite omitting the RAM size.
            (23, 0xA24C_6E22) if cart.submapper == 2
                && cart.prg_ram_size == 0 && cart.prg_ram_save_size == 0 => Vrc4WorkRam2K,
            // Street Blaster V Turbo 20 and the alternate Cony dump need pad 1 for title data.
            (83, 0x3903_73DA | 0x797E_B9FB) => SolderPadOne,
            // Boogerman and the matching test image predate the submapper assignment.
            (114, 0x80EB_1839 | 0x071E_4EE8) if !cart.nes2 => BoogermanWiring,
            // Rockman 5 bilingual (2023-05-12) has reset vectors only in the upper half.
            (115 | 248, 0x81EB_D060) if !cart.nes2 => DirectMmc3Prg,
            // Double Moon (Vanyogin) banks 32 KiB of work RAM through $A001.
            (176, 0x7113_6457) if cart.nes2 && cart.submapper == 0 => Fs005,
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
            // Coolboy 宠物小精灵 2 (traditional) and 4 (simplified) store
            // 32 KiB PRG pages in group-major order.
            (178, 0x9259_26BC | 0xB0B1_3DBD) if cart.submapper == 0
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
                && inverted_chr_a18(super::patcher::crc32(&[&cart.prg, &cart.chr]), cart.chr.len())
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
