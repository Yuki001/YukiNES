//! Mapper 394 (`HSK007`) — a dual-mode board that runs either a legacy MMC3
//! (`AX5202P`) or the J.Y. ASIC, selected by `$5001` bit 4.
//!
//! 's `Mapper394` half
//! (GPL-2.0+). Both register files are live: the board starts in MMC3 mode,
//! writing `$5001` with bit 4 set calls `JYASIC_power` and permanently replaces
//! the HSK007 register handler with the J.Y. ALU/DIP port, so the board can
//! never switch back. Clearing the bit before the first J.Y. power-up returns
//! to a freshly reset MMC3.
//!
//! The two outer registers supply the fixed OR masks: `reg[1]` bits 3-6 and
//! `reg[3]` bit 4 for PRG, `reg[1]`/`reg[3]` for CHR (the exact packing differs
//! between the normal and submapper-1 layouts).

use crate::error::EmuResult;
use crate::mappers::common::jy_core::{JyCore, JyKind, W2Mmc3Core};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 394 — HSK007 dual-mode board.
pub struct MapperW2Hsk007 {
    jy: JyCore,
    mmc3: W2Mmc3Core,
    reg: [u8; 4],
    submapper: u8,
    jy_mode: bool,
    prg8: [u32; 4],
    chr1k: [u32; 8],
    mmc3_scanline: i32,
}

impl MapperW2Hsk007 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> MapperW2Hsk007 {
        let mut board = MapperW2Hsk007 {
            jy: JyCore::new(JyKind::M394, cart),
            mmc3: W2Mmc3Core::new(),
            reg: [0x00, 0x0F, 0x00, 0x90],
            submapper: cart.submapper,
            jy_mode: false,
            prg8: [0; 4],
            chr1k: [0; 8],
            mmc3_scanline: -2,
        };
        board.mmc3_fix(cart);
        board
    }

    fn prg_or(&self) -> i32 {
        (i32::from(self.reg[3]) << 1 & 0x010) | (i32::from(self.reg[1]) << 5 & 0x060)
    }

    /// `sync394`'s fixed OR mask.
    fn jy_chr_or(&self) -> i32 {
        (i32::from(self.reg[3]) << 1 & 0x080)
            | (i32::from(self.reg[1]) << 6 & 0x100)
            | (i32::from(self.reg[1]) << 8 & 0x200)
    }

    fn chr_or(&self) -> i32 {
        if self.submapper == 1 {
            (i32::from(self.reg[3]) << 1 & 0x080)
                | (i32::from(self.reg[1]) << 8 & 0x200)
                | (i32::from(self.reg[1]) << 6 & 0x100)
        } else {
            (i32::from(self.reg[3]) << 1 & 0x080) | (i32::from(self.reg[1]) << 8 & 0x300)
        }
    }

    /// `Mapper394_PWrap`.
    fn pwrap(&mut self, cart: &CartData, addr: u16, value: u8) {
        let prg_and = if self.reg[3] & 0x10 != 0 { 0x1F } else { 0x0F };
        let prg_or = self.prg_or();
        if self.reg[1] & 0x08 != 0 {
            let bank = i32::from(value) & prg_and | prg_or & !prg_and;
            let banks = i32::max(1, cart.prg_bank_count(8192) as i32);
            let slot = usize::from((addr - 0x8000) >> 13);
            self.prg8[slot.min(3)] = bank.rem_euclid(banks) as u32;
        } else if addr == 0x8000 {
            let bank = (prg_or | (i32::from(self.reg[3]) << 1 & 0x0F)) >> 2;
            let banks = i32::max(1, cart.prg_bank_count(8192) as i32);
            let first = bank.rem_euclid(i32::max(1, cart.prg_bank_count(32768) as i32)) * 4;
            for (index, slot) in self.prg8.iter_mut().enumerate() {
                *slot = ((first + index as i32) % banks) as u32;
            }
        }
    }

    /// `Mapper394_CWrap`.
    fn cwrap(&mut self, cart: &CartData, addr: u16, value: u8) {
        let chr_and = if self.reg[3] & 0x80 != 0 { 0xFF } else { 0x7F };
        let chr_or = self.chr_or();
        let bank = (i32::from(value) & chr_and) | (chr_or & !chr_and);
        let banks = i32::max(1, cart.chr_bank_count(1024) as i32);
        let slot = usize::from(addr >> 10).min(7);
        self.chr1k[slot] = bank.rem_euclid(banks) as u32;
    }

    /// `FixMMC3PRG(MMC3_cmd)`.
    fn mmc3_fix_prg(&mut self, cart: &CartData) {
        let cmd = self.mmc3.cmd;
        if cmd & 0x40 != 0 {
            let reg6 = self.mmc3.reg[6];
            self.pwrap(cart, 0xC000, reg6);
            self.pwrap(cart, 0x8000, 0xFE);
        } else {
            let reg6 = self.mmc3.reg[6];
            self.pwrap(cart, 0x8000, reg6);
            self.pwrap(cart, 0xC000, 0xFE);
        }
        let reg7 = self.mmc3.reg[7];
        self.pwrap(cart, 0xA000, reg7);
        self.pwrap(cart, 0xE000, 0xFF);
    }

    /// `FixMMC3CHR(MMC3_cmd)`.
    fn mmc3_fix_chr(&mut self, cart: &CartData) {
        let cbase = u16::from(self.mmc3.cmd & 0x80) << 5;
        let banks = [
            self.mmc3.reg[0] & !1,
            self.mmc3.reg[0] | 1,
            self.mmc3.reg[1] & !1,
            self.mmc3.reg[1] | 1,
            self.mmc3.reg[2],
            self.mmc3.reg[3],
            self.mmc3.reg[4],
            self.mmc3.reg[5],
        ];
        for (index, bank) in banks.iter().enumerate() {
            let addr = cbase ^ ((index as u16) << 10);
            self.cwrap(cart, addr, *bank);
        }
    }

    fn mmc3_fix(&mut self, cart: &mut CartData) {
        self.mmc3_fix_prg(cart);
        self.mmc3_fix_chr(cart);
        let mirroring = if self.mmc3.mirroring & 1 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
        cart.mirroring = mirroring;
    }

    fn jy_sync(&mut self, cart: &mut CartData) {
        let prg_or = self.prg_or();
        let chr_or = self.jy_chr_or();
        self.jy.sync_windows(cart, 0x1F, prg_or, 0xFF, chr_or);
    }

    fn jy_power(&mut self, cart: &mut CartData) {
        self.jy.power(cart);
        self.jy_mode = true;
        self.jy_sync(cart);
    }

    fn prg_read(&self, cart: &CartData, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        let page = self.prg8[usize::from((addr >> 13) - 4)] as usize;
        cart.prg
            .get(page * 8192 + usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn mmc3_scanline_tick(&mut self, ctx: &PpuBusCtx) -> bool {
        if ctx.scanline != self.mmc3_scanline {
            self.mmc3_scanline = ctx.scanline;
            ctx.scanline >= 0 && ctx.scanline < 240
        } else {
            false
        }
    }

    fn jy_write(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr {
            0x8000..=0x87FF => {
                self.jy.prg[usize::from(addr & 3)] = value;
                self.jy_sync(cart);
            }
            0x9000..=0x97FF => {
                let index = usize::from(addr & 7);
                self.jy.chr[index] = (self.jy.chr[index] & 0xFF00) | u16::from(value);
                self.jy_sync(cart);
            }
            0xA000..=0xA7FF => {
                let index = usize::from(addr & 7);
                self.jy.chr[index] = (self.jy.chr[index] & 0x00FF) | (u16::from(value) << 8);
                self.jy_sync(cart);
            }
            0xB000..=0xB7FF => {
                let index = usize::from(addr & 3);
                if addr & 4 == 0 {
                    self.jy.nt[index] = (self.jy.nt[index] & 0xFF00) | u16::from(value);
                } else {
                    self.jy.nt[index] = (self.jy.nt[index] & 0x00FF) | (u16::from(value) << 8);
                }
                self.jy_sync(cart);
            }
            0xC000..=0xCFFF => self.jy.write_irq(addr, value),
            0xD000..=0xD7FF => {
                let index = usize::from(addr & 3);
                self.jy.mode[index] = value;
                self.jy_sync(cart);
            }
            _ => {}
        }
    }

    fn jy_nt_read(&self, cart: &CartData, addr: u16) -> u8 {
        let page = usize::from((addr >> 10) & 3);
        let offset = usize::from(addr & 0x3FF);
        if self.jy.nt_rom[page] {
            let bank = self.jy.nt_rom_bank[page] as usize;
            return cart.chr.get(bank * 1024 + offset).copied().unwrap_or(0);
        }
        let index = self.jy.nt_page(page) * 0x400 + offset;
        self.jy.nt_ram.get(index).copied().unwrap_or(0)
    }
}

impl Mapper for MapperW2Hsk007 {
    fn irq_line(&self) -> bool {
        self.jy.asserted || self.mmc3.asserted
    }

    fn clear_irq_line(&mut self) {
        self.jy.asserted = false;
        self.mmc3.asserted = false;
    }

    fn wants_cpu_tick(&self) -> bool {
        !self.jy_mode || self.jy.irq_control & 0x03 == 0x00
    }

    fn handles_nametables(&self) -> bool {
        self.jy_mode
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn set_dip_switch(&mut self, _cart: &mut CartData, value: u8) -> bool {
        if !self.jy_mode {
            return false;
        }
        self.jy.dip = value;
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = [0x00, 0x0F, 0x00, 0x90];
        self.jy_mode = false;
        self.mmc3.reset();
        self.mmc3_scanline = -2;
        self.mmc3_fix(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        // `info->Reset = Mapper394_power`: both power and reset re-enter MMC3
        // mode with the default register file.
        self.power_on(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if self.jy_mode {
            return self.jy.read_prg(cart, addr);
        }
        self.prg_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if self.jy_mode {
            return self.jy.read_prg(cart, addr);
        }
        self.prg_read(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if self.jy_mode {
            self.jy_write(cart, addr, value);
            return;
        }
        match addr {
            0x8000..=0xBFFF => {
                self.mmc3.write(addr, value);
                self.mmc3_fix(cart);
            }
            0xC000..=0xFFFF => self.mmc3.write(addr, value),
            _ => {
                let _ = ctx;
            }
        }
    }

    fn cpu_write_clock(&mut self) {
        if self.jy_mode && self.jy.irq_control & 0x03 == 0x03 {
            self.jy.clock_irq();
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.jy_mode {
            self.jy.clock_irq();
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.jy_mode {
            self.jy.read_alu_dip(addr, ctx.open_bus)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !(0x5000..=0x5FFF).contains(&addr) {
            return;
        }
        if self.jy_mode {
            // `JYASIC_power` replaced the HSK007 register handler with the
            // J.Y. ALU/DIP port, so the board can no longer switch back.
            self.jy.write_alu(addr, value);
            return;
        }
        let index = usize::from(addr & 3);
        let old_mode = self.reg[1];
        self.reg[index] = value;
        if index == 1 {
            if old_mode & 0x10 == 0 && value & 0x10 != 0 {
                self.jy_power(cart);
            } else if old_mode & 0x10 != 0 && value & 0x10 == 0 {
                self.jy_mode = false;
                self.mmc3.reset();
                self.mmc3_fix(cart);
            }
        } else if self.jy_mode {
            self.jy_sync(cart);
        } else {
            self.mmc3_fix(cart);
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if self.jy_mode {
            return self.jy.read_low(cart, addr);
        }
        0
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.jy_mode {
            self.jy.write_low(cart, addr, value);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        if self.jy_mode {
            return self.jy.read_chr(cart, addr);
        }
        let _ = ctx;
        let addr = addr & 0x1FFF;
        let page = self.chr1k[usize::from(addr >> 10)] as usize;
        cart.chr
            .get(page * 1024 + usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if self.jy_mode {
            if !self.jy.chr_writable || !cart.chr_is_ram || cart.chr.is_empty() {
                return;
            }
            let addr = addr & 0x1FFF;
            let page = self.jy.chr1k[usize::from(addr >> 10)] as usize;
            let index = page * 1024 + usize::from(addr & 0x3FF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
            return;
        }
        if !cart.chr_is_ram || cart.chr.is_empty() {
            return;
        }
        let addr = addr & 0x1FFF;
        let page = self.chr1k[usize::from(addr >> 10)] as usize;
        let index = page * 1024 + usize::from(addr & 0x3FF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn ppu_clock(&mut self, cart: &mut CartData, addr_bus: u16, ctx: &PpuBusCtx) {
        // The J.Y. hook stays installed in MMC3 mode (its state makes it inert).
        self.jy.ppu_clock(cart, addr_bus, ctx);
        if self.mmc3_scanline_tick(ctx) {
            self.mmc3.clock();
        }
    }

    fn read_nt(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.jy_nt_read(cart, addr)
    }

    fn peek_nt(&self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.jy_nt_read(cart, addr)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        if !self.jy_mode {
            return;
        }
        let page = usize::from((addr >> 10) & 3);
        if self.jy.nt_rom[page] {
            return;
        }
        let index = self.jy.nt_page(page) * 0x400 + usize::from(addr & 0x3FF);
        if let Some(slot) = self.jy.nt_ram.get_mut(index) {
            *slot = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.jy.save(w);
        self.mmc3.save(w);
        w.write_bytes(&self.reg);
        w.write_bool(self.jy_mode);
        w.write_i32(self.mmc3_scanline);
        w.write_sized_bytes(&self.jy.nt_ram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.jy.load(r)?;
        self.mmc3.load(r)?;
        r.read_into(&mut self.reg)?;
        self.jy_mode = r.read_bool()?;
        self.mmc3_scanline = r.read_i32()?;
        self.jy.nt_ram = r.read_sized_bytes()?.to_vec();
        if self.jy_mode {
            self.jy_sync(cart);
        } else {
            self.mmc3_fix(cart);
        }
        Ok(())
    }
}
