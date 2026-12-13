//! NES 2.0 mapper 554: Kaiser KS-7010 FDS conversion.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{pow2_ceil, PageTable};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper554 {
    pages: PageTable,
    chr_latch: u8,
}

impl Mapper554 {
    pub fn new(cart: &mut CartData) -> Mapper554 {
        let mut mapper = Mapper554 {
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
        self.sync_pages();
        self.pages.apply_mirror(cart);
    }

    fn sync_pages(&mut self) {
        self.pages.set_prg8(0x6000, i32::from(self.chr_latch));
        self.pages.set_prg8(0x8000, 10);
        self.pages.set_prg8(0xA000, 11);
        self.pages.set_prg8(0xC000, 6);
        self.pages.set_prg8(0xE000, 7);
        self.pages.set_chr8(i32::from(self.chr_latch));
    }

    fn read_rom(&mut self, cart: &CartData, addr: u16) -> u8 {
        let even_addr = addr & !1;
        let decoded = (0xCAB6..=0xCAD7).contains(&addr)
            || matches!(even_addr, 0xEBE2 | 0xEE32 | 0xFFFC);
        if decoded {
            self.chr_latch = ((addr >> 2) & 0x0F) as u8;
            self.sync_pages();
        }
        self.pages.read_prg(cart, addr)
    }
}

impl Mapper for Mapper554 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = Self::new_pages(cart);
        self.chr_latch = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x6000 {
            self.read_rom(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x6000 {
            self.pages.read_prg(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, value);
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
