//! Mapper 466 — Keybyte Computer (`466.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. `reg[0]` holds the PRG mode (bit 6),
//! the 32/16 KiB bank (bit 4), the mirroring bit (bit 7) and the low bank
//! bits; `reg[1]` the outer bank (whose bit 0 also marks the PRG chip as
//! unpopulated, so reads return open bus for a sub-1 MiB ROM) and `reg[2]` the
//! low three bits of the 16 KiB mode. `$6000-$7FFF` is a read-only 8 KiB work
//! RAM window.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{code_from_mirroring, ChrPage, PageTable, PrgPage};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 466.
pub struct Mapper466 {
    pages: PageTable,
    /// `reg[0]` (mode / mirroring / low bank bits), `reg[1]` (outer bank and
    /// the unpopulated-chip flag), `reg[2]` (low bits of the 16 KiB mode).
    reg: [u8; 3],
}

impl Mapper466 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper466 {
        let mut board = Mapper466 {
            pages: PageTable::new(cart),
            reg: [0; 3],
        };
        board.power_on(cart);
        board
    }

    /// Clears the register file and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.reg = [0; 3];
    }

    /// `Mapper466_Init` / `Mapper466_Sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let reg = self.reg[0];
        let prg = (i32::from(self.reg[1]) << 5)
            | (i32::from(reg) << 1 & 0x1E)
            | (i32::from(reg >> 5) & 1);
        if (reg & 0x40) != 0 {
            if (reg & 0x10) != 0 {
                self.pages.set_prg16(0x8000, prg);
                self.pages.set_prg16(0xC000, prg);
            } else {
                self.pages.set_prg32(0x8000, prg >> 1);
            }
        } else {
            self.pages
                .set_prg16(0x8000, (prg & !7) | i32::from(self.reg[2] & 7));
            self.pages.set_prg16(0xC000, (prg & !7) | 7);
        }
        self.pages.set_prg_ram(0x6000, 0, 8192);
        self.pages.set_chr8(0);
        self.pages
            .set_mirror_code(if (reg & 0x80) != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper466 {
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
        self.reg[0] = 0;
        self.reg[1] = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        // `interceptPRGRead`: an unpopulated PRG chip reads as open bus.
        if addr >= 0x8000 && (self.reg[1] & 1) != 0 && self.pages.prg_size < 0x10_0000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr >= 0x8000 && (self.reg[1] & 1) != 0 && self.pages.prg_size < 0x10_0000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.reg[2] = val;
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, _val: u8, _ctx: &CpuBusCtx) {
        if (0x5000..0x6000).contains(&addr) {
            self.reg[usize::from((addr >> 11) & 1)] = (addr & 0xFF) as u8;
            self.sync(cart);
        }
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
