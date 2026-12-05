//! Mapper 274 — 80013-B / 90-in-1 (`bmc80013b.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper274 {
    pages: PageTable,
    reg: [u8; 2],
    mode: u8,
}

impl Mapper274 {
    pub fn new(cart: &mut CartData) -> Mapper274 {
        let mut board = Mapper274 {
            pages: PageTable::new(cart),
            reg: [0; 2],
            mode: 0,
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        if (self.mode & 0x02) != 0 {
            let bank = (self.reg[0] & 0x0F) | (self.reg[1] & 0x70);
            self.pages.set_prg16(0x8000, i32::from(bank));
        } else {
            let mask = self.pages.prg_units.wrapping_sub(1) as u8 & 0x0F;
            let bank = (self.reg[0] & mask) | 0x80;
            self.pages.set_prg16(0x8000, i32::from(bank));
        }
        self.pages.set_prg16(0xC000, i32::from(self.reg[1]));
        self.pages.set_mirror_code(((self.reg[0] >> 4) & 1) ^ 1);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper274 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.pages.chr_chip_ram = self.pages.chr_units == 0;
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.reg = [0; 2];
        self.mode = 0;
        self.sync(cart);
        self.pages.set_chr8(0);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = [0; 2];
        self.mode = 0;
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
        if addr < 0x8000 {
            return;
        }
        let reg = ((addr >> 13) & 3) as u8;
        if reg == 0 {
            self.reg[0] = value & 0x1F;
        } else {
            self.reg[1] = value & 0x7F;
            self.mode = reg;
        }
        self.sync(cart);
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
        w.write_u8(self.mode);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        self.mode = r.read_u8()?;
        Ok(())
    }
}
