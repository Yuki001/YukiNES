//! Mapper 304 — SMB2J (`09-034a.c`).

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
        self.pages.set_prg8(0x6000, 4 | i32::from(self.reg));
        self.pages.set_prg32(0x8000, 0);
        self.pages.set_chr8(0);
        self.pages.apply_mirror(cart);
    }

    fn tick_smb2j(&mut self) {
        if self.irq_a == 0 {
            return;
        }
        if self.irq_count < 5750 {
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
            if (0x4042..=0x4055).contains(&addr) {
                0xFF
            } else {
                ctx.open_bus
            }
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.cpu_write_exp(cart, addr, value, ctx);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x4042..=0x4055).contains(&addr) {
            0xFF
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x4027 => {
                self.reg = value & 1;
                self.sync(cart);
            }
            0x4068 => {
                self.irq_a = value & 1;
                self.irq_count = 0;
                self.irq = false;
            }
            _ => {}
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.tick_smb2j();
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
