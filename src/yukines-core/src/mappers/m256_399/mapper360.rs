//! Mapper 360 — Bit Corp 31-in-1 (`360.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper360 {
    pages: PageTable,
    submapper: u8,
    reg: u8,
}

impl Mapper360 {
    pub fn new(cart: &mut CartData) -> Mapper360 {
        let mut board = Mapper360 {
            pages: PageTable::new(cart),
            submapper: cart.submapper,
            reg: 0,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        if (self.reg & 0x20) == 0 && self.submapper == 1 {
            for at in [0x8000u16, 0xA000, 0xC000, 0xE000] {
                self.pages.set_prg8(at, 0x40);
            }
        } else if (self.reg & 0x1F) < 2 {
            self.pages
                .set_prg32(0x8000, i32::from((self.reg >> 1) & 0x0F));
        } else {
            self.pages.set_prg16(0x8000, i32::from(self.reg & 0x1F));
            self.pages.set_prg16(0xC000, i32::from(self.reg & 0x1F));
        }
        self.pages.set_chr8(i32::from(self.reg));
        self.pages.set_mirror_code(((self.reg & 0x10) >> 4) ^ 1);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper360 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.reg = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        if self.submapper == 0 {
            self.reg = (self.reg + 1) & 31;
        } else {
            self.reg = 0;
        }
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.reg = value;
        self.sync(cart);
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            ctx.open_bus
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.submapper == 1 && (0x4100..0x5000).contains(&addr) {
            self.reg = value;
            self.sync(cart);
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        self.cpu_write(cart, addr, value, ctx);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u8(self.reg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.reg = r.read_u8()?;
        Ok(())
    }
}
