//! Mapper 351 — Techline XB (`351.c`), an MMC3/MMC1/VRC4 personality switch.
//!
//! Split out of `mappers/nes2_w5a.rs`. `$5000-$5003` selects the active core:
//! `reg[0]` bit 1 picks MMC3 versus the VRC4/MMC1 pair, bit 0 picks VRC4
//! (`1`) versus MMC1 (`0`). While the cartridge declares CHR RAM the board
//! concatenates PRG + CHR into `prg_image` so the VRC4/MMC1 personalities can
//! address the CHR RAM through the PRG window.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 351 — Techline XB.
pub struct Mapper351 {
    core: Nes2Mmc3Core,
    /// `reg[0..4]`: `$5000-$5003`.
    exp: [u8; 4],
    /// DIP-switch latch (`regRead` returns it over `$4020-$5FFF`).
    pad: u8,
    /// True once the `$4020-$5FFF` DIP read path is installed (the reference
    /// driver switches it on at power-on and never removes it).
    pad_read: bool,
    /// Board-private CHR RAM (`setchr1r(0x10, ...)`); sized from the header.
    chr_ram: Vec<u8>,
    /// PRG + CHR concatenation used while CHR RAM is enabled.
    prg_image: Option<Vec<u8>>,
    // ---- MMC1 personality ----
    mmc1: [u8; 4],
    mmc1_bits: u8,
    mmc1_shift: u8,
    mmc1_filter: u8,
    // ---- VRC4 personality ----
    vrc_prg: [u8; 2],
    vrc_chr: [u16; 8],
    vrc_mirroring: u8,
    vrc_misc: u8,
    vrc_a0: u16,
    vrc_a1: u16,
    vrc_irq_latch: u8,
    vrc_irq_mode: u8,
    vrc_irq_count: u8,
    vrc_irq_cycles: i16,
}

impl Mapper351 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper351 {
        let prg_image = if cart.chr_ram_size != 0 {
            let mut image = cart.prg.clone();
            image.extend_from_slice(&cart.chr);
            Some(image)
        } else {
            None
        };
        let mut board = Mapper351 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            exp: [0; 4],
            pad: 0,
            pad_read: false,
            chr_ram: vec![0u8; cart.chr_ram_size],
            prg_image,
            mmc1: [0; 4],
            mmc1_bits: 0,
            mmc1_shift: 0,
            mmc1_filter: 0,
            vrc_prg: [0; 2],
            vrc_chr: [0; 8],
            vrc_mirroring: 0,
            vrc_misc: 0,
            vrc_a0: 0x05,
            vrc_a1: 0x0A,
            vrc_irq_latch: 0,
            vrc_irq_mode: 0,
            vrc_irq_count: 0,
            vrc_irq_cycles: 0,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    // ------------------------------------------------------------------
    // Window helpers
    // ------------------------------------------------------------------

    fn set_prg8(&mut self, slot: usize, bank: i32) {
        self.core.prg8[slot & 3] = bank;
    }

    fn set_prg16(&mut self, first_slot: usize, bank: i32) {
        for offset in 0..2usize {
            self.set_prg8(first_slot + offset, bank * 2 + offset as i32);
        }
    }

    fn set_prg32(&mut self, bank: i32) {
        for slot in 0..4usize {
            self.set_prg8(slot, bank * 4 + slot as i32);
        }
    }

    fn set_chr_chip(&mut self, slot: usize, bank: i32) {
        self.core.chr1k[slot & 7] = ChrSrc::Chip(bank);
    }

    fn set_chr_ram(&mut self, slot: usize, bank: i32) {
        self.core.chr1k[slot & 7] = ChrSrc::Ram(bank);
    }

    fn set_chr4(&mut self, first_slot: usize, bank: i32) {
        for offset in 0..4usize {
            self.set_chr_chip(first_slot + offset, bank * 4 + offset as i32);
        }
    }

    fn set_chr8(&mut self, bank: i32) {
        for offset in 0..8usize {
            self.set_chr_chip(offset, bank * 8 + offset as i32);
        }
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let slot = usize::from((addr >> 13) & 3);
        let offset = usize::from(addr & 0x1FFF);
        if let Some(image) = self.prg_image.as_ref() {
            let banks = i32::max(1, image.len() as i32 / 8192);
            let bank = self.core.prg8[slot].rem_euclid(banks) as usize;
            if let Some(byte) = image.get(bank * 8192 + offset) {
                return *byte;
            }
        }
        cart.read_prg_bank(self.core.prg8[slot], 8192, offset)
    }

    // ------------------------------------------------------------------
    // Personality switch
    // ------------------------------------------------------------------

    /// `applyMode` / `sync` of `351.c`.
    fn sync(&mut self, cart: &mut CartData) {
        let reg = self.exp;
        let prg_mask_chrrom = i32::max(1, cart.prg.len() as i32 / 8192) - 1;
        let prg_mask_chrram = match self.prg_image.as_ref() {
            Some(image) => (image.len() as i32 / 8192) - 1,
            None => prg_mask_chrrom,
        };
        let prg_and = if (reg[2] & 0x10) != 0 {
            0x00
        } else if (reg[2] & 0x04) != 0 {
            0x0F
        } else {
            0x1F
        };
        let chr_and = if (reg[2] & 0x40) != 0 {
            0x00
        } else if (reg[2] & 0x20) != 0 {
            0x7F
        } else if (reg[2] & 0x10) != 0 {
            0x1F
        } else {
            0xFF
        };
        let chrram_active = !self.chr_ram.is_empty();
        let or_mask = if (reg[2] & 0x01) != 0 && chrram_active {
            prg_mask_chrram
        } else {
            prg_mask_chrrom
        };
        let prg_or = (i32::from(reg[1]) >> 1) & or_mask & !prg_and;
        let chr_or = (i32::from(reg[0]) << 1) & !chr_and;
        if (reg[2] & 0x10) != 0 {
            if (reg[2] & 0x08) != 0 {
                for slot in 0..4usize {
                    self.set_prg8(slot, prg_or);
                }
            } else if (reg[2] & 0x04) != 0 {
                self.set_prg16(0, prg_or >> 1);
                self.set_prg16(2, prg_or >> 1);
            } else {
                self.set_prg32(prg_or >> 2);
            }
        } else if (reg[0] & 0x02) == 0 {
            self.core.sync_prg(prg_and, prg_or);
        } else if (reg[0] & 0x01) != 0 {
            self.vrc_sync_prg(prg_and, prg_or);
        } else {
            self.mmc1_sync_prg(prg_and >> 1, prg_or >> 1);
        }
        if (reg[2] & 0x01) != 0 && chrram_active {
            for slot in 0..8usize {
                self.set_chr_ram(slot, slot as i32);
            }
        } else if (reg[2] & 0x40) != 0 {
            self.set_chr8(chr_or >> 3);
        } else if (reg[0] & 0x02) == 0 {
            self.core.sync_chr(chr_and, chr_or);
        } else if (reg[0] & 0x01) != 0 {
            self.vrc_sync_chr(chr_and, chr_or);
        } else {
            self.mmc1_sync_chr(chr_and >> 2, chr_or >> 2);
        }
        if (reg[0] & 0x02) == 0 {
            cart.mirroring = mirror_from_a000(self.core.a000b);
        } else if (reg[0] & 0x01) != 0 {
            cart.mirroring = self.vrc_mirroring_value();
        } else {
            cart.mirroring = self.mmc1_mirroring();
        }
        self.core.mirror = cart.mirroring;
    }

    // ---- VRC4 personality ----

    fn vrc_write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let decoded = (addr & 0xF000)
            | (if (addr & self.vrc_a0) != 0 { 1 } else { 0 })
            | (if (addr & self.vrc_a1) != 0 { 2 } else { 0 });
        match decoded & 0xF000 {
            0x8000 | 0xA000 => {
                self.vrc_prg[((decoded >> 13) & 1) as usize] = value;
                self.sync(cart);
            }
            0x9000 => {
                if (decoded & 3) == 0 {
                    self.vrc_mirroring = value;
                } else if (decoded & 3) == 2 {
                    self.vrc_misc = value;
                }
                self.sync(cart);
            }
            0xF000 => match decoded & 3 {
                0 => self.vrc_irq_latch = (self.vrc_irq_latch & 0xF0) | (value & 0x0F),
                1 => self.vrc_irq_latch = (self.vrc_irq_latch & 0x0F) | (value << 4),
                2 => {
                    self.vrc_irq_mode = value;
                    if (self.vrc_irq_mode & 0x02) != 0 {
                        self.vrc_irq_count = self.vrc_irq_latch;
                        self.vrc_irq_cycles = 341;
                    }
                    self.core.irq_asserted = false;
                }
                _ => {
                    self.vrc_irq_mode =
                        (self.vrc_irq_mode & !0x02) | ((self.vrc_irq_mode << 1) & 0x02);
                    self.core.irq_asserted = false;
                }
            },
            _ => {
                let index = (((decoded - 0xB000) >> 11) | ((decoded >> 1) & 1)) as usize;
                if (decoded & 1) != 0 {
                    self.vrc_chr[index] = (self.vrc_chr[index] & 0x0F) | (u16::from(value) << 4);
                } else {
                    self.vrc_chr[index] = (self.vrc_chr[index] & !0x0F) | u16::from(value & 0x0F);
                }
                self.sync(cart);
            }
        }
    }

    fn vrc_prg_bank(&self, slot: u8) -> i32 {
        let mut bank = i32::from(slot & 3);
        if (bank & 1) == 0 && (self.vrc_misc & 2) != 0 {
            bank ^= 2;
        }
        if (bank & 2) != 0 {
            0xFE | (bank & 1)
        } else {
            i32::from(self.vrc_prg[(bank & 1) as usize])
        }
    }

    fn vrc_chr_bank(&self, slot: u8) -> i32 {
        i32::from(self.vrc_chr[usize::from(slot & 7)])
    }

    fn vrc_sync_prg(&mut self, and: i32, or: i32) {
        for slot in 0..4u8 {
            let index = usize::from(slot);
            let bank = (self.vrc_prg_bank(slot) & and) | or;
            self.set_prg8(index, bank);
        }
    }

    fn vrc_sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            let index = usize::from(slot);
            let bank = (self.vrc_chr_bank(slot) & and) | or;
            self.set_chr_chip(index, bank);
        }
    }

    fn vrc_mirroring_value(&self) -> Mirroring {
        if (self.vrc_mirroring & 2) != 0 {
            if (self.vrc_mirroring & 1) != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            }
        } else if (self.vrc_mirroring & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    fn vrc_tick(&mut self) {
        if (self.vrc_irq_mode & 0x02) == 0 {
            return;
        }
        if (self.vrc_irq_mode & 0x04) == 0 {
            self.vrc_irq_cycles -= 3;
            if self.vrc_irq_cycles > 0 {
                return;
            }
            self.vrc_irq_cycles += 341;
        }
        self.vrc_irq_count = self.vrc_irq_count.wrapping_add(1);
        if self.vrc_irq_count == 0 {
            self.vrc_irq_count = self.vrc_irq_latch;
            self.core.irq_asserted = true;
        }
    }

    // ---- MMC1 personality ----

    fn mmc1_prg_bank(&self, slot: u8) -> i32 {
        let reg = self.mmc1;
        let bank = i32::from(slot & 1);
        let mut result = if (reg[0] & 0x08) != 0 {
            if (reg[0] & 0x04) != 0 {
                i32::from(reg[3]) | (bank * 0xF)
            } else {
                i32::from(reg[3]) & (bank * 0xF)
            }
        } else {
            i32::from(reg[3]) & !1 | bank
        };
        result &= 0x0F;
        result
    }

    fn mmc1_chr_bank(&self, slot: u8) -> i32 {
        let reg = self.mmc1;
        if (reg[0] & 0x10) != 0 {
            i32::from(reg[1 + usize::from(slot & 1)])
        } else {
            i32::from(reg[1]) & !1 | i32::from(slot & 1)
        }
    }

    fn mmc1_sync_prg(&mut self, and: i32, or: i32) {
        self.set_prg16(0, (self.mmc1_prg_bank(0) & and) | or);
        self.set_prg16(2, (self.mmc1_prg_bank(1) & and) | or);
    }

    fn mmc1_sync_chr(&mut self, and: i32, or: i32) {
        self.set_chr4(0, (self.mmc1_chr_bank(0) & and) | or);
        self.set_chr4(4, (self.mmc1_chr_bank(1) & and) | or);
    }

    fn mmc1_mirroring(&self) -> Mirroring {
        let reg0 = self.mmc1[0];
        if (reg0 & 2) != 0 {
            if (reg0 & 1) != 0 {
                Mirroring::Horizontal
            } else {
                Mirroring::Vertical
            }
        } else if (reg0 & 1) != 0 {
            Mirroring::SingleHigh
        } else {
            Mirroring::SingleLow
        }
    }

    fn mmc1_write(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (value & 0x80) != 0 {
            self.mmc1[0] |= 0x0C;
            self.mmc1_shift = 0;
            self.mmc1_bits = 0;
            self.sync(cart);
        } else if self.mmc1_filter == 0 {
            self.mmc1_shift |= (value & 1) << self.mmc1_bits;
            self.mmc1_bits += 1;
            if self.mmc1_bits == 5 {
                self.mmc1[(addr >> 13 & 3) as usize] = self.mmc1_shift;
                self.mmc1_shift = 0;
                self.mmc1_bits = 0;
                self.sync(cart);
            }
        }
        self.mmc1_filter = 2;
    }

    // ------------------------------------------------------------------
    // Bus decode
    // ------------------------------------------------------------------

    fn read_exp(&self, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.pad_read {
            self.pad
        } else {
            ctx.open_bus
        }
    }

    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr == 0x4025 {
            // `writeFDSMirroring`: `MMC3_writeReg(0xA000, V >> 3 & 1)`.
            self.core.a000b = (value >> 3) & 1;
            self.sync(cart);
        } else if (0x5000..0x6000).contains(&addr) {
            self.exp[usize::from(addr & 3)] = value;
            // `applyMode` re-configures the VRC4 address decode from
            // `reg[2] & 0x05`.
            if (self.exp[2] & 0x05) != 0 {
                self.vrc_a0 = 0x05;
                self.vrc_a1 = 0x0A;
            } else {
                self.vrc_a0 = 0x02;
                self.vrc_a1 = 0x04;
            }
            self.sync(cart);
        }
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let reg = self.exp;
        if (reg[0] & 0x02) == 0 {
            if addr < 0xC000 {
                self.core.write_cmd(addr, value);
                self.sync(cart);
            } else {
                self.core.write_irq(addr, value);
            }
        } else if (reg[0] & 0x01) != 0 {
            let mut target = addr;
            if (addr & 0x800) != 0 {
                target = (addr & !0xF) | ((addr >> 1) & 0x5) | ((addr << 1) & 0xA);
            }
            self.vrc_write_reg(cart, target, value);
        } else {
            self.mmc1_write(cart, addr, value);
        }
    }
}

impl Mapper for Mapper351 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.reset_regs();
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.exp = [0; 4];
        self.pad = 0;
        self.pad_read = true;
        self.mmc1 = [0; 4];
        self.mmc1_bits = 0;
        self.mmc1_shift = 0;
        self.mmc1_filter = 0;
        self.vrc_prg = [0; 2];
        self.vrc_chr = [0; 8];
        self.vrc_mirroring = 0;
        self.vrc_misc = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        // `351.c`'s reset calls `applyMode(1)` with `reg[0] = 0`, which selects
        // the MMC3 core: only that core's state is cleared.
        self.exp = [0; 4];
        self.pad = self.pad.wrapping_add(1);
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.core.reset_regs();
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx);
        }
        if addr < 0x8000 {
            // The board has no WRAM chip: `$6000-$7FFF` floats.
            return ctx.open_bus;
        }
        self.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx);
        }
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        self.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.write_exp(cart, addr, value);
        } else if addr >= 0x8000 {
            self.write_rom(cart, addr, value);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, val);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.mmc1_filter > 0 {
            self.mmc1_filter -= 1;
        }
        if (self.exp[0] & 0x02) != 0 && (self.exp[0] & 0x01) != 0 {
            self.vrc_tick();
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &self.chr_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut self.chr_ram, addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            self.core.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_bytes(&self.exp);
        w.write_u8(self.pad);
        w.write_bool(self.pad_read);
        w.write_sized_bytes(&self.chr_ram);
        w.write_bytes(&self.mmc1);
        w.write_u8(self.mmc1_bits);
        w.write_u8(self.mmc1_shift);
        w.write_u8(self.mmc1_filter);
        w.write_bytes(&self.vrc_prg);
        for bank in self.vrc_chr {
            w.write_u16(bank);
        }
        w.write_u8(self.vrc_mirroring);
        w.write_u8(self.vrc_misc);
        w.write_u16(self.vrc_a0);
        w.write_u16(self.vrc_a1);
        w.write_u8(self.vrc_irq_latch);
        w.write_u8(self.vrc_irq_mode);
        w.write_u8(self.vrc_irq_count);
        w.write_i16(self.vrc_irq_cycles);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        r.read_into(&mut self.exp)?;
        self.pad = r.read_u8()?;
        self.pad_read = r.read_bool()?;
        let chr_ram = r.read_sized_bytes()?.to_vec();
        if !self.chr_ram.is_empty() {
            self.chr_ram = chr_ram;
        }
        r.read_into(&mut self.mmc1)?;
        self.mmc1_bits = r.read_u8()?;
        self.mmc1_shift = r.read_u8()?;
        self.mmc1_filter = r.read_u8()?;
        r.read_into(&mut self.vrc_prg)?;
        for bank in &mut self.vrc_chr {
            *bank = r.read_u16()?;
        }
        self.vrc_mirroring = r.read_u8()?;
        self.vrc_misc = r.read_u8()?;
        self.vrc_a0 = r.read_u16()?;
        self.vrc_a1 = r.read_u16()?;
        self.vrc_irq_latch = r.read_u8()?;
        self.vrc_irq_mode = r.read_u8()?;
        self.vrc_irq_count = r.read_u8()?;
        self.vrc_irq_cycles = r.read_i16()?;
        self.sync(cart);
        Ok(())
    }
}
