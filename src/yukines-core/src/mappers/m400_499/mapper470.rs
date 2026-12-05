//! Mapper 470 — INX_007T_V01 (`inx007t.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. `$5000-$5FFF` writes latch the outer
//! 32 KiB bank, `$8000-$FFFF` writes the inner bank and the mirroring bits;
//! `$6000-$7FFF` floats (open bus) and CHR is a fixed 8 KiB.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{code_from_mirroring, ChrPage, PageTable, PrgPage};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 470.
pub struct Mapper470 {
    pages: PageTable,
    /// `reg[0]` (outer bank) and `reg[1]` (inner bank, mode and mirroring).
    reg: [u8; 2],
}

impl Mapper470 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper470 {
        let mut board = Mapper470 {
            pages: PageTable::new(cart),
            reg: [0; 2],
        };
        board.power_on(cart);
        board
    }

    /// Clears the register file and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.reg = [0; 2];
    }

    /// `INX_007T_Init` / `INX_007T_Sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let outer = i32::from(self.reg[0]) << 3;
        self.pages
            .set_prg32(0x8000, i32::from(self.reg[1] & 7) | outer);
        self.pages.set_mirror_code(2 + ((self.reg[1] >> 4) & 1));
        self.pages.set_chr8(0);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper470 {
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

    fn reset(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.reg = [0; 2];
        self.sync(cart);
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

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.reg[1] = val;
            self.sync(cart);
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if (0x5000..0x6000).contains(&addr) {
            self.reg[0] = val;
            self.sync(cart);
        }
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

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        Ok(())
    }
}
