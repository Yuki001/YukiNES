//! Mapper 569 — 820315-C MMC3 multicart (`569.c`).

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper569 {
    reg: u8,
    core: Nes2Mmc3Core,
    kick_master: bool,
}

impl Mapper569 {
    pub fn new(cart: &mut CartData) -> Mapper569 {
        let mut board = Mapper569 {
            reg: 0,
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn prg_bank(&self, slot: u8) -> i32 {
        if self.reg & 0x08 != 0 {
            (self.core.prg_bank(0) & !3) | (i32::from(slot) & 3)
        } else {
            self.core.prg_bank(slot)
        }
    }

    fn chr_bank(&self, slot: u8) -> i32 {
        if self.reg & 0x04 != 0 {
            (self.core.chr_bank(slot & 6 | ((slot >> 1) & 1)) << 1) | i32::from(slot & 1)
        } else {
            self.core.chr_bank(slot)
        }
    }

    fn sync_prg(&mut self, cart: &CartData, and: i32, or: i32) {
        for slot in 0..4u8 {
            self.core.prg8[usize::from(slot)] = (self.prg_bank(slot) & and) | or;
        }
        self.update_kick_master(cart);
    }

    fn sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            let bank = (self.chr_bank(slot) & and) | or;
            self.core.set_chr1(u16::from(slot) << 10, bank);
        }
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
        let chr_and = if reg & 0x04 != 0 {
            0x1FF
        } else if reg & 0x02 != 0 {
            0xFF
        } else {
            0x7F
        };
        let chr_or = i32::from(reg) << 7;
        self.sync_prg(cart, 0x0F, (i32::from(reg) << 4) & !0x0F);
        self.sync_chr(chr_and, chr_or & !chr_and);
        self.core.sync_mirror(cart);
    }

    fn read_low(&self, addr: u16) -> u8 {
        if self.core.asic_wram_readable() {
            0
        } else {
            (addr >> 8) as u8
        }
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, _value: u8) {
        if self.core.asic_wram_writable() {
            self.reg = (addr & 0xFF) as u8;
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper569 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.core.reset_regs();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.core.reset_regs();
        self.sync(cart);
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
            return;
        }
        if addr < 0x8000 {
            self.write_low(cart, addr, value);
        } else if self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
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
