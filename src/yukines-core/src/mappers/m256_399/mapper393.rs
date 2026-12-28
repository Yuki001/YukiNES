//! Mapper 393 — 820720C (`boards/393.c`).
//!
//! Legacy `GenMMC3_*` board with one outer register at `$6000-$7FFF` whose low
//! byte becomes `EXPREGS[0]`: it supplies the upper PRG/CHR bank bits and the
//! mode (`bits 4-5`: 8 KiB MMC3 windows / 32 KiB fixed / 16 KiB fixed). Bit 3
//! replaces the CHR windows with the board's 8 KiB CHR RAM, and every
//! `$8000-$FFFF` write also latches its data byte into `EXPREGS[1]`.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 393.
pub struct Mapper393 {
    mmc3: Nes2Mmc3Core,
    /// `EXPREGS[0]`: outer PRG/CHR bank bits and the window mode.
    exp0: u8,
    /// `EXPREGS[1]`: data byte of the last `$8000-$FFFF` write (16 KiB mode).
    exp1: u8,
    /// Board-private 8 KiB CHR RAM (`setchr8r(0x10, 0)`).
    chr_ram: Vec<u8>,
    /// Page mask for `chr_ram`.
    chr_ram_mask: i32,
    /// The 8 KiB WRAM chip `GenMMC3_Init` installs; `$6000` writes go to
    /// `EXPREGS[0]` instead, so reads through it always return 0.
    wram: Vec<u8>,
}

impl Mapper393 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper393 {
        let chr_ram = vec![0u8; 8192];
        let chr_ram_mask = (chr_ram.len() / 1024) as i32 - 1;
        let mut board = Mapper393 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            exp0: 0,
            exp1: 0,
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
        self.mmc3.reset_regs();
        self.sync(cart);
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

    /// `393.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp0 = i32::from(self.exp0);
        if (self.exp0 & 8) != 0 {
            self.sc8r();
        } else {
            for slot in 0..8u8 {
                let bank = (self.mmc3.chr_bank(slot) & 0xFF) | (exp0 << 8);
                self.mmc3.chr1k[usize::from(slot)] = ChrSrc::Chip(bank);
            }
        }
        match (self.exp0 >> 4) & 3 {
            0 | 1 => {
                for slot in 0..4u8 {
                    let bank = (self.mmc3.prg_bank(slot) & 0x0F) | (exp0 << 4);
                    self.mmc3.prg8[usize::from(slot)] = bank;
                }
            }
            2 => {
                let bank = ((self.mmc3.prg_bank(0) >> 2) & 3) | (exp0 << 2);
                self.mmc3.set_prg32(bank);
            }
            _ => {
                let value = exp0 << 3;
                self.mmc3
                    .set_prg16(0x8000, value | i32::from(self.exp1 & 7));
                self.mmc3.set_prg16(0xC000, value | 7);
            }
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

    fn write_low(&mut self, cart: &mut CartData, addr: u16) {
        self.exp0 = (addr & 0xFF) as u8;
        self.sync(cart);
    }

    /// `$8000-$FFFF` write: `A13` selects the IRQ register file, and every
    /// write latches its data byte into `EXPREGS[1]`.
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 0xE000 {
            0x8000 | 0xA000 => self.mmc3.write_cmd(addr, value),
            _ => self.mmc3.write_irq(addr, value),
        }
        self.exp1 = value;
        self.sync(cart);
    }
}

impl Mapper for Mapper393 {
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
            self.write_low(cart, addr);
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr);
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
