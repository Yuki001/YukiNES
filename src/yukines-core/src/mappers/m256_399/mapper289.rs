//! Mapper 289 — 60311C (`bmc60311c.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper289 {
    pages: PageTable,
    latch: u8,
    reg: [u8; 2],
    pad: u8,
    dip_switch: u8,
}

impl Mapper289 {
    pub fn new(cart: &mut CartData) -> Mapper289 {
        let mut board = Mapper289 {
            pages: PageTable::new(cart),
            latch: 0,
            reg: [0; 2],
            pad: 0,
            dip_switch: 0,
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        if (self.reg[0] & 2) != 0 {
            let base = u32::from(self.reg[1]) & !7u32;
            self.pages
                .set_prg16(0x8000, (u32::from(self.latch) & 7 | base) as i32);
            self.pages.set_prg16(0xC000, (7 | base) as i32);
        } else if (self.reg[0] & 1) != 0 {
            self.pages.set_prg32(0x8000, i32::from(self.reg[1] >> 1));
        } else {
            self.pages.set_prg16(0x8000, i32::from(self.reg[1]));
            self.pages.set_prg16(0xC000, i32::from(self.reg[1]));
        }
        let writable = (self.reg[0] & 4) == 0;
        self.pages.chr_chip_ram = writable;
        self.pages.chr_writable = writable;
        self.pages.set_chr8(0);
        self.pages.set_mirror_code(u8::from((self.reg[0] & 8) == 0));
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper289 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.pages.chr_chip_ram = self.pages.chr_units == 0;
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.pages.chr_size = 8192;
        self.latch = 0;
        self.reg = [0; 2];
        self.pad = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.latch = 0;
        self.reg = [0; 2];
        self.pad = self.pad.wrapping_add(1);
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.dip_switch = value;
        self.sync(cart);
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.pad,
            0x8000..=0xFFFF => self.pages.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x6000..0x8000).contains(&addr) {
            self.reg[usize::from(addr & 1)] = value;
            self.sync(cart);
        } else if addr >= 0x8000 {
            self.latch = value;
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pad
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.reg[usize::from(addr & 1)] = value;
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bool(self.pages.chr_chip_ram);
        w.write_u8(self.latch);
        w.write_bytes(&self.reg);
        w.write_u8(self.pad);
        w.write_u8(self.dip_switch);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.pages.chr_chip_ram = r.read_bool()?;
        self.latch = r.read_u8()?;
        r.read_into(&mut self.reg)?;
        self.pad = r.read_u8()?;
        self.dip_switch = r.read_u8()?;
        Ok(())
    }
}
