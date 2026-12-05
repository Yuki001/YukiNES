//! Mapper 293 — NewStar 12-in-1 (`293.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper293 {
    pages: PageTable,
    reg: [u8; 2],
}

impl Mapper293 {
    pub fn new(cart: &mut CartData) -> Mapper293 {
        let mut board = Mapper293 {
            pages: PageTable::new(cart),
            reg: [0; 2],
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let mode = ((self.reg[0] >> 2) & 2) | ((self.reg[1] >> 6) & 1);
        let bank = ((self.reg[1] << 5) & 0x20) | ((self.reg[1] >> 1) & 0x18);
        let block = self.reg[0] & 7;
        match mode {
            0 => {
                self.pages.set_prg16(0x8000, i32::from(bank | block));
                self.pages.set_prg16(0xC000, i32::from(bank | 7));
            }
            1 => {
                self.pages
                    .set_prg16(0x8000, i32::from(bank | (block & 0xFE)));
                self.pages.set_prg16(0xC000, i32::from(bank | 7));
            }
            2 => {
                self.pages.set_prg16(0x8000, i32::from(bank | block));
                self.pages.set_prg16(0xC000, i32::from(bank | block));
            }
            _ => self.pages.set_prg32(0x8000, i32::from(bank | block) >> 1),
        }
        self.pages.set_chr8(0);
        self.pages.set_mirror_code(((self.reg[1] >> 7) & 1) ^ 1);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper293 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.pages.chr_chip_ram = self.pages.chr_units == 0;
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.reg = [0; 2];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = [0; 2];
        self.sync(cart);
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
        match addr & 0xE000 {
            0x8000 => {
                self.reg[0] = value;
                self.reg[1] = value;
                self.sync(cart);
            }
            0xA000 => {
                self.reg[1] = value;
                self.sync(cart);
            }
            0xC000 => {
                self.reg[0] = value;
                self.sync(cart);
            }
            _ => {}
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
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        Ok(())
    }
}
