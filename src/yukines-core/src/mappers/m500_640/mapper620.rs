//! Mapper 620 — 4782/820226 MMC3 multicart (`620.c`).

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{Nes2Mmc3Core, MMC3_TYPE_AX5202P};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper620 {
    reg: u8,
    core: Nes2Mmc3Core,
    kick_master: bool,
}

impl Mapper620 {
    pub fn new(cart: &mut CartData) -> Mapper620 {
        let mut board = Mapper620 {
            reg: 0,
            core: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let reg = self.reg;
        if reg & 0x40 != 0 {
            let bank = ((i32::from(reg) >> 3) & 0x0E) | ((i32::from(reg) >> 7) & 0x01);
            self.core.set_prg16(0x8000, bank);
            self.core.set_prg16(0xC000, bank);
        } else {
            self.core.set_prg32((i32::from(reg) >> 4) & 0x07);
        }
        self.core.sync_chr(0x7F, (i32::from(reg) << 1) & 0x80);
        self.core.sync_mirror(cart);
    }

    fn read_low(&self, addr: u16) -> u8 {
        if self.core.asic_wram_readable() {
            0
        } else {
            (addr >> 8) as u8
        }
    }

    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr & 0x100 != 0 {
            self.reg = value;
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper620 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = 0x40;
        self.core.reset_regs();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.power_on(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            ctx.open_bus
        } else if addr < 0x8000 {
            self.read_low(addr)
        } else {
            self.core.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.write_exp(cart, addr, value);
        } else if addr >= 0x8000 && self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            if self.kick_master && ctx.scanline == 238 {
                self.core.clock_irq_counter();
            }
            self.core.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.reg);
        w.write_bool(self.kick_master);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.reg = r.read_u8()?;
        self.kick_master = r.read_bool()?;
        Ok(())
    }
}
