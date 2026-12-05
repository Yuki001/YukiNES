//! Mapper 382 — 830928C (`382.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper382 {
    pages: PageTable,
    reg: [u8; 2],
    mode: u8,
    mirror: u8,
    lock: u8,
}

impl Mapper382 {
    pub fn new(cart: &mut CartData) -> Mapper382 {
        let mut board = Mapper382 {
            pages: PageTable::new(cart),
            reg: [0; 2],
            mode: 0,
            mirror: 0,
            lock: 0,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        if self.mode == 1 {
            self.pages
                .set_prg32(0x8000, i32::from((self.reg[1] << 2) | (self.reg[0] & 3)));
        } else {
            let bank = i32::from((self.reg[1] << 3) | (self.reg[0] & 7));
            self.pages.set_prg16(0x8000, bank);
            self.pages
                .set_prg16(0xC000, i32::from((self.reg[1] << 3) | 7));
        }
        self.pages.set_chr8(0);
        self.pages.set_mirror_code(self.mirror ^ 1);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper382 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.reg = [0; 2];
        self.mode = 0;
        self.mirror = 0;
        self.lock = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg[1] = 0;
        self.mode = 0;
        self.mirror = 0;
        self.lock = 0;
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
        if self.lock == 0 {
            self.reg[1] = (addr & 0x07) as u8;
            self.mode = ((addr & 0x08) >> 3) as u8;
            self.mirror = ((addr & 0x10) >> 4) as u8;
            self.lock = ((addr & 0x20) >> 5) as u8;
        }
        let prg = self.pages.read_prg(cart, addr);
        self.reg[0] = value & prg;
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
        w.write_u8(self.mirror);
        w.write_u8(self.lock);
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
        self.mirror = r.read_u8()?;
        self.lock = r.read_u8()?;
        Ok(())
    }
}
