//! Mapper 613 — S5668 3366 MMC1/MMC3 hybrid (`613.c`).
//!
//! Every soft reset advances the outer register and therefore alternates the
//! active ASIC personality.

use crate::error::EmuResult;
use crate::mappers::common::asic::Mmc1;
use crate::mappers::common::nes2_mmc3::{
    mirror_from_code, Nes2Mmc3Core, MMC3_TYPE_AX5202P,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper613 {
    reg: u8,
    core: Nes2Mmc3Core,
    mmc1: Mmc1,
    kick_master: bool,
}

impl Mapper613 {
    pub fn new(cart: &mut CartData) -> Mapper613 {
        let mut board = Mapper613 {
            reg: 0,
            core: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
            mmc1: Mmc1::new(),
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn apply_mode(&mut self, cart: &mut CartData, clear: bool) {
        if self.reg & 0x01 != 0 {
            if clear {
                self.core.reset_regs();
            }
            self.sync(cart);
        } else {
            if clear {
                self.mmc1.clear();
            }
            self.sync(cart);
        }
    }

    fn mmc1_write(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if value & 0x80 != 0 {
            self.mmc1.reg[0] |= 0x0C;
            self.mmc1.shift = 0;
            self.mmc1.bits = 0;
            self.sync(cart);
        } else if self.mmc1.filter == 0 {
            self.mmc1.shift |= (value & 1) << self.mmc1.bits;
            self.mmc1.bits += 1;
            if self.mmc1.bits == 5 {
                self.mmc1.reg[usize::from((addr >> 13) & 3)] = self.mmc1.shift;
                self.mmc1.shift = 0;
                self.mmc1.bits = 0;
                self.sync(cart);
            }
        }
        self.mmc1.filter = 2;
    }

    fn sync_prg(&mut self, cart: &CartData, and: i32, or: i32) {
        self.core.sync_prg(and, or);
        self.update_kick_master(cart);
    }

    fn update_kick_master(&mut self, cart: &CartData) {
        self.kick_master = self.core.read_prg(cart, 0xF885) == 0xA2
            && self.core.read_prg(cart, 0xF886) == 0x08
            && self.core.read_prg(cart, 0xF887) == 0xCA
            && self.core.read_prg(cart, 0xF888) == 0xD0
            && self.core.read_prg(cart, 0xF894) == 0x20
            && self.core.read_prg(cart, 0xF895) == 0xA7
            && self.core.read_prg(cart, 0xF896) == 0xFA
            && self.core.read_prg(cart, 0xF897) == 0xAD;
    }

    fn sync(&mut self, cart: &mut CartData) {
        let reg = self.reg;
        if reg & 0x01 != 0 {
            self.sync_prg(cart, 0x0F, i32::from(reg) << 4);
            self.core.sync_chr(0x7F, i32::from(reg) << 7);
            self.core.sync_mirror(cart);
        } else {
            let prg_or = i32::from(reg) << 3;
            self.core
                .set_prg16(0x8000, (self.mmc1.prg_bank(0) & 0x07) | prg_or);
            self.core
                .set_prg16(0xC000, (self.mmc1.prg_bank(1) & 0x07) | prg_or);
            let chr_or = i32::from(reg) << 5;
            self.core
                .set_chr4(0x0000, (self.mmc1.chr_bank(0) & 0x1F) | chr_or);
            self.core
                .set_chr4(0x1000, (self.mmc1.chr_bank(1) & 0x1F) | chr_or);
            let mirror = mirror_from_code(self.mmc1.mirroring());
            self.core.set_mirror(cart, mirror);
        }
    }

    fn read_low(&self, addr: u16) -> u8 {
        if self.core.asic_wram_readable() {
            0
        } else {
            (addr >> 8) as u8
        }
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.reg & 0x01 != 0 {
            if self.core.write_reg(addr, value) {
                self.sync(cart);
            }
        } else {
            self.mmc1_write(cart, addr, value);
        }
    }
}

impl Mapper for Mapper613 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        self.reg & 0x01 == 0 && self.mmc1.filter > 0
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.apply_mode(cart, true);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = self.reg.wrapping_add(1);
        self.apply_mode(cart, true);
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
        if addr >= 0x8000 {
            self.write_rom(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(addr)
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.reg & 0x01 == 0 {
            self.mmc1.tick();
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() && self.reg & 0x01 != 0 {
            if self.kick_master && ctx.scanline == 238 {
                self.core.clock_irq_counter();
            }
            self.core.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.reg);
        w.write_bytes(&self.mmc1.reg);
        w.write_u8(self.mmc1.bits);
        w.write_u8(self.mmc1.shift);
        w.write_u8(self.mmc1.filter);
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
        r.read_into(&mut self.mmc1.reg)?;
        self.mmc1.bits = r.read_u8()?;
        self.mmc1.shift = r.read_u8()?;
        self.mmc1.filter = r.read_u8()?;
        self.kick_master = r.read_bool()?;
        Ok(())
    }
}
