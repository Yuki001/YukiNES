//! NES 2.0 mapper 595: 4MROM-512 SST flash board.

use crate::error::EmuResult;
use crate::mappers::common::flash::FlashRom;
use crate::mappers::common::page_table::{pow2_ceil, PageTable, PrgSrc};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper595 {
    pages: PageTable,
    reg: u8,
    flash: FlashRom,
    original_prg: Vec<u8>,
}

impl Mapper595 {
    pub fn new(cart: &mut CartData) -> Mapper595 {
        let mut mapper = Mapper595 {
            pages: Self::new_pages(cart),
            original_prg: cart.prg.clone(),
            reg: 0,
            flash: FlashRom::new(0xBF, 0xB4, 4096, 0x5555, 0x2AAA, 0x7FFF),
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
        self.pages.set_prg_ram(0x6000, 0, 8192);
        self.pages.set_prg16(0x8000, i32::from(self.reg & 0x1F));
        self.pages.set_prg16(0xC000, 0xFF);
        self.pages.set_chr8(0);
        self.pages.apply_mirror(cart);
    }

    fn prg_physical(&self, addr: u16) -> Option<usize> {
        let page = self.pages.prg[usize::from(addr >> 10) & 0x3F];
        if page.src == PrgSrc::Rom {
            Some(page.base + usize::from(addr & 0x3FF))
        } else {
            None
        }
    }
}

impl Mapper for Mapper595 {
    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = Self::new_pages(cart);
        self.reg = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x8000 {
            let mapped = self.pages.read_prg(cart, addr);
            self.flash.read(addr, mapped)
        } else if addr >= 0x6000 {
            self.pages.read_prg(cart, addr)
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

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x6000..=0x7FFF => self.pages.write_prg_wram(cart, addr, value),
            0x8000..=0xBFFF => {
                if let Some(physical) = self.prg_physical(addr) {
                    self.flash.write(physical as u32, value, &mut cart.prg);
                }
            }
            0xC000..=0xFFFF => {
                self.reg = (self.reg >> 1) | (value << 4 & 0x10);
                self.sync(cart);
            }
            _ => {}
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.pages.write_prg_wram(cart, addr, value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.flash.tick();
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, value);
    }

    fn original_prg(&self) -> Option<&[u8]> {
        Some(&self.original_prg)
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u8(self.reg);
        self.flash.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.reg = r.read_u8()?;
        self.flash.load_state(r)
    }
}
