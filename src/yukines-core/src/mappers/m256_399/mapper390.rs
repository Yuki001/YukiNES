//! Mapper 390 — Realtec 8031 (`390.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper390 {
    pages: PageTable,
    reg: [u8; 2],
    dip: u8,
}

impl Mapper390 {
    pub fn new(cart: &mut CartData) -> Mapper390 {
        let mut board = Mapper390 {
            pages: PageTable::new(cart),
            reg: [0; 2],
            dip: 0,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        match (self.reg[1] >> 4) & 3 {
            0 | 1 => {
                self.pages.set_prg16(0x8000, i32::from(self.reg[1]));
                self.pages.set_prg16(0xC000, i32::from(self.reg[1] | 7));
            }
            2 => self.pages.set_prg32(0x8000, i32::from(self.reg[1] >> 1)),
            _ => {
                self.pages.set_prg16(0x8000, i32::from(self.reg[1]));
                self.pages.set_prg16(0xC000, i32::from(self.reg[1]));
            }
        }
        self.pages.set_chr8(i32::from(self.reg[0]));
        self.pages.set_mirror_code(((self.reg[0] & 0x20) >> 5) ^ 1);
        self.pages.apply_mirror(cart);
    }

    fn read_rom(&self, cart: &CartData, addr: u16) -> u8 {
        let mut value = self.pages.read_prg(cart, addr);
        if (self.reg[1] & 0x30) == 0x10 {
            value |= self.dip;
        }
        value
    }
}

impl Mapper for Mapper390 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.reg = [0; 2];
        self.dip = 11;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.dip = 11;
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.dip = value;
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
            self.read_rom(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            let index = usize::from((addr >> 14) & 1);
            self.reg[index] = (addr & 0x3F) as u8;
            self.sync(cart);
        }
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
        w.write_bytes(&self.reg);
        w.write_u8(self.dip);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        self.dip = r.read_u8()?;
        Ok(())
    }
}
