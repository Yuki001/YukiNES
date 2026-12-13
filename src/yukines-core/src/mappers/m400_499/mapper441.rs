//! Mapper 441 — 850335C (`boards/441.c`).
//!
//! Legacy `GenMMC3_*` board with one outer register behind `$6000-$7FFF`
//! (bit 7 locks it): it supplies the upper PRG/CHR bank bits, splits every
//! 16 KiB PRG window into two 8 KiB halves (bit 2), and — on submapper 1 — takes
//! its bit 2 from the write address instead of the data byte. Every write to
//! the window is also stored in the board WRAM chip.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 441.
pub struct Mapper441 {
    mmc3: Nes2Mmc3Core,
    /// Cartridge submapper; 1 takes the outer bit 2 from `A2`.
    submapper: u8,
    /// `EXPREGS[0]`: PRG/CHR bank bits, the 8 KiB split mode and the lock bit.
    exp0: u8,
    /// Board WRAM chip (8 KiB).
    wram: Vec<u8>,
}

impl Mapper441 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper441 {
        let mut board = Mapper441 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            submapper: cart.submapper,
            exp0: 0,
            wram: vec![0u8; 8192],
        };
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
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

    /// `441.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp0 = self.exp0;
        let prg_and = if (exp0 & 0x08) != 0 { 0x0F } else { 0x1F };
        let prg_or = (i32::from(exp0) << 4) & 0x30;
        for slot in 0..4u8 {
            let addr = 0x8000u16 | (u16::from(slot) << 13);
            let value = self.mmc3.prg_bank(slot);
            if (exp0 & 0x04) != 0 {
                if (addr & 0x4000) == 0 {
                    self.mmc3
                        .set_prg8(addr, (!2 & value & prg_and) | (prg_or & !prg_and));
                    self.mmc3
                        .set_prg8(addr | 0x4000, 2 | (value & prg_and) | (prg_or & !prg_and));
                }
            } else {
                self.mmc3.prg8[usize::from(slot)] = (value & prg_and) | (prg_or & !prg_and);
            }
        }
        let chr_and = if (exp0 & 0x40) != 0 { 0x7F } else { 0xFF };
        let chr_or = (i32::from(exp0) << 3) & 0x180;
        for slot in 0..8u8 {
            let bank = (self.mmc3.chr_bank(slot) & chr_and) | (chr_or & !chr_and);
            self.mmc3.chr1k[usize::from(slot)] = ChrSrc::Chip(bank);
        }
        self.mmc3.sync_mirror(cart);
    }

    fn wram_read(&self, addr: u16) -> u8 {
        if self.wram.is_empty() {
            return 0;
        }
        let index = usize::from(addr & 0x1FFF) % self.wram.len();
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn wram_write(&mut self, addr: u16, value: u8) {
        if self.wram.is_empty() {
            return;
        }
        let index = usize::from(addr & 0x1FFF) % self.wram.len();
        if let Some(cell) = self.wram.get_mut(index) {
            *cell = value;
        }
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (self.exp0 & 0x80) == 0 {
            self.exp0 = if self.submapper == 1 {
                (value & !4) | ((addr & 4) as u8)
            } else {
                value
            };
            self.sync(cart);
        }
        self.wram_write(addr, value);
    }

    /// `$8000-$FFFF` write (`MMC3_writeReg` of `boards/mmc3.c`).
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr < 0xC000 {
            self.mmc3.write_cmd(addr, value);
            self.sync(cart);
        } else {
            self.mmc3.write_irq(addr, value);
        }
    }
}

impl Mapper for Mapper441 {
    crate::mappers::private_ram!(wram);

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
            return self.wram_read(addr);
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.wram_read(addr);
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.write_low(cart, addr, value);
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.wram_read(addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.mmc3.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.mmc3.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if !ctx.rendered_hblank() {
            return;
        }
        self.mmc3.clock_irq_counter();
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save(w);
        w.write_u8(self.submapper);
        w.write_u8(self.exp0);
        w.write_sized_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        self.submapper = r.read_u8()?;
        self.exp0 = r.read_u8()?;
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        Ok(())
    }
}
