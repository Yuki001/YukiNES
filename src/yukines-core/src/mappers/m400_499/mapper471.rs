//! Mapper 471 — Impact Soft IM1 (`471.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. `$8000-$FFFF` writes latch the low
//! address byte into `reg[0]`, which is simultaneously the 32 KiB PRG bank and
//! the 8 KiB CHR bank; the board raises its IRQ from the pseudo-scanline hook
//! that runs once per line in horizontal blanking, and any `$8000`-window
//! write acknowledges it.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{
    code_from_mirroring, ChrPage, PageTable, PrgPage, HBLANK_DOT,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 471.
pub struct Mapper471 {
    pages: PageTable,
    /// `reg[0]`: 32 KiB PRG bank and 8 KiB CHR bank.
    reg: u8,
    /// Latched IRQ line (`pseudoScanline` sets it once per line).
    irq: bool,
}

impl Mapper471 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper471 {
        let mut board = Mapper471 {
            pages: PageTable::new(cart),
            reg: 0,
            irq: false,
        };
        board.power_on(cart);
        board
    }

    /// Clears the register and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.reg = 0;
        self.irq = false;
    }

    /// `Mapper471_Init` / `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg32(0x8000, i32::from(self.reg));
        self.pages.set_chr8(i32::from(self.reg));
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper471 {
    fn irq_line(&self) -> bool {
        self.irq
    }

    // `$6000-$7FFF` is open bus.
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.clear_state();
        self.pages.mirror = cart.mirroring;
        self.pages.mirror_code = code_from_mirroring(cart.mirroring);
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.sync(cart);
    }

    // `471.c` registers no `info->Reset`: every register survives.
    fn reset(&mut self, _cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _val: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.irq = false;
        self.reg = (addr & 0xFF) as u8;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, val);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        // `pseudoScanline`. The late dot keeps the 6502 `/RESET` dummy cycles
        // (which clock the first few dots of line 0) from firing a spurious
        // IRQ.
        if ctx.dot != HBLANK_DOT {
            return;
        }
        self.irq = true;
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u8(self.reg);
        w.write_bool(self.irq);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.reg = r.read_u8()?;
        self.irq = r.read_bool()?;
        Ok(())
    }
}
