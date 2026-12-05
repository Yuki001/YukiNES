//! Mapper 403 — 89433 (`403.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper403 {
    pages: PageTable,
    reg: [u8; 4],
}

impl Mapper403 {
    pub fn new(cart: &mut CartData) -> Mapper403 {
        let mut board = Mapper403 {
            pages: PageTable::new(cart),
            reg: [0; 4],
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        let prg = i32::from(self.reg[0]);
        let mode = self.reg[2];
        if (mode & 1) != 0 {
            self.pages.set_prg16(0x8000, prg >> 1);
            self.pages.set_prg16(0xC000, prg >> 1);
        } else {
            self.pages.set_prg32(0x8000, prg >> 2);
        }
        self.pages.set_chr8(i32::from(self.reg[1]));
        self.pages.set_mirror_code(((mode >> 4) & 1) ^ 1);
        self.pages.apply_mirror(cart);
    }

    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (0x4100..=0x4103).contains(&addr) {
            self.reg[usize::from(addr & 3)] = value;
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper403 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.reg = [0; 4];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = [0; 4];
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
        if addr < 0x6000 {
            self.write_exp(cart, addr, value);
        } else if addr >= 0x8000 && (self.reg[2] & 4) != 0 {
            self.reg[1] = value;
            self.sync(cart);
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, value);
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
