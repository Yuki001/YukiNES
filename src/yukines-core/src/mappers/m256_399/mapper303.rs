//! Mapper 303 — KS7017 (`KS7017.c`).

use crate::error::EmuResult;
use crate::mappers::common::fds_regs::FdsRegs;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper303 {
    pages: PageTable,
    reg: u8,
    mirr: u8,
    latch: u8,
    irq: bool,
    irq_a: u8,
    irq_signed: i32,
    fds: FdsRegs,
}

impl Mapper303 {
    pub fn new(cart: &mut CartData) -> Mapper303 {
        let mut board = Mapper303 {
            pages: PageTable::new(cart),
            reg: 0,
            mirr: 0,
            latch: 0,
            irq: false,
            irq_a: 0,
            irq_signed: 0,
            fds: FdsRegs::default(),
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg16(0x8000, i32::from(self.reg));
        self.pages.set_prg16(0xC000, 2);
        self.pages.set_mirror_code(self.mirr);
        self.pages.apply_mirror(cart);
    }

    fn read_exp(&self, addr: u16, open_bus: u8) -> u8 {
        if addr == 0x4030 {
            0
        } else {
            match addr {
                0x4040..=0x407F | 0x4090 | 0x4092 => self.fds.read(addr, open_bus),
                _ => open_bus,
            }
        }
    }

    fn read_exp_side_effects(&mut self, addr: u16, open_bus: u8) -> u8 {
        let value = self.read_exp(addr, open_bus);
        if addr == 0x4030 {
            self.irq = false;
        }
        value
    }
}

impl Mapper for Mapper303 {
    crate::mappers::common::fds_regs::fds_audio!();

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
        self.mirr = 0;
        self.latch = 0;
        self.irq = false;
        self.irq_a = 0;
        self.irq_signed = 0;
        self.fds = FdsRegs::power_on();
        self.sync(cart);
        self.pages.set_chr8(0);
        self.pages.set_prg_ram(0x6000, 0, 8192);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pages.apply_mirror(cart);
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            self.read_exp_side_effects(addr, ctx.open_bus)
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            self.read_exp(addr, ctx.open_bus)
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.cpu_write_exp(cart, addr, value, ctx);
        } else if addr < 0x8000 {
            self.pages.write_prg_wram(cart, addr, value);
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx.open_bus)
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp_side_effects(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (addr & 0xFF00) == 0x4A00 {
            self.latch = (((addr >> 2) & 3) | ((addr >> 4) & 4)) as u8;
            return;
        }
        if (addr & 0xFF00) == 0x5100 {
            self.reg = self.latch;
            self.sync(cart);
            return;
        }
        if addr == 0x4020 {
            self.irq = false;
            self.irq_signed = (self.irq_signed & 0xFF00) | i32::from(value);
        } else if addr == 0x4021 {
            self.irq = false;
            self.irq_signed = (self.irq_signed & 0x00FF) | (i32::from(value) << 8);
            self.irq_a = 1;
        } else if addr == 0x4025 {
            self.mirr = ((value & 8) >> 3) ^ 1;
        }
        self.fds.write(addr, value);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.pages.write_prg_wram(cart, addr, value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_a != 0 {
            self.irq_signed -= 1;
            if self.irq_signed <= 0 {
                self.irq_a = 0;
                self.irq = true;
            }
        }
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
        w.write_u8(self.mirr);
        w.write_u8(self.latch);
        w.write_bool(self.irq);
        w.write_u8(self.irq_a);
        w.write_i32(self.irq_signed);
        self.fds.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.reg = r.read_u8()?;
        self.mirr = r.read_u8()?;
        self.latch = r.read_u8()?;
        self.irq = r.read_bool()?;
        self.irq_a = r.read_u8()?;
        self.irq_signed = r.read_i32()?;
        self.fds.load(r)?;
        Ok(())
    }
}
