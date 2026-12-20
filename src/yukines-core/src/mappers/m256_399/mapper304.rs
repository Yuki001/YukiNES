//! SMB2J conversions. The 80 KiB board (311) switches the upper ROM
//! and has a shorter one-shot timer than the original board (304).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper304 {
    pages: PageTable,
    reg: u8,
    irq: bool,
    irq_a: u8,
    irq_count: u16,
}

impl Mapper304 {
    pub fn new(cart: &mut CartData) -> Mapper304 {
        let mut board = Mapper304 {
            pages: PageTable::new(cart),
            reg: 0,
            irq: false,
            irq_a: 0,
            irq_count: 0,
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        if cart.mapper_number == 311 {
            self.pages.set_prg4(0x5000, 17);
            self.pages.set_prg8(0x6000, 9);
            self.pages.set_prg32(0x8000, i32::from(self.reg));
        } else {
            self.pages.set_prg8(0x6000, 4 | i32::from(self.reg));
            self.pages.set_prg32(0x8000, 0);
        }
        self.pages.set_chr8(0);
        self.pages.apply_mirror(cart);
    }

    fn tick_smb2j(&mut self, limit: u16) {
        if self.irq_a == 0 {
            return;
        }
        if self.irq_count < limit {
            self.irq_count += 1;
        } else {
            self.irq_a = 0;
            self.irq = true;
        }
    }
}

impl Mapper for Mapper304 {
    fn irq_line(&self) -> bool {
        self.irq
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.pages.chr_chip_ram = self.pages.chr_units == 0;
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.reg = 0;
        self.irq = false;
        self.irq_a = 0;
        self.irq_count = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pages.apply_mirror(cart);
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            self.peek_cpu_exp(cart, addr, ctx)
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.cpu_write_exp(cart, addr, value, ctx);
        }
    }

    fn peek_cpu_exp(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4042..=0x4055 => 0xFF,
            0x5000..=0x5FFF if cart.mapper_number == 311 => self.pages.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match (cart.mapper_number, addr) {
            (304, 0x4027) | (311, 0x4022) => {
                self.reg = value & 1;
                self.sync(cart);
            }
            (304, 0x4068) | (311, 0x4122) => {
                self.irq_a = value & 1;
                self.irq_count = 0;
                self.irq = false;
            }
            _ => {}
        }
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_tick(&mut self, cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.tick_smb2j(if cart.mapper_number == 311 { 4096 } else { 5750 });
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
        w.write_bool(self.irq);
        w.write_u8(self.irq_a);
        w.write_u16(self.irq_count);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.reg = r.read_u8()?;
        self.irq = r.read_bool()?;
        self.irq_a = r.read_u8()?;
        self.irq_count = r.read_u16()?;
        Ok(())
    }
}
