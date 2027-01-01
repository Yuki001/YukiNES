//! Mapper 468 — BlazePro CPLD supervisor (`boards/468.c`).
//!
//! A supervisor CPLD with four outer registers (`$5700-$5702`) plus an I2C
//! serial EEPROM strobed through `$5301`/`$5601`. `REG[0]` bits 4-7 select a
//! whole third-party ASIC personality for `$8000-$FFFF`; the panel also hosts
//! the LF36/IF12 boards and the Nanjing (`$5000-$53FF` registers, scanline CHR
//! split) decoder, which keep their own `custom` latch file.
//!
//! `REG[1..3]` provide the PRG OR bits, the CHR side is left to the personality
//! and the mirroring comes from either the personality or `REG[0]` bits 2-4.

use crate::error::EmuResult;
use crate::mappers::common::asic::{
    Asic, AsicMmC3, Fme7, Latch, Mmc1, Vrc1, Vrc24, Vrc3, Vrc6, Vrc7,
};
use crate::mappers::common::nes2_mmc3::{mirror_code, mirror_from_a000, mirror_from_code};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

const MMC24_STATE_FLAG: u16 = 0x8000;
const MMC24_RESET_REGS: [u8; 6] = [0, 0, 2, 0, 0, 0];

/// Serial-EEPROM lookup table used by the Legendary Games 509-in-1 menu.
const LUT509: [u16; 512] = [
    7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30,
    31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54,
    55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 0, 1, 73, 74, 75, 76,
    77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 4, 91, 92, 93, 94, 95, 96, 97, 98, 99,
    100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 118,
    119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 2, 3, 130, 131, 132, 133, 134, 135, 136,
    137, 138, 139, 5, 140, 141, 142, 143, 144, 145, 146, 147, 148, 149, 150, 151, 152, 153, 154,
    155, 156, 157, 158, 159, 160, 161, 162, 163, 164, 165, 166, 167, 168, 169, 170, 171, 172, 173,
    174, 175, 176, 177, 178, 179, 180, 181, 182, 183, 184, 185, 186, 187, 188, 189, 190, 191, 192,
    193, 194, 195, 196, 197, 198, 199, 200, 201, 202, 203, 204, 205, 206, 207, 208, 209, 210, 211,
    212, 213, 214, 215, 216, 217, 218, 219, 220, 221, 222, 223, 224, 225, 226, 227, 228, 229, 230,
    231, 232, 233, 234, 235, 236, 238, 239, 240, 241, 242, 243, 244, 245, 246, 247, 248, 249, 250,
    251, 252, 253, 254, 256, 6, 257, 258, 259, 260, 261, 262, 263, 264, 265, 266, 267, 268, 269,
    270, 271, 272, 273, 274, 275, 276, 277, 278, 279, 280, 281, 282, 283, 284, 285, 286, 287, 288,
    289, 290, 291, 292, 293, 294, 295, 296, 297, 298, 299, 300, 301, 302, 303, 304, 305, 306, 307,
    308, 309, 310, 311, 312, 313, 314, 315, 316, 317, 318, 319, 320, 321, 322, 323, 324, 325, 326,
    327, 328, 329, 330, 331, 332, 333, 334, 335, 336, 337, 338, 339, 340, 341, 342, 343, 344, 345,
    346, 347, 349, 350, 351, 352, 353, 354, 355, 356, 357, 358, 359, 360, 361, 362, 363, 364, 365,
    366, 367, 368, 369, 370, 371, 372, 373, 374, 375, 376, 377, 378, 379, 380, 381, 382, 383, 384,
    385, 386, 387, 388, 389, 390, 391, 392, 393, 394, 395, 396, 397, 398, 399, 400, 401, 402, 403,
    404, 405, 406, 407, 408, 409, 410, 411, 412, 413, 414, 415, 416, 417, 418, 419, 420, 421, 422,
    423, 424, 425, 426, 427, 428, 429, 430, 431, 432, 433, 434, 435, 436, 437, 438, 439, 440, 441,
    442, 443, 444, 445, 446, 447, 448, 449, 450, 451, 452, 453, 454, 455, 456, 457, 458, 459, 460,
    461, 462, 463, 464, 465, 466, 467, 468, 469, 470, 471, 472, 473, 474, 475, 476, 477, 478, 479,
    480, 481, 482, 483, 484, 485, 486, 487, 488, 489, 490, 491, 492, 493, 494, 495, 496, 497, 498,
    499, 500, 501, 502, 503, 504, 505, 506, 507, 508, 512, 513, 514, 515, 516, 517,
];

/// Mapper 468.
pub struct Mapper468 {
    /// Cartridge submapper, part of the personality selector.
    submapper: u8,
    /// `REG[0..4]`: `$5700-$5702` supervisor register file.
    sup: [u8; 4],
    /// Board-private latch file (LF36/IF12/Nanjing).
    custom: [u8; 4],
    /// Active personality selector (`submapper << 8 | REG[0] >> 4`).
    persona: u16,
    /// Personality the active `mapperSync` callback belongs to.
    sync_persona: u16,
    /// ASIC that currently owns `$8000-$FFFF`.
    active: Asic,
    /// `boards/asic_mmc3.c` register file.
    mmc3: AsicMmC3,
    /// `boards/asic_mmc1.c`.
    mmc1: Mmc1,
    /// MMC2/MMC4 PRG, CHR and mirroring registers, and one CHR latch per 4 KiB half.
    mmc24_regs: [u8; 6],
    mmc24_latches: [u8; 2],
    /// `boards/asic_latch.c`.
    latch: Latch,
    /// `boards/asic_vrc2and4.c`.
    vrc24: Vrc24,
    /// `boards/asic_vrc6.c`.
    vrc6: Vrc6,
    /// `boards/asic_vrc7.c`.
    vrc7: Vrc7,
    /// `boards/asic_vrc1.c`.
    vrc1: Vrc1,
    /// `boards/asic_vrc3.c`.
    vrc3: Vrc3,
    /// `boards/asic_fme7.c`.
    fme7: Fme7,
    /// Four 8 KiB PRG windows.
    prg8: [i32; 4],
    /// Eight 1 KiB CHR windows (no board-private CHR RAM on this board).
    chr1k: [i32; 8],
    /// `$6000` page when the board maps PRG ROM there (`setprg8(0x6000, ...)`).
    low_prg: Option<i32>,
    /// `$6000` page of the board WRAM chip (`setprg8r(0x10, 0x6000, ...)`).
    wram_page: i32,
    /// Cached mirroring state.
    mirror: Mirroring,
    /// Board WRAM chip (NES 2.0 header size).
    wram: Vec<u8>,
    /// Visible PPU line, tracked for the Nanjing personality.
    nanjing_line: i32,
    /// Serial EEPROM contents (`EEPROM_STORE`).
    eeprom: [u8; 16],
    eep_clock: u8,
    eep_state: u8,
    eep_command: u8,
    eep_output: u8,
    /// IRQ latch of the `sync_persona == 0x007` counter.
    custom_irq_asserted: bool,
}

impl Mapper468 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper468 {
        let wram = if cart.nes2 {
            vec![0u8; cart.prg_ram_size + cart.prg_ram_save_size]
        } else {
            Vec::new()
        };
        let mut board = Mapper468 {
            submapper: cart.submapper,
            sup: [0; 4],
            custom: [0; 4],
            persona: 0,
            sync_persona: 0,
            active: Asic::Mmc1,
            mmc3: AsicMmC3::new(),
            mmc1: Mmc1::new(),
            mmc24_regs: MMC24_RESET_REGS,
            mmc24_latches: [0; 2],
            latch: Latch::new(),
            vrc24: Vrc24::new(),
            vrc6: Vrc6::new(),
            vrc7: Vrc7::new(),
            vrc1: Vrc1::new(),
            vrc3: Vrc3::new(),
            fme7: Fme7::new(),
            prg8: [0; 4],
            chr1k: [0; 8],
            low_prg: None,
            wram_page: 0,
            mirror: cart.mirroring,
            wram,
            nanjing_line: 0,
            eeprom: [0; 16],
            eep_clock: 1,
            eep_state: 0,
            eep_command: 0,
            eep_output: 0,
            custom_irq_asserted: false,
        };
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        // Every personality core starts from its hardware reset state.
        self.mmc3.clear();
        self.mmc1.clear();
        self.latch.clear();
        self.vrc24.clear();
        self.vrc6.clear();
        self.vrc7.clear();
        self.vrc1.clear();
        self.vrc3.clear();
        self.fme7.clear();
        // With no assigned startup ASIC the windows keep their power-on
        // mapping, including the cartridge's original CIRAM wiring.
        self.mirror = cart.mirroring;
        self.prg8 = [0; 4];
        self.chr1k = [0; 8];
        self.wram_page = 0;
        self.sync_persona = 0;
        self.nanjing_line = 0;
        self.mmc24_regs = MMC24_RESET_REGS;
        self.mmc24_latches = [0; 2];
        self.custom = [0; 4];
        self.sup = [0; 4];
        self.eeprom = [0; 16];
        self.eep_clock = 1;
        self.eep_state = 0;
        self.eep_command = 0;
        self.eep_output = 0;
        self.low_prg = None;
        self.custom_irq_asserted = false;
        self.reset_panel(cart);
    }

    /// `468.c` power/reset panel defaults, shared by the power-on and the
    /// reset-button paths.
    fn reset_panel(&mut self, cart: &mut CartData) {
        self.sup[0] = 0x0F;
        self.sup[1] = 0xFF;
        self.sup[2] = if self.submapper == 1 { 0x10 } else { 0x00 };
        self.sup[3] = 0x00;
        self.eep_clock = 1;
        self.eep_command = 0;
        self.eep_state = 0;
        self.eep_output = 1;
        self.apply_mode(cart);
    }

    fn clear_irqs(&mut self) {
        self.custom_irq_asserted = false;
        self.mmc3.irq_asserted = false;
        self.vrc24.irq_asserted = false;
        self.vrc6.irq_asserted = false;
        self.vrc7.irq_asserted = false;
        self.vrc3.irq_asserted = false;
        self.fme7.irq_asserted = false;
    }

    /// `468.c` `applyMode`.
    fn apply_mode(&mut self, cart: &mut CartData) {
        let key = (u16::from(self.submapper) << 8) | u16::from(self.sup[0] >> 4);
        // The outgoing ASIC is disconnected from the CPU interrupt line.
        self.clear_irqs();
        self.persona = key;
        match key {
            0x000 | 0x001 | 0x302 => {
                self.active = Asic::Mmc1;
                self.mmc1.clear();
                self.sync_persona = key;
            }
            0x004 | 0x006 | 0x104 | 0x106 | 0x00B | 0x00C | 0x00D | 0x10C | 0x10D => {
                self.active = Asic::Latch;
                self.latch.clear();
                self.sync_persona = key;
            }
            0x005 | 0x105 | 0x007 | 0x00E | 0x10E => {
                self.active = Asic::Custom;
                self.custom = [0; 4];
                self.sync_persona = key;
            }
            0x009 | 0x107 | 0x307 => {
                if (self.sup[0] & 0x08) != 0 {
                    self.active = Asic::Latch;
                    self.latch.clear();
                } else {
                    self.active = Asic::Custom;
                    self.custom = [0; 4];
                }
                self.sync_persona = key;
            }
            0x008 | 0x00A => {
                self.active = Asic::Custom;
                self.mmc24_regs = MMC24_RESET_REGS;
                self.mmc24_latches = [0; 2];
                self.sync_persona = key;
            }
            0x100 | 0x101 => {
                self.active = Asic::Mmc3Asic;
                let previous = self.mmc3.mirroring;
                self.mmc3.clear();
                self.mmc3.mirroring = previous;
                self.sync_persona = key;
            }
            0x102 => {
                self.active = Asic::Mmc3Asic;
                self.mmc3.clear();
                self.sync_persona = key;
            }
            0x200 => {
                self.active = Asic::Vrc2;
                self.vrc24.configure(false, 0x05, 0x0A, false);
                self.vrc24.clear();
                self.sync_persona = key;
            }
            0x201 => {
                self.active = Asic::Vrc4;
                self.vrc24.configure(true, 0x05, 0x0A, true);
                self.vrc24.clear();
                self.sync_persona = key;
            }
            0x202 => {
                self.active = Asic::Vrc2;
                self.vrc24.configure(false, 0x0A, 0x05, false);
                self.vrc24.clear();
                self.sync_persona = key;
            }
            0x203 => {
                self.active = Asic::Vrc4;
                self.vrc24.configure(true, 0x0A, 0x05, true);
                self.vrc24.clear();
                self.sync_persona = key;
            }
            0x300 | 0x301 => {
                self.active = Asic::Vrc6;
                self.vrc6.configure(0x01, 0x02);
                self.vrc6.clear();
                self.sync_persona = key;
            }
            0x400 => {
                self.active = Asic::Vrc1;
                self.vrc1.clear();
                self.sync_persona = key;
            }
            0x401 => {
                self.active = Asic::Vrc7;
                self.vrc7.configure(0x18);
                self.vrc7.clear();
                self.sync_persona = key;
            }
            0x404 => {
                self.active = Asic::Vrc3;
                self.vrc3.clear();
                self.sync_persona = key;
            }
            0x500 => {
                self.active = Asic::Fme7;
                self.fme7.clear();
                self.sync_persona = key;
            }
            _ => {
                // Unassigned modes disconnect the ASIC without rebanking the windows.
                self.active = Asic::Custom;
                return;
            }
        }
        self.sync(cart);
    }

    /// `468.c` `sync`: `REG[1..3]` feed the personality bank callbacks.
    fn sync(&mut self, cart: &mut CartData) {
        // PRG A26 comes from $5702 on submapper 1 and $5601 on other boards.
        let high_bank = self.sup[if self.submapper == 1 { 2 } else { 3 }];
        let prg_or = ((i32::from(high_bank) << 9) & 0x2000)
            | ((i32::from(self.sup[1]) << 5) & 0x1FE0)
            | ((i32::from(self.sup[0]) << 4) & 0x0010);
        let sup0 = self.sup[0];
        match self.sync_persona {
            0x000 | 0x302 => {
                let prg_and = if (sup0 & 0x02) != 0 {
                    if (sup0 & 0x08) != 0 {
                        0x03
                    } else {
                        0x07
                    }
                } else {
                    0x0F
                };
                let or = ((prg_or >> 1) | i32::from(sup0 & 0x06)) & !prg_and;
                self.mmc1_sync_wram(0);
                self.mmc1_sync_prg(prg_and, or);
                self.mmc1_sync_chr(0x1F, 0x00);
                let code = self.mmc1.mirroring();
                self.set_mirror_code(cart, code);
            }
            0x001 => {
                self.mmc1_sync_wram(0);
                // SUROM routes CHR A16 to PRG A18.
                let high = self.mmc1.chr_bank(0) & 0x10;
                self.mmc1_sync_prg(0x0F, ((prg_or >> 1) & !0x1F) | high);
                self.mmc1_sync_chr(0x0F, 0x00);
                let code = self.mmc1.mirroring();
                self.set_mirror_code(cart, code);
            }
            0x004 | 0x006 | 0x104 | 0x106 => {
                let prg_and = if (sup0 & 0x20) != 0 {
                    0x0F
                } else if (sup0 & 0x02) != 0 {
                    0x03
                } else {
                    0x07
                };
                self.sp32(
                    0x8000,
                    (i32::from(self.latch.data) & prg_and) | ((prg_or >> 2) & !prg_and),
                );
                self.sc8(0);
                let mirror = if sup0 & 8 != 0 {
                    mirror_hv4(sup0)
                } else if self.latch.data & 0x10 != 0 {
                    Mirroring::SingleHigh
                } else {
                    Mirroring::SingleLow
                };
                self.set_mirror(cart, mirror);
            }
            0x005 | 0x105 => {
                let custom0 = i32::from(self.custom[0]);
                let custom2 = i32::from(self.custom[2]);
                if (sup0 & 0x02) != 0 {
                    let bank =
                        ((custom2 << 1) & 0x0E) | i32::from(sup0 & 0x01) | ((prg_or >> 1) & !0x0F);
                    self.sp16(0x8000, bank);
                    self.sp16(0xC000, bank);
                    self.sc8(custom0 & 0x03);
                } else {
                    self.sp32(0x8000, (custom2 & 0x07) | ((prg_or >> 2) & !0x07));
                    self.sc8(custom0 & 0x0F);
                }
                let mirror = if (sup0 & 0x08) != 0 {
                    if (sup0 & 0x04) != 0 {
                        Mirroring::Horizontal
                    } else {
                        Mirroring::Vertical
                    }
                } else if (self.custom[1] & 0x10) != 0 {
                    Mirroring::SingleHigh
                } else {
                    Mirroring::SingleLow
                };
                self.set_mirror(cart, mirror);
            }
            0x007 => {
                let or = prg_or | i32::from(sup0 & 0x08);
                self.sp8(0x8000, 0x04 | or);
                self.sp8(0xA000, 0x05 | or);
                self.sp8(0xC000, i32::from(self.custom[0] & 0x07) | or);
                self.sp8(0xE000, 0x07 | or);
                self.sc8(0);
                self.set_mirror(cart, mirror_hv4(sup0));
            }
            0x008 | 0x00A => {
                if !self.wram.is_empty() {
                    self.map_wram(0);
                }
                let bank = i32::from(self.mmc24_regs[0]);
                if self.sync_persona == 0x008 {
                    let mask = if sup0 & 0x02 != 0 { 0x07 } else { 0x0F };
                    let outer = (prg_or >> 1) & !mask;
                    self.sp16(0x8000, (bank & mask) | outer);
                    self.sp16(0xC000, mask | outer);
                } else {
                    let outer = prg_or & !0x0F;
                    self.prg8 = [
                        (bank & 0x0F) | outer,
                        outer | 0x0D,
                        outer | 0x0E,
                        outer | 0x0F,
                    ];
                }
                self.sync_mmc24_chr();
                self.set_mirror(cart, mirror_from_a000(self.mmc24_regs[5]));
            }
            0x009 | 0x107 | 0x307 => {
                if (sup0 & 0x08) != 0 {
                    let prg_and = if (sup0 & 0x02) != 0 {
                        0x07
                    } else if self.submapper == 1 && (sup0 & 0x04) == 0 {
                        0x1F
                    } else {
                        0x0F
                    };
                    self.sp16(
                        0x8000,
                        (i32::from(self.latch.data) & prg_and) | ((prg_or >> 1) & !prg_and),
                    );
                    self.sp16(0xC000, (prg_or >> 1) | prg_and);
                    self.sc8(0);
                    self.set_mirror(cart, mirror_hv4(sup0));
                } else {
                    let prg_and = if (sup0 & 0x02) != 0 { 0x07 } else { 0x0F };
                    self.sp16(
                        0x8000,
                        (i32::from(self.custom[1]) & prg_and) | ((prg_or >> 1) & !prg_and),
                    );
                    self.sp16(0xC000, (prg_or >> 1) | prg_and);
                    self.sc8(i32::from(self.custom[0] >> 1) & 0x0F);
                    let mirror = if (self.custom[0] & 0x01) != 0 {
                        Mirroring::Horizontal
                    } else {
                        Mirroring::Vertical
                    };
                    self.set_mirror(cart, mirror);
                }
            }
            0x00B => {
                self.sp16(
                    0x8000,
                    (i32::from(self.latch.data) & 0x1F) | ((prg_or >> 1) & !0x1F),
                );
                self.sp16(0xC000, (prg_or >> 1) | 0x1F);
                self.sc8(i32::from(self.latch.data >> 5));
                self.set_mirror(cart, mirror_hv4(sup0));
            }
            0x00C | 0x00D | 0x10C | 0x10D => {
                let prg_and = if (sup0 & 0x08) != 0 { 0x01 } else { 0x03 };
                let mut value = i32::from(self.latch.data);
                if (self.submapper == 1 && (sup0 & 0x08) == 0)
                    || (self.submapper != 1 && (prg_or & 0x2000) != 0)
                {
                    value = ((value >> 4) & 0x0F) | ((value << 4) & 0xF0);
                }
                let or = (prg_or >> 2) | ((i32::from(sup0) >> 1) & 0x02);
                self.sp32(0x8000, (value & prg_and) | (or & !prg_and));
                self.sc8(value >> 4);
                let mirror = if (sup0 & 0x10) != 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
                self.set_mirror(cart, mirror);
            }
            0x00E | 0x10E => {
                let custom0 = i32::from(self.custom[0]);
                let custom2 = i32::from(self.custom[2]);
                let custom3 = i32::from(self.custom[3]);
                self.sp32(
                    0x8000,
                    ((custom2 << 4) & 0x30)
                        | (custom0 & 0x0F)
                        | if (custom3 & 0x04) != 0 { 0x00 } else { 0x03 }
                        | (prg_or >> 2),
                );
                self.sc8(0);
                self.set_mirror(cart, mirror_hv4(sup0));
            }
            0x100..=0x102 => {
                let prg_and = if (sup0 & 0x08) != 0 {
                    if (sup0 & 0x04) != 0 {
                        if (sup0 & 0x02) != 0 {
                            if (self.sup[2] & 0x02) != 0 {
                                0x07
                            } else {
                                0x0F
                            }
                        } else {
                            0x1F
                        }
                    } else {
                        0x3F
                    }
                } else {
                    0x7F
                };
                let or = prg_or
                    | if (self.sup[2] & 0x01) != 0 {
                        0x0C
                    } else {
                        0x00
                    };
                self.mmc3_sync_wram(0);
                self.mmc3_sync_prg(prg_and, or & !prg_and);
                if self.sync_persona == 0x102 {
                    self.mmc3_sync_chr(0x7F, 0x00);
                    let mirror = match self.mmc3.mirroring & 3 {
                        0 => Mirroring::Vertical,
                        1 => Mirroring::Horizontal,
                        2 => {
                            if (self.mmc3.chr_bank(0) & 0x80) != 0 {
                                Mirroring::SingleHigh
                            } else {
                                Mirroring::SingleLow
                            }
                        }
                        _ => Mirroring::SingleHigh,
                    };
                    self.set_mirror(cart, mirror);
                } else {
                    self.mmc3_sync_chr(if (sup0 & 0x10) != 0 { 0xFF } else { 0x7F }, 0x00);
                    self.asic_sync_mirror(cart);
                }
            }
            0x200..=0x203 => {
                let prg_and = if (sup0 & 0x02) != 0 { 0x0F } else { 0x1F };
                self.vrc24_sync_wram(0);
                self.vrc24_sync_prg(prg_and, prg_or & !prg_and);
                self.vrc24_sync_chr(0xFF, 0x00);
                let code = self.vrc24.mirroring_code();
                self.set_mirror_code(cart, code);
            }
            0x300 | 0x301 => {
                let prg_and = if (sup0 & 0x02) != 0 { 0x0F } else { 0x1F };
                self.vrc6_sync_wram(0);
                self.vrc6_sync_prg(prg_and, prg_or & !prg_and);
                self.vrc6_sync_chr(0xFF, 0x00);
                let code = self.vrc6.mirroring_code();
                self.set_mirror_code(cart, code);
            }
            0x400 => {
                let prg_and = if (sup0 & 0x08) != 0 {
                    if (sup0 & 0x04) != 0 {
                        if (sup0 & 0x02) != 0 {
                            0x0F
                        } else {
                            0x1F
                        }
                    } else {
                        0x3F
                    }
                } else {
                    0x7F
                };
                self.vrc1_sync_prg(prg_and, prg_or & !prg_and);
                self.vrc1_sync_chr(0x1F, 0x00);
                let code = self.vrc1.mirroring_code();
                self.set_mirror_code(cart, code);
            }
            0x401 => {
                let prg_and = if (sup0 & 0x08) != 0 {
                    if (sup0 & 0x04) != 0 {
                        if (sup0 & 0x02) != 0 {
                            0x0F
                        } else {
                            0x1F
                        }
                    } else {
                        0x3F
                    }
                } else {
                    0x7F
                };
                self.vrc7_sync_wram(0);
                self.vrc7_sync_prg(prg_and, prg_or & !prg_and);
                self.vrc7_sync_chr(if (sup0 & 0x10) != 0 { 0xFF } else { 0x7F }, 0x00);
                let code = self.vrc7.mirroring_code();
                self.set_mirror_code(cart, code);
            }
            0x404 => {
                self.vrc3_sync_wram(0);
                self.vrc3_sync_prg(0x07, (prg_or >> 1) & !0x07);
                self.vrc3_sync_chr(0x01, 0x00);
                self.set_mirror(cart, mirror_hv4(sup0));
            }
            0x500 => {
                let prg_and = if (sup0 & 0x02) != 0 { 0x0F } else { 0x1F };
                self.fme7_sync_wram(0);
                self.fme7_sync_prg(prg_and, prg_or & !prg_and);
                self.fme7_sync_chr(0xFF, 0x00);
                let code = self.fme7.mirroring_code();
                self.set_mirror_code(cart, code);
            }
            _ => {}
        }
    }

    fn sync_mmc24_chr(&mut self) {
        self.sc4(
            0x0000,
            i32::from(self.mmc24_regs[1 + usize::from(self.mmc24_latches[0])]),
        );
        self.sc4(
            0x1000,
            i32::from(self.mmc24_regs[3 + usize::from(self.mmc24_latches[1])]),
        );
    }

    // ---- window setters ----

    fn sp8(&mut self, addr: u16, bank: i32) {
        if addr == 0x6000 {
            self.low_prg = Some(bank);
        } else {
            self.prg8[((addr >> 13) & 3) as usize] = bank;
        }
    }

    fn sp16(&mut self, addr: u16, bank: i32) {
        let slot = (((addr >> 13) & 3) as usize).min(2);
        self.prg8[slot] = bank * 2;
        self.prg8[slot + 1] = bank * 2 + 1;
    }

    fn sp32(&mut self, addr: u16, bank: i32) {
        let slot = (((addr >> 13) & 3) as usize).min(1);
        for offset in 0..4usize {
            self.prg8[slot + offset] = bank * 4 + offset as i32;
        }
    }

    fn sc8(&mut self, bank: i32) {
        for (offset, slot) in self.chr1k.iter_mut().enumerate() {
            *slot = bank * 8 + offset as i32;
        }
    }

    fn sc4(&mut self, addr: u16, bank: i32) {
        let slot = (((addr >> 10) & 7) as usize).min(4);
        for offset in 0..4usize {
            self.chr1k[slot + offset] = bank * 4 + offset as i32;
        }
    }

    fn set_mirror(&mut self, cart: &mut CartData, mirror: Mirroring) {
        self.mirror = mirror;
        cart.mirroring = mirror;
    }

    fn set_mirror_code(&mut self, cart: &mut CartData, code: u8) {
        self.set_mirror(cart, mirror_from_code(code));
    }

    /// `MMC3_syncMirror` (`asic_mmc3.c`).
    fn asic_sync_mirror(&mut self, cart: &mut CartData) {
        let mirror = mirror_from_a000(self.mmc3.mirroring);
        self.set_mirror(cart, mirror);
    }

    // ---- memory access ----

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let slot = ((addr >> 13) & 3) as usize;
        cart.read_prg_bank(self.prg8[slot], 8192, usize::from(addr & 0x1FFF))
    }

    fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let slot = ((addr >> 10) & 7) as usize;
        cart.read_chr_bank(self.chr1k[slot], 1024, usize::from(addr & 0x3FF))
    }

    fn write_chr(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let slot = ((addr >> 10) & 7) as usize;
        cart.write_chr_bank(self.chr1k[slot], 1024, usize::from(addr & 0x3FF), value);
    }

    fn wram_index(&self, addr: u16) -> Option<usize> {
        let size = self.wram.len();
        if size == 0 {
            return None;
        }
        let offset = (self.wram_page as usize) * 0x2000 + usize::from(addr & 0x1FFF);
        Some(offset % size)
    }

    fn wram_read(&self, addr: u16) -> u8 {
        match self.wram_index(addr) {
            Some(index) => self.wram.get(index).copied().unwrap_or(0),
            None => 0,
        }
    }

    fn wram_write(&mut self, addr: u16, value: u8) {
        if let Some(index) = self.wram_index(addr) {
            if let Some(cell) = self.wram.get_mut(index) {
                *cell = value;
            }
        }
    }

    /// `setprg8r(0x10, 0x6000, bank)`: overwrites any PRG page mapped there.
    fn map_wram(&mut self, bank: i32) {
        self.low_prg = None;
        if self.wram.is_empty() {
            self.wram_page = 0;
        } else {
            let mask = (self.wram.len() / 8192) as i32 - 1;
            self.wram_page = bank & mask.max(0);
        }
    }

    fn low_read(&self, cart: &CartData, addr: u16) -> u8 {
        match self.low_prg {
            Some(bank) => cart.read_prg_bank(bank, 8192, usize::from(addr & 0x1FFF)),
            None => self.wram_read(addr),
        }
    }

    /// `$4020-$5FFF` read (`has_exp_reads`): the EEPROM data bit or `0xFF`.
    fn read_exp(&self, addr: u16) -> u8 {
        match addr {
            0x5301 | 0x5601 => {
                if self.eep_output != 0 {
                    0x80
                } else {
                    0x00
                }
            }
            _ => 0xFF,
        }
    }

    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        match self.persona {
            0x100..=0x102 => {
                if (self.mmc3.wram & 0x80) != 0 {
                    self.wram_read(addr)
                } else {
                    (addr >> 8) as u8
                }
            }
            0x000 | 0x001 | 0x302 => {
                if (self.mmc1.reg[3] & 0x10) == 0 {
                    self.low_read(cart, addr)
                } else {
                    (addr >> 8) as u8
                }
            }
            _ => self.low_read(cart, addr),
        }
    }

    fn read_rom(&self, cart: &CartData, addr: u16) -> u8 {
        self.read_prg(cart, addr)
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match self.persona {
            0x000 | 0x001 | 0x302 => self.mmc1_write_reg(cart, addr, value),
            0x004 | 0x006 | 0x104 | 0x106 | 0x00B | 0x00C | 0x00D | 0x10C | 0x10D => {
                self.latch.address = addr;
                self.latch.data = value;
                self.sync(cart);
            }
            0x009 | 0x107 | 0x307 => {
                if (self.sup[0] & 0x08) != 0 {
                    self.latch.address = addr;
                    self.latch.data = value;
                    self.sync(cart);
                } else {
                    self.custom[usize::from((addr >> 14) & 1)] = value;
                    self.sync(cart);
                }
            }
            0x005 | 0x105 => self.write_misc(cart, addr, value),
            0x007 => self.write_lf36(cart, addr, value),
            0x008 | 0x00A => {
                if addr >= 0xA000 {
                    self.mmc24_regs[usize::from((addr >> 12) - 0xA)] = value;
                    self.sync(cart);
                }
            }

            0x100..=0x102 => {
                self.mmc3_reg_state(addr, value);
                if addr < 0xC000 {
                    self.sync(cart);
                }
            }
            0x200..=0x203 => {
                self.vrc24.write(addr, value);
                self.sync(cart);
            }
            0x300 | 0x301 => {
                self.vrc6.write(addr, value);
                self.sync(cart);
            }
            0x400 => {
                self.vrc1.reg[usize::from((addr >> 12) & 7)] = value;
                self.sync(cart);
            }
            0x401 => {
                self.vrc7.write(addr, value);
                self.sync(cart);
            }
            0x404 => {
                self.vrc3.write(addr, value);
                self.sync(cart);
            }
            0x500 => {
                if addr < 0xC000 {
                    self.fme7.write(addr, value);
                    self.sync(cart);
                }
            }
            _ => {}
        }
    }

    fn write_low(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        match self.persona {
            0x100..=0x102 => {
                if (self.mmc3.wram & 0x80) != 0 && (self.mmc3.wram & 0x40) == 0 {
                    self.wram_write(addr, value);
                }
            }
            0x000 | 0x001 | 0x302 => {
                if (self.mmc1.reg[3] & 0x10) == 0 {
                    self.wram_write(addr, value);
                }
            }
            0x200..=0x203 => {
                if (self.vrc24.misc & 1) != 0 || self.wram.len() >= 8192 {
                    self.wram_write(addr, value);
                }
            }
            0x300 | 0x301 => {
                if (self.vrc6.misc & 0x80) != 0 {
                    self.wram_write(addr, value);
                }
            }
            0x401 => {
                if (self.vrc7.misc & 0x80) != 0 {
                    self.wram_write(addr, value);
                }
            }
            0x500 => {
                if (self.fme7.reg[8] & 0x80) != 0 {
                    self.wram_write(addr, value);
                }
            }
            _ => self.wram_write(addr, value),
        }
    }

    /// `$5000-$5FFF`: the Nanjing window, the EEPROM pins and `REG[0..4]`.
    fn write_supervisor(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.is_nanjing() && addr < 0x5400 {
            self.write_nanjing(cart, addr, value);
            return;
        }
        match addr {
            0x5301 => {
                if self.submapper == 0 {
                    self.set_pins(
                        (value & 0x04) != 0,
                        (value & 0x02) != 0,
                        (value & 0x01) != 0,
                    );
                }
            }
            0x5601 => {
                if self.submapper == 1 {
                    self.set_pins(
                        (value & 0x10) != 0,
                        (value & 0x02) != 0,
                        (value & 0x01) != 0,
                    );
                }
                if (self.sup[3] & 0x80) == 0 {
                    self.sup[3] = value;
                    self.sync(cart);
                }
            }
            0x5700..=0x5702 => {
                self.sup[(addr & 3) as usize] = value;
                if (addr & 3) == 0 {
                    self.apply_mode(cart);
                } else {
                    self.sync(cart);
                }
            }
            _ => {}
        }
    }

    /// `Misc_writeReg` of `468.c`.
    fn write_misc(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match (addr >> 12) & 7 {
            0 | 2 | 3 => {
                self.custom[0] = value;
                self.sync(cart);
            }
            1 => {
                let index = if (self.sup[0] & 0x08) != 0 { 0 } else { 1 };
                self.custom[index] = value;
                self.sync(cart);
            }
            6 | 7 => {
                self.custom[2] = value;
                self.sync(cart);
            }
            _ => {}
        }
    }

    /// `LF36_writeReg` of `468.c`.
    fn write_lf36(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match (addr >> 13) & 3 {
            0 | 1 => self.custom[1] = ((addr >> 13) & 1) as u8,
            3 => {
                self.custom[0] = value;
                self.sync(cart);
            }
            _ => {}
        }
    }

    /// `Nanjing_writeReg` (`$5000-$53FF`).
    fn write_nanjing(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        self.custom[usize::from((addr >> 8) & 3)] = value;
        self.sync(cart);
    }

    /// `Nanjing_scanline`.
    fn nanjing_scanline(&mut self) {
        // The core reports the line being prepared, the reference runner the
        // line being rendered one dot later.
        let line = self.nanjing_line - 1;
        if (self.custom[0] & 0x80) != 0 && line < 239 {
            // `setchr4` for both halves from the visible line counter.
            let bank = if line >= 127 { 1 } else { 0 };
            for offset in 0..4usize {
                self.chr1k[offset] = bank * 4 + offset as i32;
                self.chr1k[4 + offset] = bank * 4 + offset as i32;
            }
        } else {
            self.sc8(0);
        }
    }

    fn is_nanjing(&self) -> bool {
        self.persona == 0x00E || self.persona == 0x10E
    }

    fn tick(&mut self) {
        match self.active {
            Asic::Mmc1 => self.mmc1.tick(),
            Asic::Vrc4 | Asic::Vrc2 => self.vrc24.tick(),
            Asic::Vrc6 => self.vrc6.tick(),
            Asic::Vrc7 => self.vrc7.tick(),
            Asic::Vrc3 => self.vrc3.tick(),
            Asic::Fme7 => self.fme7.tick(),
            Asic::Custom => {
                if self.sync_persona == 0x007 {
                    if (self.custom[1] & 1) != 0 {
                        self.custom[2] = self.custom[2].wrapping_add(1);
                        if self.custom[2] == 0 {
                            self.custom[3] = self.custom[3].wrapping_add(1);
                        }
                        self.custom_irq_asserted = (self.custom[3] & 0x10) != 0;
                    } else {
                        self.custom[2] = 0;
                        self.custom[3] = 0;
                        self.custom_irq_asserted = false;
                    }
                }
            }
            _ => {}
        }
    }

    /// `setPins` of `468.c`.
    fn set_pins(&mut self, select: bool, new_clock: bool, new_data: bool) {
        if select {
            self.eep_state = 0;
        } else if self.eep_clock == 0 && new_clock {
            if self.eep_state < 8 {
                self.eep_command = (self.eep_command << 1) | u8::from(new_data);
                self.eep_state += 1;
                if self.eep_state == 8
                    && (self.eep_command & 0xF0) != 0x50
                    && (self.eep_command & 0xF0) != 0xA0
                {
                    self.eep_state = 0;
                }
            } else {
                let mask = 1u8 << (15 - self.eep_state);
                let address = usize::from(self.eep_command & 0x0F);
                if (self.eep_command & 0xF0) == 0xA0 {
                    self.eeprom[address] =
                        (self.eeprom[address] & !mask) | if new_data { mask } else { 0 };
                    // The menu splits the low address byte across the first two latches.
                    let index = u16::from(self.eeprom[0] | self.eeprom[1])
                        | (u16::from(self.eeprom[2] & 1) << 8);
                    let value = LUT509[usize::from(index)];
                    let shift = if (address & 1) != 0 { 0 } else { 8 };
                    self.eep_output = u8::from(((value >> shift) & u16::from(mask)) != 0);
                } else if (self.eep_command & 0xF0) == 0x50 {
                    self.eep_output = u8::from((self.eeprom[address] & mask) != 0);
                }
                self.eep_state += 1;
                if self.eep_state == 16 {
                    self.eep_state = 0;
                }
            }
        }
        self.eep_clock = u8::from(new_clock);
    }

    /// `MMC3_writeReg` of `asic_mmc3.c` without the trailing sync.
    fn mmc3_reg_state(&mut self, addr: u16, value: u8) {
        match addr & 0xE001 {
            0x8000 => self.mmc3.index = value,
            0x8001 => self.mmc3.regs[(self.mmc3.index & 7) as usize] = value,
            0xA000 => self.mmc3.mirroring = value,
            0xA001 => self.mmc3.wram = value,
            0xC000 => self.mmc3.reload_value = value,
            0xC001 => {
                self.mmc3.reload_request = true;
                self.mmc3.counter = 0;
            }
            0xE000 => {
                self.mmc3.irq_asserted = false;
                self.mmc3.irq_enable = false;
            }
            0xE001 => self.mmc3.irq_enable = true,
            _ => {}
        }
    }

    // ---- personality bank callbacks ----

    fn mmc3_sync_wram(&mut self, or: i32) {
        if !self.wram.is_empty() {
            self.map_wram(or);
        }
    }

    fn mmc3_sync_prg(&mut self, and: i32, or: i32) {
        for slot in 0..4u8 {
            self.prg8[usize::from(slot)] = (self.mmc3.prg_bank(slot) & and) | or;
        }
    }

    fn mmc3_sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            self.chr1k[usize::from(slot)] = (self.mmc3.chr_bank(slot) & and) | or;
        }
    }

    fn mmc1_sync_wram(&mut self, or: i32) {
        if !self.wram.is_empty() {
            self.map_wram(or);
        }
    }

    fn mmc1_sync_prg(&mut self, and: i32, or: i32) {
        self.sp16(0x8000, (self.mmc1.prg_bank(0) & and) | or);
        self.sp16(0xC000, (self.mmc1.prg_bank(1) & and) | or);
    }

    fn mmc1_sync_chr(&mut self, and: i32, or: i32) {
        self.sc4(0x0000, (self.mmc1.chr_bank(0) & and) | or);
        self.sc4(0x1000, (self.mmc1.chr_bank(1) & and) | or);
    }

    fn mmc1_write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (value & 0x80) != 0 {
            self.mmc1.reg[0] |= 0x0C;
            self.mmc1.shift = 0;
            self.mmc1.bits = 0;
            self.sync(cart);
        } else if self.mmc1.filter == 0 {
            self.mmc1.shift |= (value & 1) << self.mmc1.bits;
            self.mmc1.bits += 1;
            if self.mmc1.bits == 5 {
                let index = usize::from((addr >> 13) & 3);
                self.mmc1.reg[index] = self.mmc1.shift;
                self.mmc1.shift = 0;
                self.mmc1.bits = 0;
                self.sync(cart);
            }
        }
        self.mmc1.filter = 2;
    }

    fn vrc24_sync_wram(&mut self, or: i32) {
        if !self.wram.is_empty() {
            self.map_wram(or);
        }
    }

    fn vrc24_sync_prg(&mut self, and: i32, or: i32) {
        for slot in 0..4u8 {
            self.prg8[usize::from(slot)] = (self.vrc24.prg_bank(slot) & and) | or;
        }
    }

    fn vrc24_sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            self.chr1k[usize::from(slot)] =
                (i32::from(self.vrc24.chr[usize::from(slot)]) & and) | or;
        }
    }

    fn vrc6_sync_wram(&mut self, or: i32) {
        if !self.wram.is_empty() {
            self.map_wram(or);
        }
    }

    fn vrc6_sync_prg(&mut self, and: i32, or: i32) {
        for slot in 0..4u8 {
            self.prg8[usize::from(slot)] = (self.vrc6.prg_bank(slot) & and) | or;
        }
    }

    fn vrc6_sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            self.chr1k[usize::from(slot)] = (self.vrc6.chr_bank(slot) & and) | or;
        }
    }

    fn vrc7_sync_wram(&mut self, or: i32) {
        if !self.wram.is_empty() {
            self.map_wram(or);
        }
    }

    fn vrc7_sync_prg(&mut self, and: i32, or: i32) {
        for slot in 0..3u8 {
            self.prg8[usize::from(slot)] = (i32::from(self.vrc7.prg[usize::from(slot)]) & and) | or;
        }
        self.prg8[3] = (0xFF & and) | or;
    }

    fn vrc7_sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            self.chr1k[usize::from(slot)] =
                (i32::from(self.vrc7.chr[usize::from(slot)]) & and) | or;
        }
    }

    fn vrc1_sync_prg(&mut self, and: i32, or: i32) {
        self.prg8[0] = (i32::from(self.vrc1.reg[0]) & and) | or;
        self.prg8[1] = (i32::from(self.vrc1.reg[2]) & and) | or;
        self.prg8[2] = (i32::from(self.vrc1.reg[4]) & and) | or;
        self.prg8[3] = (0xFF & and) | or;
    }

    fn vrc1_sync_chr(&mut self, and: i32, or: i32) {
        let low =
            (i32::from(self.vrc1.reg[6]) & 0x0F) | ((i32::from(self.vrc1.reg[1]) << 3) & 0x10);
        let high =
            (i32::from(self.vrc1.reg[7]) & 0x0F) | ((i32::from(self.vrc1.reg[1]) << 2) & 0x10);
        self.sc4(0x0000, (low & and) | or);
        self.sc4(0x1000, (high & and) | or);
    }

    fn vrc3_sync_wram(&mut self, or: i32) {
        if !self.wram.is_empty() {
            self.map_wram(or);
        }
    }

    fn vrc3_sync_prg(&mut self, and: i32, or: i32) {
        self.sp16(0x8000, (i32::from(self.vrc3.prg) & and) | or);
        self.sp16(0xC000, (0xFF & and) | or);
    }

    fn vrc3_sync_chr(&mut self, _and: i32, or: i32) {
        self.sc8(or);
    }

    fn fme7_sync_wram(&mut self, or: i32) {
        if !self.wram.is_empty() && (self.fme7.reg[8] & 0x40) != 0 {
            self.map_wram(i32::from(self.fme7.reg[8]) | or);
        }
    }

    fn fme7_sync_prg(&mut self, and: i32, or: i32) {
        if (self.fme7.reg[8] & 0x40) == 0 {
            self.sp8(0x6000, (i32::from(self.fme7.reg[8]) & and) | or);
        }
        self.prg8[0] = (i32::from(self.fme7.reg[9]) & and) | or;
        self.prg8[1] = (i32::from(self.fme7.reg[10]) & and) | or;
        self.prg8[2] = (i32::from(self.fme7.reg[11]) & and) | or;
        self.prg8[3] = (0xFF & and) | or;
    }

    fn fme7_sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            self.chr1k[usize::from(slot)] =
                (i32::from(self.fme7.reg[usize::from(slot)]) & and) | or;
        }
    }
}

/// `setmirror(reg & 0x04 ? MI_H : MI_V)`.
fn mirror_hv4(value: u8) -> Mirroring {
    if (value & 0x04) != 0 {
        Mirroring::Horizontal
    } else {
        Mirroring::Vertical
    }
}

impl Mapper for Mapper468 {
    crate::mappers::private_ram!(wram);

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.custom_irq_asserted
            || self.mmc3.irq_asserted
            || self.vrc24.irq_asserted
            || self.vrc6.irq_asserted
            || self.vrc7.irq_asserted
            || self.vrc3.irq_asserted
            || self.fme7.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        match self.active {
            Asic::Custom => self.sync_persona == 0x007,
            Asic::Mmc1 => self.mmc1.filter != 0,
            Asic::Mmc3Asic | Asic::Latch | Asic::Vrc1 => false,
            _ => true,
        }
    }

    fn switches_ppu_clock(&self) -> bool {
        true
    }

    fn clocks_only_on_hblank(&self) -> bool {
        // MMC2/MMC4 latch the address bus. Nanjing updates its split at
        // dot 1, even during forced blank. Only MMC3 needs the HBlank edge.
        !matches!(self.persona, 0x008 | 0x00A) && !self.is_nanjing()
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.clear_irqs();
        self.reset_panel(cart);
    }

    fn clear_irq_line(&mut self) {
        self.clear_irqs();
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr);
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        self.read_rom(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr);
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        self.read_rom(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.write_supervisor(cart, addr, value);
            return;
        }
        if addr < 0x8000 {
            self.write_low(cart, addr, value);
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.write_supervisor(cart, addr, val);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, val);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.tick();
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.write_chr(cart, addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, addr_bus: u16, ctx: &PpuBusCtx) {
        if matches!(self.persona, 0x008 | 0x00A) && matches!(addr_bus & 0x2FF0, 0x0FD0 | 0x0FE0) {
            let latch = &mut self.mmc24_latches[usize::from((addr_bus >> 12) & 1)];
            let value = ((addr_bus >> 5) & 1) as u8;
            if *latch != value {
                *latch = value;
                self.sync_mmc24_chr();
            }
        }
        if ctx.rendered_hblank() && self.active == Asic::Mmc3Asic {
            self.mmc3.clock(true);
        }
        if ctx.dot == 1 && self.active == Asic::Custom && self.is_nanjing() {
            self.nanjing_line = ctx.scanline;
            self.nanjing_scanline();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.sup);
        w.write_bytes(&self.custom);
        w.write_u16(self.persona | MMC24_STATE_FLAG);
        w.write_u16(self.sync_persona);
        w.write_u8(asic_code(self.active));
        w.write_i32(self.nanjing_line);
        w.write_bool(self.low_prg.is_some());
        w.write_i32(self.low_prg.unwrap_or(0));
        w.write_i32(self.wram_page);

        w.write_u8(self.mmc3.index);
        w.write_bytes(&self.mmc3.regs);
        w.write_u8(self.mmc3.mirroring);
        w.write_u8(self.mmc3.wram);
        w.write_u8(self.mmc3.reload_value);
        w.write_bool(self.mmc3.reload_request);
        w.write_bool(self.mmc3.irq_enable);
        w.write_u8(self.mmc3.counter);
        w.write_bool(self.mmc3.irq_asserted);

        w.write_bytes(&self.mmc1.reg);
        w.write_u8(self.mmc1.bits);
        w.write_u8(self.mmc1.shift);
        w.write_u8(self.mmc1.filter);

        w.write_u16(self.latch.address);
        w.write_u8(self.latch.data);

        w.write_bytes(&self.vrc24.prg);
        for bank in self.vrc24.chr {
            w.write_u16(bank);
        }
        w.write_u8(self.vrc24.mirroring);
        w.write_u8(self.vrc24.misc);
        w.write_bool(self.vrc24.is_vrc4);
        w.write_u16(self.vrc24.pin_a0);
        w.write_u16(self.vrc24.pin_a1);
        w.write_bool(self.vrc24.use_repeat);
        w.write_u8(self.vrc24.latch);
        w.write_u8(self.vrc24.mode);
        w.write_u8(self.vrc24.count);
        w.write_i16(self.vrc24.cycles);
        w.write_u8(self.vrc24.pins);
        w.write_bool(self.vrc24.irq_asserted);

        w.write_bytes(&self.vrc6.prg);
        w.write_bytes(&self.vrc6.chr);
        w.write_u8(self.vrc6.misc);
        w.write_u8(self.vrc6.latch);
        w.write_u8(self.vrc6.mode);
        w.write_u8(self.vrc6.count);
        w.write_i16(self.vrc6.cycles);
        w.write_u16(self.vrc6.pin_a0);
        w.write_u16(self.vrc6.pin_a1);
        w.write_bool(self.vrc6.irq_asserted);

        w.write_bytes(&self.vrc7.prg);
        w.write_bytes(&self.vrc7.chr);
        w.write_u8(self.vrc7.misc);
        w.write_u8(self.vrc7.latch);
        w.write_u8(self.vrc7.mode);
        w.write_u8(self.vrc7.count);
        w.write_i16(self.vrc7.cycles);
        w.write_u16(self.vrc7.pin_a0);
        w.write_bool(self.vrc7.irq_asserted);

        w.write_bytes(&self.vrc1.reg);

        w.write_u8(self.vrc3.prg);
        w.write_u8(self.vrc3.irq);
        w.write_u16(self.vrc3.count);
        w.write_u16(self.vrc3.reload);
        w.write_bool(self.vrc3.irq_asserted);

        w.write_u8(self.fme7.index);
        w.write_bytes(&self.fme7.reg);
        w.write_bool(self.fme7.irq_asserted);

        for bank in self.prg8 {
            w.write_i32(bank);
        }
        for bank in self.chr1k {
            w.write_i32(bank);
        }
        w.write_u8(mirror_code(self.mirror));

        w.write_sized_bytes(&self.wram);

        w.write_bytes(&self.eeprom);
        w.write_u8(self.eep_clock);
        w.write_u8(self.eep_state);
        w.write_u8(self.eep_command);
        w.write_u8(self.eep_output);
        w.write_bool(self.custom_irq_asserted);
        w.write_bytes(&self.mmc24_regs);
        w.write_bytes(&self.mmc24_latches);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.sup)?;
        r.read_into(&mut self.custom)?;
        // Bit 15 flags the extra registers without changing the global state format.
        let persona = r.read_u16()?;
        self.persona = persona & !MMC24_STATE_FLAG;
        self.sync_persona = r.read_u16()?;
        self.active = asic_from(r.read_u8()?);
        self.nanjing_line = r.read_i32()?;
        let has_low = r.read_bool()?;
        let low = r.read_i32()?;
        self.low_prg = if has_low { Some(low) } else { None };
        self.wram_page = r.read_i32()?;

        self.mmc3.index = r.read_u8()?;
        r.read_into(&mut self.mmc3.regs)?;
        self.mmc3.mirroring = r.read_u8()?;
        self.mmc3.wram = r.read_u8()?;
        self.mmc3.reload_value = r.read_u8()?;
        self.mmc3.reload_request = r.read_bool()?;
        self.mmc3.irq_enable = r.read_bool()?;
        self.mmc3.counter = r.read_u8()?;
        self.mmc3.irq_asserted = r.read_bool()?;

        r.read_into(&mut self.mmc1.reg)?;
        self.mmc1.bits = r.read_u8()?;
        self.mmc1.shift = r.read_u8()?;
        self.mmc1.filter = r.read_u8()?;

        self.latch.address = r.read_u16()?;
        self.latch.data = r.read_u8()?;

        r.read_into(&mut self.vrc24.prg)?;
        for bank in &mut self.vrc24.chr {
            *bank = r.read_u16()?;
        }
        self.vrc24.mirroring = r.read_u8()?;
        self.vrc24.misc = r.read_u8()?;
        self.vrc24.is_vrc4 = r.read_bool()?;
        self.vrc24.pin_a0 = r.read_u16()?;
        self.vrc24.pin_a1 = r.read_u16()?;
        self.vrc24.use_repeat = r.read_bool()?;
        self.vrc24.latch = r.read_u8()?;
        self.vrc24.mode = r.read_u8()?;
        self.vrc24.count = r.read_u8()?;
        self.vrc24.cycles = r.read_i16()?;
        self.vrc24.pins = r.read_u8()?;
        self.vrc24.irq_asserted = r.read_bool()?;

        r.read_into(&mut self.vrc6.prg)?;
        r.read_into(&mut self.vrc6.chr)?;
        self.vrc6.misc = r.read_u8()?;
        self.vrc6.latch = r.read_u8()?;
        self.vrc6.mode = r.read_u8()?;
        self.vrc6.count = r.read_u8()?;
        self.vrc6.cycles = r.read_i16()?;
        self.vrc6.pin_a0 = r.read_u16()?;
        self.vrc6.pin_a1 = r.read_u16()?;
        self.vrc6.irq_asserted = r.read_bool()?;

        r.read_into(&mut self.vrc7.prg)?;
        r.read_into(&mut self.vrc7.chr)?;
        self.vrc7.misc = r.read_u8()?;
        self.vrc7.latch = r.read_u8()?;
        self.vrc7.mode = r.read_u8()?;
        self.vrc7.count = r.read_u8()?;
        self.vrc7.cycles = r.read_i16()?;
        self.vrc7.pin_a0 = r.read_u16()?;
        self.vrc7.irq_asserted = r.read_bool()?;

        r.read_into(&mut self.vrc1.reg)?;

        self.vrc3.prg = r.read_u8()?;
        self.vrc3.irq = r.read_u8()?;
        self.vrc3.count = r.read_u16()?;
        self.vrc3.reload = r.read_u16()?;
        self.vrc3.irq_asserted = r.read_bool()?;

        self.fme7.index = r.read_u8()?;
        r.read_into(&mut self.fme7.reg)?;
        self.fme7.irq_asserted = r.read_bool()?;

        for bank in &mut self.prg8 {
            *bank = r.read_i32()?;
        }
        for bank in &mut self.chr1k {
            *bank = r.read_i32()?;
        }
        self.mirror = mirror_from_code(r.read_u8()?);
        cart.mirroring = self.mirror;

        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }

        r.read_into(&mut self.eeprom)?;
        self.eep_clock = r.read_u8()?;
        self.eep_state = r.read_u8()?;
        self.eep_command = r.read_u8()?;
        self.eep_output = r.read_u8()?;
        self.custom_irq_asserted = r.read_bool()?;
        if persona & MMC24_STATE_FLAG != 0 {
            r.read_into(&mut self.mmc24_regs)?;
            r.read_into(&mut self.mmc24_latches)?;
            self.mmc24_latches[0] &= 1;
            self.mmc24_latches[1] &= 1;
        } else {
            self.mmc24_regs = MMC24_RESET_REGS;
            self.mmc24_latches = [0; 2];
        }
        Ok(())
    }
}

fn asic_code(asic: Asic) -> u8 {
    match asic {
        Asic::Mmc3Asic => 1,
        Asic::Mmc1 => 2,
        Asic::Latch => 3,
        Asic::Vrc2 => 4,
        Asic::Vrc4 => 5,
        Asic::Vrc6 => 6,
        Asic::Vrc7 => 7,
        Asic::Vrc1 => 8,
        Asic::Vrc3 => 9,
        Asic::Fme7 => 10,
        _ => 13,
    }
}

fn asic_from(code: u8) -> Asic {
    match code {
        1 => Asic::Mmc3Asic,
        2 => Asic::Mmc1,
        3 => Asic::Latch,
        4 => Asic::Vrc2,
        5 => Asic::Vrc4,
        6 => Asic::Vrc6,
        7 => Asic::Vrc7,
        8 => Asic::Vrc1,
        9 => Asic::Vrc3,
        10 => Asic::Fme7,
        _ => Asic::Custom,
    }
}
