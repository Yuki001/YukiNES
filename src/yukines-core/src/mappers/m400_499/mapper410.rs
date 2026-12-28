//! Mapper 410 — JY-302 (`boards/410.c`).
//!
//! Legacy `GenMMC3_*` board with four rotating outer registers behind
//! `$6000-$7FFF` (`EXPREGS[0..4]`, `EXPREGS[4]` being the index): `EXPREGS[0]`
//! supplies the low CHR bank bits, `EXPREGS[1]` the PRG OR mask, `EXPREGS[2]`
//! the CHR bank mask (`bits 0-2`), the upper CHR bits (`bits 4-7`) and the
//! CHR-RAM switch (bit 6), and `EXPREGS[3]` the PRG mask.
//!
//! Power-up installs `EXPREGS[2] = 0x0F` *after* the first window fix-up, so
//! the CHR windows keep the 1 KiB mask until the next `sync`.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 410.
pub struct Mapper410 {
    mmc3: Nes2Mmc3Core,
    /// `EXPREGS[0]`: CHR bank bits 0-7.
    exp0: u8,
    /// `EXPREGS[1]`: PRG OR mask.
    exp1: u8,
    /// `EXPREGS[2]`: CHR mask/upper bits and the CHR-RAM switch (bit 6).
    exp2: u8,
    /// `EXPREGS[3]`: PRG bank mask (`^ 0x3F`).
    exp3: u8,
    /// `EXPREGS[4]`: rotating register index.
    exp4: u8,
    /// Board-private 8 KiB CHR RAM (`setchr8r(0x10, 0)`).
    chr_ram: Vec<u8>,
    /// Page mask for `chr_ram`.
    chr_ram_mask: i32,
    /// The 8 KiB WRAM chip `GenMMC3_Init` installs; `$6000` writes go to the
    /// outer registers instead, so reads through it always return 0.
    wram: Vec<u8>,
}

impl Mapper410 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper410 {
        let chr_ram = vec![0u8; 8192];
        let chr_ram_mask = (chr_ram.len() / 1024) as i32 - 1;
        let mut board = Mapper410 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            exp0: 0,
            exp1: 0,
            exp2: 0,
            exp3: 0,
            exp4: 0,
            chr_ram,
            chr_ram_mask,
            wram: vec![0u8; 8192],
        };
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        self.exp1 = 0;
        self.exp2 = 0;
        self.exp3 = 0;
        self.exp4 = 0;
        self.mmc3.reset_regs();
        self.sync(cart);
        // `M410Power` installs `EXPREGS[2] = 0x0F` *after* the MMC3 power
        // sequence, so the CHR windows keep the 1 KiB mask until the next fix.
        self.exp2 = 0x0F;
    }

    /// `MMC3RegReset` plus the `X6502_Reset` IRQ-latch clear. `$A000`/`$A001`
    /// survive a reset.
    fn reset_regs(&mut self) {
        let a000b = self.mmc3.a000b;
        let a001b = self.mmc3.a001b;
        self.mmc3.reset_regs();
        self.mmc3.a000b = a000b;
        self.mmc3.a001b = a001b;
    }

    /// `setchr8r(0x10, 0)`: all eight CHR windows point at CHR RAM page 0.
    fn sc8r(&mut self) {
        if self.chr_ram.is_empty() {
            return;
        }
        for (offset, slot) in self.mmc3.chr1k.iter_mut().enumerate() {
            *slot = ChrSrc::Ram(offset as i32 & self.chr_ram_mask);
        }
    }

    /// `410.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp2 = self.exp2;
        if (exp2 & 0x40) == 0 {
            for slot in 0..8u8 {
                let mut value = self.mmc3.chr_bank(slot);
                value &= (1 << ((exp2 & 7) + 1)) - 1;
                value |= i32::from(self.exp0) | ((i32::from(exp2) & 0xF0) << 4);
                self.mmc3.chr1k[usize::from(slot)] = ChrSrc::Chip(value);
            }
        } else {
            self.sc8r();
        }
        let prg_and = i32::from(self.exp3 & 0x3F) ^ 0x3F;
        let prg_or = i32::from(self.exp1) | ((i32::from(exp2) & 0x40) << 2);
        for slot in 0..4u8 {
            let bank = (self.mmc3.prg_bank(slot) & prg_and) | prg_or;
            self.mmc3.prg8[usize::from(slot)] = bank;
        }
        self.mmc3.sync_mirror(cart);
    }

    fn read_low(&self, addr: u16) -> u8 {
        if self.wram.is_empty() {
            return 0;
        }
        let index = usize::from(addr & 0x1FFF) % self.wram.len();
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn write_low(&mut self, cart: &mut CartData, value: u8) {
        match self.exp4 & 3 {
            0 => self.exp0 = value,
            1 => self.exp1 = value,
            2 => self.exp2 = value,
            _ => self.exp3 = value,
        }
        self.exp4 = (self.exp4 + 1) & 3;
        self.sync(cart);
    }

    /// `$8000-$FFFF` write (`MMC3_writeReg` of `boards/mmc3.c`).
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let mask = self.mmc3.chr_update_mask(addr, value);
        let previous = self.mmc3.chr1k;
        if self.mmc3.write_reg(addr, value) {
            self.sync(cart);
            for (slot, page) in previous.into_iter().enumerate() {
                if mask & (1 << slot) == 0 {
                    self.mmc3.chr1k[slot] = page;
                }
            }
        }
    }
}

impl Mapper for Mapper410 {
    crate::mappers::private_ram!(aux_chr_ram);

    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.mmc3.irq_asserted = false;
        self.exp0 = 0;
        self.exp1 = 0;
        self.exp2 = 0x0F;
        self.exp3 = 0;
        self.exp4 = 0;
        self.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(addr);
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(addr);
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.write_low(cart, value);
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.mmc3.read_chr(cart, &self.chr_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.mmc3.write_chr(cart, &mut self.chr_ram, addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if !ctx.rendered_hblank() {
            return;
        }
        self.mmc3.clock_irq_counter();
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save(w);
        w.write_u8(self.exp0);
        w.write_u8(self.exp1);
        w.write_u8(self.exp2);
        w.write_u8(self.exp3);
        w.write_u8(self.exp4);
        w.write_sized_bytes(&self.chr_ram);
        w.write_i32(self.chr_ram_mask);
        w.write_sized_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        self.exp0 = r.read_u8()?;
        self.exp1 = r.read_u8()?;
        self.exp2 = r.read_u8()?;
        self.exp3 = r.read_u8()?;
        self.exp4 = r.read_u8()?;
        let chr_ram = r.read_sized_bytes()?.to_vec();
        if !self.chr_ram.is_empty() {
            self.chr_ram = chr_ram;
        }
        self.chr_ram_mask = r.read_i32()?;
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        Ok(())
    }
}
