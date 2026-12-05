//! Mapper 444 — NC-7000M/8000M (`444.c`).

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper444 {
    core: Nes2Mmc3Core,
    submapper: u8,
    exp0: u8,
    pad: u8,
}

impl Mapper444 {
    pub fn new(cart: &mut CartData) -> Mapper444 {
        let mut board = Mapper444 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            submapper: cart.submapper,
            exp0: 0,
            pad: 0,
        };
        board.core.chr_writable = cart.chr_is_ram;
        board.power_on(cart);
        board
    }

    fn reset_regs(&mut self) {
        let a000b = self.core.a000b;
        let a001b = self.core.a001b;
        self.core.reset_regs();
        self.core.a000b = a000b;
        self.core.a001b = a001b;
    }

    fn sync(&mut self, cart: &mut CartData) {
        let pads = self.submapper;
        let exp0 = self.exp0;
        let prg_and = if (pads & 4) != 0 && (exp0 & 0x02) != 0 {
            0x1F
        } else {
            0x0F
        };
        let prg_or = i32::from(exp0) << 4;
        for slot in 0..4u8 {
            let addr = 0x8000u16 | (u16::from(slot) << 13);
            let value = self.core.prg_bank(slot);
            if (exp0 & 0x04) != 0 {
                if (addr & 0x4000) == 0 {
                    let low = if (exp0 & 0x08) == 0 { !2 } else { !0 };
                    self.core
                        .set_prg8(addr, (low & value & prg_and) | (prg_or & !prg_and));
                    let high = if (exp0 & 0x08) == 0 { 2 } else { 0 };
                    self.core.set_prg8(
                        addr | 0x4000,
                        high | (value & prg_and) | (prg_or & !prg_and),
                    );
                }
            } else {
                self.core.prg8[usize::from(slot)] = (value & prg_and) | (prg_or & !prg_and);
            }
        }
        let chr_and = if (pads & 1) != 0 { 0xFF } else { 0x7F };
        let chr_or = ((i32::from(exp0) << 7)
            & if (pads & 1) != 0 { 0x00 } else { 0x80 })
            | ((i32::from(exp0) << if (pads & 2) != 0 { 4 } else { 7 }) & 0x100);
        for slot in 0..8u8 {
            let bank = (self.core.chr_bank(slot) & chr_and) | (chr_or & !chr_and);
            self.core.set_chr1(u16::from(slot) << 10, bank);
        }
        self.core.set_mirror(cart, mirror_from_a000(self.core.a000b));
    }

    fn write_irq(&mut self, addr: u16, value: u8) {
        match addr & 0xE001 {
            0xC000 => self.core.irq_latch = value,
            0xC001 => self.core.irq_reload = true,
            0xE000 => {
                self.core.irq_asserted = false;
                self.core.irq_enabled = false;
            }
            0xE001 => self.core.irq_enabled = true,
            _ => {}
        }
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr < 0xC000 {
            self.core.write_cmd(addr, value);
            self.sync(cart);
        } else {
            self.write_irq(addr, value);
        }
    }

    fn read_rom(&self, cart: &CartData, addr: u16) -> u8 {
        if (self.exp0 & 0x0C) == 0x08 {
            self.pad
        } else {
            self.core.read_prg(cart, addr)
        }
    }
}

impl Mapper for Mapper444 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        self.pad = 0;
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.reset_regs();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.irq_asserted = false;
        self.pad = self.pad.wrapping_add(1) & 0x03;
        self.exp0 = 0;
        self.reset_regs();
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value & 3;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x5FFF => ctx.open_bus,
            0x6000..=0x7FFF => 0,
            _ => self.read_rom(cart, addr),
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x5FFF => ctx.open_bus,
            0x6000..=0x7FFF => 0,
            _ => self.read_rom(cart, addr),
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x6000..=0x7FFF => {
                self.exp0 = (addr & 0xFF) as u8;
                self.sync(cart);
            }
            0x8000..=0xFFFF => self.write_rom(cart, addr, value),
            _ => {}
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, _val: u8, _ctx: &CpuBusCtx) {
        self.exp0 = (addr & 0xFF) as u8;
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            self.core.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.exp0);
        w.write_u8(self.pad);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.exp0 = r.read_u8()?;
        self.pad = r.read_u8()?;
        Ok(())
    }
}
