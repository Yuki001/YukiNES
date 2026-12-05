//! NES 2.0 mapper 533: Sachen 3014.
//!
//! A CNROM-like board whose only extra feature is the ability to read the
//! CHR latch back from `$E000-$EFFF` (protection check). The read merges the
//! nibble of the *raw* PRG byte at that address with the high nibble of the
//! latch.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{pow2_ceil, ChrSrc, PageTable};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper533 {
    pages: PageTable,
    /// `latche`: `V & CartBR(A)` of the last `$8000-$FFFF` write.
    chr_latch: u8,
}

impl Mapper533 {
    pub fn new(cart: &mut CartData) -> Mapper533 {
        let mut mapper = Mapper533 {
            pages: Self::new_pages(cart),
            chr_latch: 0,
        };
        mapper.power_on(cart);
        mapper
    }

    fn new_pages(cart: &CartData) -> PageTable {
        let mut pages = PageTable::new(cart);
        pages.wram_size = pow2_ceil(cart.wram.len().max(8192));
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg32(0x8000, 0);
        self.pages.set_chr8(i32::from((self.chr_latch >> 4) & 1));
        self.pages.apply_mirror(cart);
    }

    fn read_rom(&self, cart: &CartData, addr: u16) -> u8 {
        if (0xE000..=0xEFFF).contains(&addr) {
            let raw = cart.prg.get(usize::from(addr)).copied().unwrap_or(0xFF);
            (raw & 0xF0) | (self.chr_latch >> 4)
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        match page.src {
            ChrSrc::Cart => cart
                .chr
                .get(page.base + usize::from(addr & 0x3FF))
                .copied()
                .unwrap_or(0xFF),
            ChrSrc::Zero => 0,
        }
    }

    fn write_chr(&self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        if page.src == ChrSrc::Cart && page.writable {
            if let Some(cell) = cart.chr.get_mut(page.base + usize::from(addr & 0x3FF)) {
                *cell = value;
            }
        }
    }
}

impl Mapper for Mapper533 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = Self::new_pages(cart);
        self.chr_latch = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x8000 {
            self.read_rom(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x8000 {
            self.read_rom(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            let rom = self.pages.read_prg(cart, addr);
            self.chr_latch = value & rom;
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u8(self.chr_latch);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.chr_latch = r.read_u8()?;
        Ok(())
    }
}
