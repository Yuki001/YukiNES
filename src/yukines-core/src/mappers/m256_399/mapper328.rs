//! Mapper 328 — RT-01 (`rt-01.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the power-up mapping, the two weak-bit
//! PRG ranges backed by the board's `xorshift32` generator, the fact that only a
//! real `cpu_read` advances it (`peek_cpu` and registers observe it), the soft
//! reset that leaves its position intact and the save-state round-trip are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 328.
pub struct Mapper328 {
    pages: PageTable,
    /// `weakbits_state`: the board's 32-bit PRNG.
    prng: u32,
}

impl Mapper328 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper328 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper328 { pages, prng: 0 }
    }

    /// `setchr2r(0, A, V)`; writes stay gated by the CHR chip type.
    fn map_chr2(&mut self, at: u16, bank: i32) {
        self.pages.set_chr_with_writable(at, bank, 2048, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `rt-01.c`'s power-up mapping.
    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg16(0x8000, 0);
        self.pages.set_prg16(0xC000, 0);
        for slot in 0..4u16 {
            self.map_chr2(slot << 11, 0);
        }
        self.pages.apply_mirror(cart);
    }

    /// The two PRG ranges `rt-01.c` serves from the generator.
    fn weak_range(addr: u16) -> bool {
        (0xCE80..0xCF00).contains(&addr) || (0xFE80..0xFF00).contains(&addr)
    }

    /// `rt-01.c`'s `weakbits_next()` (`xorshift32`).
    fn next_prng(&self) -> u32 {
        let mut x = self.prng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x
    }

    /// `PPUCHR` write; the chip drops writes past its own unpadded tail.
    fn store_chr(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        if !cart.chr_is_ram || page.base + usize::from(addr & 0x3FF) >= cart.chr.len() {
            return;
        }
        self.pages.write_chr(cart, addr, value);
    }
}

impl Mapper for Mapper328 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.prng = 0x1337_1337;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        if Self::weak_range(addr) {
            self.prng = self.next_prng();
            0xF2 | (self.prng as u8 & 0x0D)
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        if Self::weak_range(addr) {
            // Predict the next read without advancing the generator.
            0xF2 | (self.next_prng() as u8 & 0x0D)
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.store_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u32(self.prng);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.prng = r.read_u32()?;
        Ok(())
    }
}
