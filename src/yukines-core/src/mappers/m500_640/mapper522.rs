//! Mapper 522 — Kaiser LH10 (`KS7037.c`, `SyncLH10`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the register file shared with the
//! KS7037 driver (`$8000` selects one of eight registers, `$8001` writes it),
//! the fixed `$6000` ROM page, the 8 KiB work RAM at `$C000-$DFFF`, the fixed
//! last page at `$E000`, the hardwired horizontal mirroring and the save-state
//! round-trip are unchanged.
//!
//! LH10 does not install the FDS sound handlers (unlike the `UNLKS7037` mapper
//! 307 driver in the same hardware file), so `$4020-$5FFF` stays on the open bus
//! and no `FdsRegs` file is kept here.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 522.
pub struct Mapper522 {
    pages: PageTable,
    /// `reg[8]`.
    reg: [u8; 8],
    /// `cmd`: the register index written by `$8000`.
    cmd: u8,
}

impl Mapper522 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper522 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper522 {
            pages,
            reg: [0; 8],
            cmd: 0,
        }
    }

    /// `setchr8r(0, V)`; writes stay gated by the CHR chip type.
    fn map_chr8(&mut self, bank: i32) {
        self.pages.set_chr_with_writable(0, bank, 8192, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `KS7037.c`'s `SyncLH10()`.
    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg8(0x6000, !1);
        self.pages.set_prg8(0x8000, i32::from(self.reg[6]));
        self.pages.set_prg8(0xA000, i32::from(self.reg[7]));
        self.pages.set_prg_ram(0xC000, 0, 8192);
        self.pages.set_prg8(0xE000, !0);
        self.map_chr8(0);
        self.pages.set_mirror_code(0);
        self.pages.apply_mirror(cart);
    }

    /// `PPUCHR` write; the chip drops writes past its own unpadded tail.
    fn store_chr(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        if page.base + usize::from(addr & 0x3FF) >= cart.chr.len() {
            return;
        }
        self.pages.write_chr(cart, addr, value);
    }
}

impl Mapper for Mapper522 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = [0; 8];
        self.cmd = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        // `$6000-$7FFF` reads the page table (`CartBR`).
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        // `$C000-$DFFF` is the 8 KiB work RAM (`CartBW`).
        if (0xC000..0xE000).contains(&addr) {
            self.pages.write_prg_wram(cart, addr, value);
            return;
        }
        match addr & 0xE001 {
            0x8000 => self.cmd = value & 7,
            0x8001 => {
                self.reg[usize::from(self.cmd)] = value;
                self.sync(cart);
            }
            _ => {}
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.store_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
        w.write_u8(self.cmd);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        self.cmd = r.read_u8()? & 7;
        Ok(())
    }
}
