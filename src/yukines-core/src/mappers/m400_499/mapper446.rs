//! Mapper 446 — SMD172B FPGA supervisor (`boards/446.c`).
//!
//! One supervisor register file at `$5000-$5FFF` (`REG[0..8]`). `REG[0]` bit 7
//! selects a whole third-party ASIC personality (`REG[0] & 0x1F`, plus the
//! cartridge submapper in the high byte); with bit 7 clear `$8000-$FFFF` is the
//! supervisor's own flash-ROM window. Every personality keeps its own register
//! file and bank callbacks while the host board supplies the shared window
//! programming.
//!
//! `REG[3]`/`REG[1..3]` mask and OR the PRG window, `REG[4]`/`REG[6]` the CHR
//! window, `REG[5]` the WRAM control and `REG[4]` bit 0 the nametable layout.
//! REG[5] bit 2 disables CHR writes. Only modified ROM pages need private storage.

use crate::error::EmuResult;
use crate::mappers::common::asic::{
    Asic, AsicMmC3, Fme7, Latch, Mmc1, Tc3294, Vrc1, Vrc24, Vrc3, Vrc6, Vrc7, H3001,
};
use crate::mappers::common::flash_overlay::FlashOverlay;
use crate::mappers::common::nes2_mmc3::{mirror_code, mirror_from_a000, mirror_from_code};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 446.
pub struct Mapper446 {
    /// Cartridge submapper, part of the personality selector.
    submapper: u8,
    /// `REG[0..8]`.
    exp: [u8; 8],
    /// ASIC that currently owns `$8000-$FFFF`.
    active: Asic,
    /// Active personality selector (`submapper << 8 | REG[0] & 0x1F`, or
    /// `submapper << 8` for the flash window).
    persona: u16,
    /// Active `MMC3_type` of `asic_mmc3.c` (`1` = SHARP, `3` = AX5202P,
    /// `4` = MMC6).
    mmc3_type: u8,
    /// `boards/asic_mmc3.c` register file.
    mmc3: AsicMmC3,
    /// `boards/asic_mmc1.c`.
    mmc1: Mmc1,
    /// `boards/asic_latch.c`.
    latch: Latch,
    /// MMC2 PRG, four CHR banks, mirror control and two pattern latches.
    pnrom: [u8; 6],
    chr_latches: [u8; 2],
    nvram_len: usize,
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
    /// `boards/asic_h3001.c`.
    h3001: H3001,
    /// `boards/asic_tc3294.c` outer latch.
    tc3294: Tc3294,
    /// Four 8 KiB PRG windows.
    prg8: [i32; 4],
    /// Eight 1 KiB CHR windows (no board-private CHR RAM on this board).
    chr1k: [i32; 8],
    /// Main-chip CHR writability (`REG[5]` bit 2).
    chr_writable: bool,
    /// `$6000` page when the board maps PRG ROM there (`setprg8(0x6000, ...)`).
    low_prg: Option<i32>,
    /// `$6000` page of the board WRAM chip (`setprg8r(0x10, 0x6000, ...)`).
    wram_page: i32,
    /// Cached mirroring state.
    mirror: Mirroring,
    /// Board WRAM chip (NES 2.0 header size).
    wram: Vec<u8>,
    rom_crc32: u32,
    flash: FlashOverlay,
    chr_image: FlashOverlay,
    flash_manufacturer: u8,
    flash_model: u8,
    flash_state: u8,
    flash_sector: u32,
    flash_magic1: u32,
    flash_magic2: u32,
    flash_magic_mask: u32,
    flash_timeout: i32,
}

impl Mapper446 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper446 {
        let wram = if cart.nes2 {
            vec![0u8; cart.prg_ram_size + cart.prg_ram_save_size]
        } else {
            Vec::new()
        };
        let mut board = Mapper446 {
            submapper: cart.submapper,
            exp: [0; 8],
            active: Asic::Flash,
            persona: 0,
            mmc3_type: 1,
            mmc3: AsicMmC3::new(),
            mmc1: Mmc1::new(),
            latch: Latch::new(),
            pnrom: [0; 6],
            chr_latches: [0; 2],
            nvram_len: cart.prg_ram_save_size.min(wram.len()),
            vrc24: Vrc24::new(),
            vrc6: Vrc6::new(),
            vrc7: Vrc7::new(),
            vrc1: Vrc1::new(),
            vrc3: Vrc3::new(),
            fme7: Fme7::new(),
            h3001: H3001::new(),
            tc3294: Tc3294::new(),
            prg8: [0; 4],
            chr1k: [0; 8],
            chr_writable: true,
            low_prg: None,
            wram_page: 0,
            mirror: Mirroring::Horizontal,
            wram,
            rom_crc32: cart.rom_crc32,
            flash: FlashOverlay::default(),
            chr_image: FlashOverlay::default(),
            flash_manufacturer: 0,
            flash_model: 0,
            flash_state: 0,
            flash_sector: 0,
            flash_magic1: 0,
            flash_magic2: 0,
            flash_magic_mask: 0,
            flash_timeout: 0,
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
        self.h3001.clear();
        self.tc3294.clear();
        self.exp = [0; 8];
        self.low_prg = None;
        self.flash_state = 0;
        self.flash_timeout = 0;
        self.flash_setup(0x01, 0x7E, 0x20000, 0xAAA, 0x555, 0xFFF);
        self.apply_mode(cart);
    }

    fn clear_irqs(&mut self) {
        self.mmc3.irq_asserted = false;
        self.vrc24.irq_asserted = false;
        self.vrc6.irq_asserted = false;
        self.vrc7.irq_asserted = false;
        self.vrc3.irq_asserted = false;
        self.h3001.irq_asserted = false;
        self.fme7.irq_asserted = false;
    }

    /// `446.c` `applyMode`: `REG[0] & 0x80` selects a personality, otherwise the
    /// supervisor flash window owns `$8000-$FFFF`.
    fn apply_mode(&mut self, cart: &mut CartData) {
        if (self.exp[0] & 0x80) != 0 {
            let key = (u16::from(self.submapper) << 8) | u16::from(self.exp[0] & 0x1F);
            self.persona = key;
            match key {
                0x000 | 0x100 | 0x200 | 0x400 | 0x002 | 0x102 | 0x202 | 0x003 | 0x103 | 0x203
                | 0x00E | 0x104 | 0x204 | 0x108 | 0x10B | 0x20B => {
                    self.active = Asic::Latch;
                    self.latch.clear();
                }
                0x001 | 0x105 | 0x205 | 0x106 | 0x206 | 0x107 | 0x208 => {
                    self.active = Asic::Mmc1;
                    self.mmc1.clear();
                }
                0x004 | 0x101 | 0x201 | 0x209 => {
                    self.active = Asic::Mmc3Asic;
                    self.mmc3_type = 1;
                    self.mmc3.clear();
                    // `MMC3_writeReg(0xA000, REG[4] & 0x04 ? 0 : 1)`.
                    self.mmc3.mirroring = if (self.exp[4] & 0x04) != 0 { 0 } else { 1 };
                }
                0x10E | 0x20E => {
                    self.active = Asic::Mmc3Asic;
                    self.mmc3_type = 1;
                    self.mmc3.clear();
                }
                0x10A | 0x20A => {
                    self.active = Asic::Mmc3Asic;
                    self.mmc3_type = 4;
                    self.mmc3.clear();
                }
                0x006 => {
                    self.active = Asic::Vrc4;
                    self.vrc24.configure(true, 0x42, 0x84, true);
                    self.vrc24.clear();
                }
                0x007 | 0x112 | 0x212 => {
                    self.active = Asic::Vrc2;
                    self.vrc24.configure(false, 0x02, 0x01, false);
                    self.vrc24.clear();
                }
                0x008 | 0x118 | 0x218 | 0x403 => {
                    self.active = Asic::Vrc4;
                    self.vrc24.configure(true, 0x05, 0x0A, true);
                    self.vrc24.clear();
                }
                0x00A | 0x115 | 0x215 => {
                    self.active = Asic::Vrc4;
                    self.vrc24.configure(true, 0x0A, 0x05, true);
                    self.vrc24.clear();
                }
                0x009 | 0x110 => {
                    self.active = Asic::Vrc6;
                    self.vrc6.configure(0x01, 0x02);
                    self.vrc6.clear();
                }
                0x00B => {
                    self.active = Asic::Vrc6;
                    self.vrc6.configure(0x02, 0x01);
                    self.vrc6.clear();
                }
                0x00C | 0x406 => {
                    self.active = Asic::Vrc3;
                    self.vrc3.clear();
                }
                0x00D => {
                    self.active = Asic::Vrc7;
                    self.vrc7.configure(0x18);
                    self.vrc7.clear();
                }
                0x11A | 0x21A => {
                    self.active = Asic::Vrc1;
                    self.vrc1.clear();
                }
                0x301 => {
                    self.active = Asic::H3001;
                    self.h3001.clear();
                }
                0x401 => {
                    self.active = Asic::Tc3294;
                    self.mmc3_type = 3;
                    self.mmc3.clear();
                    self.tc3294.clear();
                }
                0x402 => {
                    self.active = Asic::Fme7;
                    self.fme7.clear();
                }
                0x109 => {
                    self.active = Asic::Custom;
                    self.pnrom = [0, 0, 2, 0, 0, 0];
                    self.chr_latches = [0; 2];
                }
                0x10F | 0x119 => {
                    self.active = Asic::Mmc3Asic;
                    self.mmc3_type = if key == 0x10F { 3 } else { 1 };
                    self.mmc3.clear();
                    self.latch.clear();
                }
                _ => {}
            }
        } else {
            self.active = Asic::Flash;
            self.persona = u16::from(self.submapper) << 8;
        }
        self.sync(cart);
    }

    /// `446.c` `sync`: the outer mask/OR registers feed every personality.
    fn sync(&mut self, cart: &mut CartData) {
        let prg_and = i32::from(self.exp[3] ^ if self.submapper == 2 { 0x00 } else { 0xFF });
        let prg_or = i32::from(self.exp[1]) | (i32::from(self.exp[2]) << 8);
        let chr_and = i32::from((self.exp[4] << 2) & 0xE0) ^ 0xFF;
        let chr_or = i32::from(self.exp[6]);
        self.chr_writable = (self.exp[5] & 0x04) == 0;
        if self.active == Asic::Flash {
            self.low_prg = None;
            self.sp8(0x8000, prg_or);
            self.sp8(0xA000, prg_or + 1);
            self.sp8(0xC000, if self.submapper == 3 { 0x1E } else { 0x3E });
            self.sp8(0xE000, if self.submapper == 3 { 0x1F } else { 0x3F });
            self.sc8(chr_or);
            let mirror = if (self.exp[4] & 1) != 0 {
                Mirroring::Vertical
            } else {
                Mirroring::Horizontal
            };
            self.set_mirror(cart, mirror);
            return;
        }
        self.mapper_sync(cart, prg_and, prg_or, chr_and, chr_or);
    }

    /// The `mapperSync` callback of the active personality.
    fn mapper_sync(
        &mut self,
        cart: &mut CartData,
        prg_and: i32,
        prg_or: i32,
        chr_and: i32,
        chr_or: i32,
    ) {
        match self.persona {
            0x000 | 0x100 | 0x200 | 0x400 => {
                let and = prg_and >> 1;
                let or = prg_or >> 1;
                self.sp16(0x8000, (i32::from(self.latch.data) & and) | (or & !and));
                self.sp16(0xC000, or | and);
                self.sc8(chr_or);
                self.set_mirror(cart, mirror_hv(self.exp[4]));
            }
            0x104 | 0x204 => {
                let and = prg_and >> 2;
                let or = prg_or >> 2;
                self.sp32(0x8000, (i32::from(self.latch.data) & and) | (or & !and));
                self.sc8(chr_or);
                let mirror = if (self.latch.data & 0x10) != 0 {
                    Mirroring::SingleHigh
                } else {
                    Mirroring::SingleLow
                };
                self.set_mirror(cart, mirror);
            }
            0x002 | 0x102 | 0x202 => {
                for offset in 0..4i32 {
                    let bank = ((i32::from(self.latch.data) << 2) | offset) & prg_and | prg_or;
                    self.sp8(0x8000 + (offset as u16) * 0x2000, bank);
                }
                self.sc8(chr_or);
                self.set_mirror(cart, mirror_hv(self.exp[4]));
            }
            0x003 | 0x103 | 0x203 => {
                for offset in 0..4i32 {
                    let bank = offset & prg_and | prg_or;
                    self.sp8(0x8000 + (offset as u16) * 0x2000, bank);
                }
                let wide = if (self.exp[4] & 1) != 0 { 7 } else { 3 };
                self.sc8(i32::from(self.latch.data) & wide);
                self.set_mirror(cart, mirror_hv(self.exp[4]));
            }
            0x00E => {
                for offset in 0..4i32 {
                    let bank = offset & prg_and | prg_or;
                    self.sp8(0x8000 + (offset as u16) * 0x2000, bank);
                }
                let value = ((i32::from(self.latch.data) << 1) & 2)
                    | ((i32::from(self.latch.data) >> 1) & 1);
                self.sc8(value);
                self.set_mirror(cart, mirror_hv(self.exp[4]));
            }
            0x108 => {
                let and = prg_and >> 2;
                let or = prg_or >> 2;
                let value = i32::from(self.latch.data);
                self.sp32(0x8000, ((value >> 4) & and) | (or & !and));
                self.sc8(value & 3);
                self.set_mirror(cart, mirror_hv(self.exp[4]));
            }
            0x10B | 0x20B => {
                let and = prg_and >> 1;
                let chr_shift = chr_and >> 3;
                let or = prg_or >> 1;
                let chr_shift_or = chr_or >> 3;
                let value = i32::from(self.latch.data);
                self.sp16(0x8000, ((value >> 4) & and) | (or & !and));
                self.sp16(0xC000, or | and);
                self.sc8((value & chr_shift) | (chr_shift_or & !chr_shift));
                let mirror = if (self.latch.data & 0x80) != 0 {
                    Mirroring::SingleHigh
                } else {
                    Mirroring::SingleLow
                };
                self.set_mirror(cart, mirror);
            }
            0x001 | 0x105 | 0x205 | 0x106 | 0x206 | 0x107 | 0x208 => {
                let and = prg_and >> 1;
                let chr_shift = if self.persona == 0x107 || self.persona == 0x208 {
                    (chr_and >> 2) & 0x0F
                } else {
                    chr_and >> 2
                };
                let or = prg_or >> 1;
                let chr_shift_or = chr_or >> 2;
                self.mmc1_sync_wram(i32::from(self.exp[5]));
                // SUROM connects the first CHR bank's bit 4 to PRG A18.
                let high = if matches!(self.persona, 0x107 | 0x208) {
                    self.mmc1.chr_bank(0) & 0x10 & and
                } else {
                    0
                };
                self.mmc1_sync_prg(and, (or & !and) | high);
                self.mmc1_sync_chr(chr_shift, chr_shift_or & !chr_shift);
                let code = self.mmc1.mirroring();
                self.set_mirror_code(cart, code);
            }
            0x109 => {
                for (slot, bank) in [self.pnrom[0], 0xFD, 0xFE, 0xFF].into_iter().enumerate() {
                    self.prg8[slot] = (i32::from(bank) & prg_and) | (prg_or & !prg_and);
                }
                for half in 0..2 {
                    let bank = self.pnrom[1 + half * 2 + usize::from(self.chr_latches[half])];
                    self.sc4(
                        (half as u16) << 12,
                        (i32::from(bank) & chr_and) | (chr_or & !chr_and),
                    );
                }
                self.set_mirror(cart, mirror_from_a000(self.pnrom[5]));
            }
            0x10F => {
                let mask = prg_and >> 2;
                self.sp32(
                    0x8000,
                    (i32::from(self.latch.data) & mask) | ((prg_or >> 2) & !mask),
                );
                self.mmc3_sync_chr(chr_and, chr_or & !chr_and);
                self.asic_sync_mirror(cart);
            }
            0x119 => {
                let page = i32::from(self.latch.data);
                self.mmc3_sync_prg(
                    prg_and & 0x0F,
                    ((page << 4) & prg_and) | (prg_or & !prg_and),
                );
                self.mmc3_sync_chr(
                    chr_and & 0x7F,
                    ((page << 7) & chr_and) | (chr_or & !chr_and),
                );
                self.asic_sync_mirror(cart);
            }
            0x004 | 0x101 | 0x201 | 0x209 | 0x10A | 0x20A => {
                self.mmc3_sync_wram(i32::from(self.exp[5]));
                self.mmc3_sync_prg(prg_and, prg_or & !prg_and);
                self.mmc3_sync_chr(chr_and, chr_or & !chr_and);
                self.asic_sync_mirror(cart);
            }
            0x10E | 0x20E => {
                self.mmc3_sync_wram(i32::from(self.exp[5]));
                self.mmc3_sync_prg(prg_and, prg_or & !prg_and);
                self.mmc3_sync_chr(chr_and & 0x7F, chr_or & !chr_and);
                let mirror = if (self.mmc3.chr_bank(0) & 0x80) != 0 {
                    Mirroring::SingleHigh
                } else {
                    Mirroring::SingleLow
                };
                self.set_mirror(cart, mirror);
            }
            0x006 | 0x007 | 0x008 | 0x00A | 0x112 | 0x118 | 0x212 | 0x218 | 0x115 | 0x215
            | 0x403 => {
                self.vrc24_sync_wram(i32::from(self.exp[5]));
                self.vrc24_sync_prg(prg_and, prg_or & !prg_and);
                self.vrc24_sync_chr(chr_and, chr_or & !chr_and);
                let code = self.vrc24.mirroring_code();
                self.set_mirror_code(cart, code);
            }
            0x009 | 0x00B | 0x110 => {
                self.vrc6_sync_wram(i32::from(self.exp[5]));
                self.vrc6_sync_prg(prg_and, prg_or & !prg_and);
                self.vrc6_sync_chr(chr_and, chr_or & !chr_and);
                let code = self.vrc6.mirroring_code();
                self.set_mirror_code(cart, code);
            }
            0x00D => {
                self.vrc7_sync_wram(i32::from(self.exp[5]));
                self.vrc7_sync_prg(prg_and, prg_or & !prg_and);
                self.vrc7_sync_chr(chr_and, chr_or & !chr_and);
                let code = self.vrc7.mirroring_code();
                self.set_mirror_code(cart, code);
            }
            0x11A | 0x21A => {
                self.vrc1_sync_prg(prg_and, prg_or & !prg_and);
                self.vrc1_sync_chr(chr_and, chr_or & !chr_and);
                let code = self.vrc1.mirroring_code();
                self.set_mirror_code(cart, code);
            }
            0x00C | 0x406 => {
                let and = prg_and >> 1;
                let or = prg_or >> 1;
                self.vrc3_sync_wram(i32::from(self.exp[5]));
                self.vrc3_sync_prg(and, or & !and);
                self.vrc3_sync_chr(chr_and, chr_or & !chr_and);
                self.set_mirror(cart, mirror_hv(self.exp[4]));
            }
            0x301 => {
                self.h3001_sync_prg(prg_and, prg_or & !prg_and);
                self.h3001_sync_chr();
                let code = self.h3001.mirroring_code();
                self.set_mirror_code(cart, code);
            }
            0x401 => {
                self.tc3294_sync_wram(i32::from(self.exp[5]));
                self.tc3294_sync_prg(prg_and, prg_or);
                self.sc8(0);
                self.asic_sync_mirror(cart);
            }
            0x402 => {
                self.fme7_sync_wram(0);
                self.fme7_sync_prg(prg_and, prg_or & !prg_and);
                self.fme7_sync_chr(chr_and, chr_or & !chr_and);
                let code = self.fme7.mirroring_code();
                self.set_mirror_code(cart, code);
            }
            _ => {}
        }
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

    fn prg_byte(&self, cart: &CartData, bank: i32, addr: u16) -> u8 {
        let offset = usize::from(addr & 0x1FFF);
        if self.flash.is_empty() {
            return cart.read_prg_bank(bank, 8192, offset);
        }
        let banks = (cart.prg.len() / 8192).max(1) as i32;
        let index = bank.rem_euclid(banks) as usize;
        self.flash.read(&cart.prg, index * 8192 + offset)
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let slot = ((addr >> 13) & 3) as usize;
        self.prg_byte(cart, self.prg8[slot], addr)
    }

    fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let slot = ((addr >> 10) & 7) as usize;
        let offset = usize::from(addr & 0x3FF);
        let bank = self.chr1k[slot];
        if cart.chr_is_ram || self.chr_image.is_empty() {
            return cart.read_chr_bank(bank, 1024, offset);
        }
        let banks = (cart.chr.len() / 1024).max(1) as i32;
        let index = bank.rem_euclid(banks) as usize;
        self.chr_image.read(&cart.chr, index * 1024 + offset)
    }

    fn write_chr(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if !self.chr_writable {
            return;
        }
        let bank = self.chr1k[((addr >> 10) & 7) as usize];
        let offset = usize::from(addr & 0x3FF);
        if cart.chr_is_ram {
            cart.write_chr_bank(bank, 1024, offset, value);
        } else {
            let banks = (cart.chr.len() / 1024).max(1) as i32;
            let index = bank.rem_euclid(banks) as usize;
            self.chr_image.write_byte(&cart.chr, index * 1024 + offset, value);
        }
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
            Some(bank) => self.prg_byte(cart, bank, addr),
            None => self.wram_read(addr),
        }
    }

    /// `$6000-$7FFF` of the active personality.
    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        match self.active {
            Asic::Mmc3Asic | Asic::Tc3294 => {
                let always = self.mmc3_type == 4 || self.mmc3_type == 3;
                if always || (self.mmc3.wram & 0x80) != 0 {
                    self.low_read(cart, addr)
                } else {
                    (addr >> 8) as u8
                }
            }
            Asic::Mmc1 => {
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
        if self.active == Asic::Flash {
            self.flash_read(cart, addr)
        } else {
            self.read_prg(cart, addr)
        }
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.active == Asic::Flash {
            let offset = self.flash_offset(cart, addr);
            self.flash_write(cart, offset, value);
            return;
        }
        match self.persona {
            0x000 | 0x100 | 0x200 | 0x400 | 0x002 | 0x102 | 0x202 | 0x003 | 0x103 | 0x203
            | 0x00E | 0x104 | 0x204 | 0x108 | 0x10B | 0x20B => {
                self.latch.address = addr;
                self.latch.data = value;
                self.sync(cart);
            }
            0x001 | 0x105 | 0x205 | 0x106 | 0x206 | 0x107 | 0x208 => {
                self.mmc1_write_reg(cart, addr, value)
            }
            0x109 if addr >= 0xA000 => {
                self.pnrom[usize::from((addr >> 12) - 10)] = value;
                self.sync(cart);
            }
            0x004 | 0x101 | 0x201 | 0x209 | 0x10A | 0x20A | 0x10E | 0x20E | 0x401 | 0x10F
            | 0x119 => {
                self.mmc3_reg_state(addr, value);
                if self.persona == 0x401 && (0x6000..0x8000).contains(&addr) {
                    self.tc3294_write_step(value);
                }
                if addr < 0xC000 {
                    self.sync(cart);
                }
            }
            0x006 | 0x007 | 0x008 | 0x00A | 0x112 | 0x118 | 0x212 | 0x218 | 0x115 | 0x215
            | 0x403 => {
                self.vrc24.write(addr, value);
                self.sync(cart);
            }
            0x009 | 0x00B | 0x110 => {
                self.vrc6.write(addr, value);
                self.sync(cart);
            }
            0x00D => {
                self.vrc7.write(addr, value);
                self.sync(cart);
            }
            0x11A | 0x21A => {
                self.vrc1.reg[usize::from((addr >> 12) & 7)] = value;
                self.sync(cart);
            }
            0x00C | 0x406 => {
                self.vrc3.write(addr, value);
                self.sync(cart);
            }
            0x301 => {
                if addr < 0xC000 {
                    self.h3001.write(addr, value);
                    self.sync(cart);
                }
            }
            0x402 => {
                if addr < 0xC000 {
                    self.fme7.write(addr, value);
                    self.sync(cart);
                }
            }
            _ => {}
        }
    }

    fn write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match self.persona {
            0x00E => {
                // CNROM with a Konami latch over `$6000-$7FFF`.
                self.latch.address = addr;
                self.latch.data = value;
                self.sync(cart);
            }
            0x001 | 0x105 | 0x205 | 0x106 | 0x206 | 0x107 | 0x208 => {
                if (self.mmc1.reg[3] & 0x10) == 0 {
                    self.wram_write(addr, value);
                }
            }
            0x004 | 0x101 | 0x201 | 0x209 | 0x10A | 0x20A | 0x10E | 0x20E | 0x10F | 0x119 => {
                let always = self.mmc3_type == 4;
                let enabled = (self.mmc3.wram & 0x80) != 0 || self.mmc3_type == 3;
                if always || (enabled && (self.mmc3.wram & 0x40) == 0) {
                    self.wram_write(addr, value);
                    if matches!(self.persona, 0x10F | 0x119) {
                        self.latch.data = if self.persona == 0x10F {
                            addr as u8
                        } else {
                            value
                        };
                        self.sync(cart);
                    }
                }
            }
            0x401 => {
                if (self.mmc3.wram & 0x40) == 0 {
                    self.wram_write(addr, value);
                }
                self.tc3294_write_step(value);
                self.sync(cart);
            }
            0x006 | 0x007 | 0x008 | 0x00A | 0x112 | 0x118 | 0x212 | 0x218 | 0x115 | 0x215
            | 0x403 => {
                if (self.vrc24.misc & 1) != 0 || self.wram.len() >= 8192 {
                    self.wram_write(addr, value);
                }
            }
            0x009 | 0x00B | 0x110 => {
                if (self.vrc6.misc & 0x80) != 0 {
                    self.wram_write(addr, value);
                }
            }
            0x00D => {
                if (self.vrc7.misc & 0x80) != 0 {
                    self.wram_write(addr, value);
                }
            }
            0x402 => {
                if (self.fme7.reg[8] & 0x80) != 0 {
                    self.wram_write(addr, value);
                }
            }
            _ => self.wram_write(addr, value),
        }
    }

    /// `446.c` `writeReg` for `$5000-$5FFF`: `REG[A & 7] = V`.
    fn write_supervisor(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let index = usize::from(addr & 7);
        if index == 0 {
            self.exp[0] = value;
            self.apply_mode(cart);
        } else {
            self.exp[index] = value;
            self.sync(cart);
        }
    }

    fn tick(&mut self) {
        if self.active == Asic::Flash {
            self.flash_tick();
            return;
        }
        match self.active {
            Asic::Mmc1 => self.mmc1.tick(),
            Asic::Vrc4 | Asic::Vrc2 => self.vrc24.tick(),
            Asic::Vrc6 => self.vrc6.tick(),
            Asic::Vrc7 => self.vrc7.tick(),
            Asic::Vrc3 => self.vrc3.tick(),
            Asic::H3001 => self.h3001.tick(),
            Asic::Fme7 => self.fme7.tick(),
            _ => {}
        }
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

    /// `TC3294_writeReg`, the `$6000` write callback of the MMC3 core.
    fn tc3294_write_step(&mut self, value: u8) {
        if (self.tc3294.reg[3] & 0x40) == 0 {
            self.tc3294.reg[usize::from(self.tc3294.index & 3)] = value;
            self.tc3294.index = self.tc3294.index.wrapping_add(1);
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
            self.chr1k[usize::from(slot)] = ((i32::from(self.vrc24.chr[usize::from(slot)])
                >> u32::from(self.active == Asic::Vrc2))
                & and)
                | or;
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

    fn h3001_sync_prg(&mut self, and: i32, or: i32) {
        for slot in 0..4u8 {
            self.prg8[usize::from(slot)] = (self.h3001.prg_bank(slot) & and) | or;
        }
    }

    fn h3001_sync_chr(&mut self) {
        for slot in 0..8u8 {
            self.chr1k[usize::from(slot)] = i32::from(self.h3001.chr[usize::from(slot)]);
        }
    }

    fn tc3294_sync_wram(&mut self, or: i32) {
        self.mmc3_sync_wram(or);
    }

    fn tc3294_sync_prg(&mut self, and: i32, or: i32) {
        let prg_mask = i32::from(!self.tc3294.reg[3]) & 0x3F;
        let prg_base =
            i32::from(self.tc3294.reg[1]) | ((i32::from(self.tc3294.reg[2]) << 2) & 0x300);
        self.mmc3_sync_prg(prg_mask & and, ((prg_base & !prg_mask) & and) | (or & !and));
    }

    // ---- flash ROM ----

    /// `flashrom_init`.
    fn flash_setup(
        &mut self,
        manufacturer: u8,
        model: u8,
        sector: u32,
        magic1: u32,
        magic2: u32,
        mask: u32,
    ) {
        self.flash_manufacturer = manufacturer;
        self.flash_model = model;
        self.flash_sector = sector;
        self.flash_magic1 = magic1;
        self.flash_magic2 = magic2;
        self.flash_magic_mask = mask;
    }

    /// `Page[A >> 11] + A - PRGptr[0]`: the ROM offset of the byte a CPU
    /// address currently maps to.
    fn flash_offset(&self, cart: &CartData, addr: u16) -> u32 {
        let slot = ((addr >> 13) & 3) as usize;
        let banks = (cart.prg.len() / 8192).max(1) as i32;
        let bank = self.prg8[slot].rem_euclid(banks) as u32;
        (bank << 13) | u32::from(addr & 0x1FFF)
    }

    /// `flashrom_read`.
    fn flash_read(&self, cart: &CartData, addr: u16) -> u8 {
        if self.flash_state == 0x90 {
            return if (addr & 1) != 0 {
                self.flash_model
            } else {
                self.flash_manufacturer
            };
        }
        let base = self.read_prg(cart, addr);
        if self.flash_timeout != 0 {
            let toggle = if (self.flash_timeout & 1) != 0 {
                0x40
            } else {
                0x00
            };
            (base ^ toggle) & !0x88
        } else {
            base
        }
    }

    /// `flashrom_write`.
    fn flash_write(&mut self, cart: &CartData, full_address: u32, value: u8) {
        let compare = full_address & self.flash_magic_mask;
        if cart.prg.is_empty() {
            return;
        }
        let size = cart.prg.len() as u32;
        let mut full = full_address & (size - 1);
        match self.flash_state {
            0x00 => {
                if compare == self.flash_magic1 && value == 0xAA {
                    self.flash_state = 0x01;
                }
            }
            0x01 => {
                if compare == self.flash_magic2 && value == 0x55 {
                    self.flash_state = 0x02;
                }
            }
            0x02 => {
                if compare == self.flash_magic1 {
                    self.flash_state = value;
                }
            }
            0x80 => {
                if compare == self.flash_magic1 && value == 0xAA {
                    self.flash_state = 0x81;
                }
            }
            0x81 => {
                if compare == self.flash_magic2 && value == 0x55 {
                    self.flash_state = 0x82;
                }
            }
            0x82 => {
                if value == 0x30 {
                    full &= !(self.flash_sector - 1);
                    let end = (full + self.flash_sector).min(size) as usize;
                    self.flash.erase_range(&cart.prg, full as usize, end);
                    self.flash_timeout = self.flash_sector as i32;
                } else if value == 0x10 && compare == self.flash_magic1 {
                    self.flash.erase_range(&cart.prg, 0, cart.prg.len());
                    self.flash_timeout = size as i32;
                } else if value == 0xF0 {
                    self.flash_state = 0;
                }
            }
            0x90 => {
                if value == 0xF0 {
                    self.flash_state = 0;
                }
            }
            0xA0 => {
                self.flash.write_byte(&cart.prg, full as usize, value);
                self.flash_state = 0;
            }
            _ => {}
        }
    }

    /// `flashrom_cpuCycle`.
    fn flash_tick(&mut self) {
        if self.flash_timeout != 0 {
            self.flash_timeout -= 1;
            if self.flash_timeout == 0 {
                self.flash_state = 0;
            }
        }
    }
}

/// `setmirror(reg & 1 ? MI_V : MI_H)`.
fn mirror_hv(value: u8) -> Mirroring {
    if (value & 1) != 0 {
        Mirroring::Vertical
    } else {
        Mirroring::Horizontal
    }
}

impl Mapper for Mapper446 {
    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
            || self.vrc24.irq_asserted
            || self.vrc6.irq_asserted
            || self.vrc7.irq_asserted
            || self.vrc3.irq_asserted
            || self.h3001.irq_asserted
            || self.fme7.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        !matches!(self.active, Asic::Latch | Asic::Mmc3Asic | Asic::Tc3294)
    }

    fn switches_ppu_clock(&self) -> bool {
        true
    }

    fn clocks_only_on_hblank(&self) -> bool {
        // The selector is restored from the save state. PNROM alone latches
        // pattern addresses, even on dots outside rendered HBlank.
        self.persona != 0x109
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        let saved = self.nvram_len.min(self.wram.len());
        self.wram[saved..].fill(0);
        // The writable pattern overlay is volatile. The separate PRG flash
        // retains programmed sectors across power cycles.
        self.chr_image = FlashOverlay::default();
        self.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.clear_irqs();
        self.exp = [0; 8];
        self.apply_mode(cart);
    }

    fn clear_irq_line(&mut self) {
        self.clear_irqs();
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        self.read_rom(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        self.read_rom(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.cpu_write_exp(cart, addr, value, _ctx);
            return;
        }
        if addr < 0x8000 {
            self.write_wram(cart, addr, value);
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if self.active == Asic::Flash && (0x5000..0x6000).contains(&addr) {
            self.write_supervisor(cart, addr, val);
        } else if self.persona == 0x10F && (0x4020..0x6000).contains(&addr) && addr & 0x100 != 0 {
            self.latch.data = val >> 4;
            self.sync(cart);
        }
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.write_wram(cart, addr, val);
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

    fn ppu_clock(&mut self, cart: &mut CartData, addr_bus: u16, ctx: &PpuBusCtx) {
        if self.persona == 0x109 && matches!(addr_bus & 0x2FF0, 0x0FD0 | 0x0FE0) {
            let latch = &mut self.chr_latches[usize::from((addr_bus >> 12) & 1)];
            let next = ((addr_bus >> 5) & 1) as u8;
            if *latch != next {
                *latch = next;
                self.sync(cart);
            }
        }
        if !ctx.rendered_hblank() {
            return;
        }
        if self.active == Asic::Mmc3Asic || self.active == Asic::Tc3294 {
            self.mmc3.clock(true);
        }
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        if self.nvram_len == 0 {
            return Vec::new();
        }
        vec![self.wram[..self.nvram_len.min(self.wram.len())].to_vec()]
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if let Some(block) = blocks.first() {
            let len = block.len().min(self.nvram_len).min(self.wram.len());
            self.wram[..len].copy_from_slice(&block[..len]);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.exp);
        w.write_u16(self.persona);
        w.write_u8(asic_code(self.active));
        w.write_u8(self.mmc3_type);
        w.write_bool(self.chr_writable);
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

        w.write_bytes(&self.h3001.prg);
        w.write_bytes(&self.h3001.chr);
        w.write_u8(self.h3001.layout);
        w.write_u8(self.h3001.nt);
        w.write_u8(self.h3001.irq);
        w.write_u16(self.h3001.reload);
        w.write_u16(self.h3001.count);
        w.write_bool(self.h3001.irq_asserted);

        w.write_u8(self.tc3294.index);
        w.write_bytes(&self.tc3294.reg);

        for bank in self.prg8 {
            w.write_i32(bank);
        }
        for bank in self.chr1k {
            w.write_i32(bank);
        }
        w.write_u8(mirror_code(self.mirror));

        w.write_sized_bytes(&self.wram);
        self.flash.save_tagged(w, self.rom_crc32);
        self.chr_image.save_tagged(w, self.rom_crc32);

        w.write_u8(self.flash_manufacturer);
        w.write_u8(self.flash_model);
        w.write_u8(self.flash_state);
        w.write_u32(self.flash_sector);
        w.write_u32(self.flash_magic1);
        w.write_u32(self.flash_magic2);
        w.write_u32(self.flash_magic_mask);
        w.write_i32(self.flash_timeout);
        if self.persona == 0x109 {
            w.write_bytes(b"PNRM");
            w.write_bytes(&self.pnrom);
            w.write_bytes(&self.chr_latches);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.exp)?;
        self.persona = r.read_u16()?;
        self.active = asic_from(r.read_u8()?);
        self.mmc3_type = r.read_u8()?;
        self.chr_writable = r.read_bool()?;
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

        r.read_into(&mut self.h3001.prg)?;
        r.read_into(&mut self.h3001.chr)?;
        self.h3001.layout = r.read_u8()?;
        self.h3001.nt = r.read_u8()?;
        self.h3001.irq = r.read_u8()?;
        self.h3001.reload = r.read_u16()?;
        self.h3001.count = r.read_u16()?;
        self.h3001.irq_asserted = r.read_bool()?;

        self.tc3294.index = r.read_u8()?;
        r.read_into(&mut self.tc3294.reg)?;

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
        self.flash.load_tagged(r, &cart.prg, self.rom_crc32)?;
        self.chr_image.load_tagged(r, &cart.chr, self.rom_crc32)?;
        // Old states contained a second, authoritative CHR RAM image.
        // New states store RAM once in the cartridge body.
        if cart.chr_is_ram && !self.chr_image.is_empty() {
            self.chr_image.apply(&mut cart.chr);
            self.chr_image = FlashOverlay::default();
        }

        self.flash_manufacturer = r.read_u8()?;
        self.flash_model = r.read_u8()?;
        self.flash_state = r.read_u8()?;
        self.flash_sector = r.read_u32()?;
        self.flash_magic1 = r.read_u32()?;
        self.flash_magic2 = r.read_u32()?;
        self.flash_magic_mask = r.read_u32()?;
        self.flash_timeout = r.read_i32()?;
        if self.persona == 0x109 && r.consume_prefix(b"PNRM") {
            r.read_into(&mut self.pnrom)?;
            r.read_into(&mut self.chr_latches)?;
            for latch in &mut self.chr_latches {
                *latch &= 1;
            }
        } else if matches!(self.persona, 0x109 | 0x10F | 0x119) && self.active == Asic::Flash {
            // Older states kept the supervisor active for these selectors.
            self.apply_mode(cart);
        } else if matches!(self.persona, 0x107 | 0x208 | 0x403 | 0x007 | 0x112 | 0x212) {
            self.sync(cart);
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
        Asic::H3001 => 11,
        Asic::Tc3294 => 12,
        Asic::Flash => 14,
        _ => 13,
    }
}

fn asic_from(code: u8) -> Asic {
    match code {
        2 => Asic::Mmc1,
        3 => Asic::Latch,
        4 => Asic::Vrc2,
        5 => Asic::Vrc4,
        6 => Asic::Vrc6,
        7 => Asic::Vrc7,
        8 => Asic::Vrc1,
        9 => Asic::Vrc3,
        10 => Asic::Fme7,
        11 => Asic::H3001,
        12 => Asic::Tc3294,
        13 => Asic::Custom,
        14 => Asic::Flash,
        _ => Asic::Mmc3Asic,
    }
}
