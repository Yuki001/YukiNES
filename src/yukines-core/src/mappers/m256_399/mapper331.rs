//! Mapper 331 — BMC 12-in-1 (`12in1.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the two CHR registers at `$A000`/`$C000`
//! with the shared `ctrl` outer bank, the two PRG layouts selected by `ctrl`
//! bit 3, the `ctrl` mirroring bit and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 331.
pub struct Mapper331 {
    pages: PageTable,
    /// `reg[0]` (`$A000`) and `reg[1]` (`$C000`).
    reg: [u8; 2],
    /// `ctrl` (`$E000`, `D3-D0`).
    ctrl: u8,
}

impl Mapper331 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper331 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper331 {
            pages,
            reg: [0; 2],
            ctrl: 0,
        }
    }

    /// `setchr4r(0, A, V)`; writes stay gated by the CHR chip type.
    fn map_chr4(&mut self, at: u16, bank: i32) {
        self.pages.set_chr_with_writable(at, bank, 4096, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `12in1.c`'s `Sync()`.
    fn sync(&mut self, cart: &mut CartData) {
        let bank = u32::from(self.ctrl & 3) << 3;
        self.map_chr4(0x0000, ((u32::from(self.reg[0]) >> 3) | (bank << 2)) as i32);
        self.map_chr4(0x1000, ((u32::from(self.reg[1]) >> 3) | (bank << 2)) as i32);
        if (self.ctrl & 8) != 0 {
            self.pages
                .set_prg16(0x8000, (bank | u32::from(self.reg[0]) & 6) as i32);
            self.pages
                .set_prg16(0xC000, (bank | u32::from(self.reg[0]) & 6 | 1) as i32);
        } else {
            self.pages
                .set_prg16(0x8000, (bank | u32::from(self.reg[0]) & 7) as i32);
            self.pages.set_prg16(0xC000, (bank | 7) as i32);
        }
        self.pages.set_mirror_code(((self.ctrl & 4) >> 2) ^ 1);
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

impl Mapper for Mapper331 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = [0; 2];
        self.ctrl = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg[0] = 0;
        self.reg[1] = 0;
        self.ctrl = 0;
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

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        match addr & 0xE000 {
            0xA000 => self.reg[0] = value,
            0xC000 => self.reg[1] = value,
            0xE000 => self.ctrl = value & 0x0F,
            _ => return,
        }
        self.sync(cart);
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
        w.write_u8(self.ctrl);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        self.ctrl = r.read_u8()?;
        Ok(())
    }
}
