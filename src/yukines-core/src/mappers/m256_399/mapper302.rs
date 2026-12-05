//! Mapper 302 — KS7057 (`KS7057.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper302 {
    pages: PageTable,
    reg: [u8; 8],
    mirr: u8,
}

impl Mapper302 {
    pub fn new(cart: &mut CartData) -> Mapper302 {
        let mut board = Mapper302 {
            pages: PageTable::new(cart),
            reg: [0; 8],
            mirr: 0,
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg2(0x6000, i32::from(self.reg[4]));
        self.pages.set_prg2(0x6800, i32::from(self.reg[5]));
        self.pages.set_prg2(0x7000, i32::from(self.reg[6]));
        self.pages.set_prg2(0x7800, i32::from(self.reg[7]));
        self.pages.set_prg2(0x8000, i32::from(self.reg[0]));
        self.pages.set_prg2(0x8800, i32::from(self.reg[1]));
        self.pages.set_prg2(0x9000, i32::from(self.reg[2]));
        self.pages.set_prg2(0x9800, i32::from(self.reg[3]));
        self.pages.set_prg8(0xA000, 0x0D);
        self.pages.set_prg16(0xC000, 7);
        self.pages.set_chr8(0);
        self.pages.set_mirror_code(self.mirr);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper302 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.pages.chr_chip_ram = self.pages.chr_units == 0;
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.reg = [0; 8];
        self.mirr = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            ctx.open_bus
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        match addr & 0xF003 {
            0x8000..=0x8003 | 0x9000..=0x9003 => self.mirr = value & 1,
            0xB000..=0xE003 => {
                let group = ((addr >> 12) - 0xB) as usize;
                let sub = (addr & 3) as usize;
                let index = group * 2 + (sub >> 1);
                let old = self.reg[index];
                self.reg[index] = if (sub & 1) != 0 {
                    (old & 0x0F) | ((value << 4) & 0xF0)
                } else {
                    (old & 0xF0) | (value & 0x0F)
                };
            }
            _ => {}
        }
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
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
        w.write_bytes(&self.reg);
        w.write_u8(self.mirr);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        self.mirr = r.read_u8()?;
        Ok(())
    }
}
