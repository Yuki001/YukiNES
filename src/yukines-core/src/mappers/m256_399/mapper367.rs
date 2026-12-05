//! Mapper 367 — JC-016-2 (`367.c`), split out of `nes2_w5a.rs`.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper367 {
    mmc3: Nes2Mmc3Core,
    submapper: u8,
    outer: u8,
    pad: u8,
}

impl Mapper367 {
    pub fn new(cart: &mut CartData) -> Mapper367 {
        let mut board = Mapper367 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            submapper: cart.submapper,
            outer: 0,
            pad: 0,
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let outer = self.outer;
        let prg_and = if (outer & 0x02) != 0 { 0x0F } else { 0x1F };
        let chr_and = if (outer & 0x02) != 0 { 0x7F } else { 0xFF };
        let prg_or = i32::from(outer) << 4;
        let chr_or = i32::from(outer) << 7;
        for slot in 0..4u8 {
            let mut value = self.mmc3.prg_bank(slot);
            if self.submapper == 1 {
                if (outer & 0x03) == 0x03 {
                    value = (value & !0x0C) | (i32::from(outer >> 2) & 0x0C);
                } else if (outer & 0x01) != 0 && (self.pad & 0x01) != 0 {
                    value &= !0x04;
                }
            }
            self.mmc3.prg8[usize::from(slot)] =
                (value & prg_and) | (prg_or & !prg_and);
        }
        self.mmc3.sync_chr(chr_and, chr_or & !chr_and);
        self.mmc3.set_mirror(cart, mirror_from_a000(self.mmc3.a000b));
    }

    fn read_low(&self, addr: u16) -> u8 {
        if self.mmc3.asic_wram_readable() {
            0
        } else {
            (addr >> 8) as u8
        }
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.mmc3.write_reg(addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper367 {
    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.mmc3.reset_regs();
        self.mmc3.a000b = 0;
        self.mmc3.a001b = 0;
        self.outer = 0;
        self.pad = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.outer = 0;
        self.pad = self.pad.wrapping_add(1);
        self.mmc3.a000b = 0;
        self.mmc3.a001b = 0;
        self.mmc3.reset_regs();
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.read_low(addr),
            0x8000..=0xFFFF => self.mmc3.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_rom(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if (self.mmc3.a001b & 0x80) != 0 && (self.mmc3.a001b & 0x40) == 0 {
            let mut outer = (addr & 0xFF) as u8;
            if self.submapper == 0 && (outer & 0x01) != 0 && (self.pad & 0x01) != 0 {
                outer |= 0x02;
            }
            self.outer = outer;
            self.sync(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.mmc3.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.mmc3.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            self.mmc3.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save(w);
        w.write_u8(self.outer);
        w.write_u8(self.pad);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        self.outer = r.read_u8()?;
        self.pad = r.read_u8()?;
        self.sync(cart);
        Ok(())
    }
}
