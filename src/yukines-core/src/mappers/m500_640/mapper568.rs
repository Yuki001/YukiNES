//! Mapper 568 — T-227 MMC3 multicart (`568.c`).

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{Nes2Mmc3Core, MMC3_TYPE_AX5202P};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper568 {
    submapper: u8,
    reg: u8,
    pad: u8,
    core: Nes2Mmc3Core,
    kick_master: bool,
}

impl Mapper568 {
    pub fn new(cart: &mut CartData) -> Mapper568 {
        let mut board = Mapper568 {
            submapper: cart.submapper,
            reg: 0,
            pad: 0,
            core: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn prg_bank(&self, slot: u8) -> i32 {
        if self.reg & 0x02 != 0 {
            let mask = if self.reg & 0x01 != 0 { 3 } else { 1 };
            (self.core.prg_bank(0) & !mask) | (i32::from(slot) & mask)
        } else {
            self.core.prg_bank(slot)
        }
    }

    fn sync_prg(&mut self, cart: &CartData, and: i32, or: i32) {
        for slot in 0..4u8 {
            self.core.prg8[usize::from(slot)] = (self.prg_bank(slot) & and) | or;
        }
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
        let (prg_and, chr_and, prg_or, chr_or) = if self.submapper == 1 {
            (
                0x0F,
                0x7F,
                (i32::from(reg) & 0x20) | ((i32::from(reg) << 1) & 0x10),
                (i32::from(reg) << 3) & 0x180,
            )
        } else {
            (
                if reg & 0x20 != 0 { 0x1F } else { 0x0F },
                if reg & 0x20 != 0 { 0xFF } else { 0x7F },
                i32::from(reg) << 1,
                i32::from(reg) << 4,
            )
        };
        self.sync_prg(cart, prg_and, prg_or & !prg_and);
        self.core.sync_chr(chr_and, chr_or & !chr_and);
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

    fn protected(&self) -> bool {
        (self.reg & 0x40 != 0 && self.pad & 1 != 0)
            || (self.reg & 0x80 != 0 && self.pad & 2 != 0)
    }

    fn read_rom(&self, cart: &CartData, addr: u16, open_bus: u8) -> u8 {
        if self.submapper == 1 {
            if self.protected() {
                open_bus
            } else {
                self.core.read_prg(cart, addr)
            }
        } else {
            let target = if self.reg & 0x40 != 0 {
                (addr & !0xF) | u16::from(self.pad & 0x0F)
            } else {
                addr
            };
            self.core.read_prg(cart, target)
        }
    }

    fn peek_rom(&self, cart: &CartData, addr: u16, open_bus: u8) -> u8 {
        if self.submapper == 1 && self.protected() {
            return open_bus;
        }
        let target = if self.reg & 0x40 != 0 {
            (addr & !0xF) | u16::from(self.pad & 0x0F)
        } else {
            addr
        };
        self.core.read_prg(cart, target)
    }
}

impl Mapper for Mapper568 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.pad = 0;
        self.core.reset_regs();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.pad = self.pad.wrapping_add(1);
        self.core.reset_regs();
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            ctx.open_bus
        } else if addr < 0x8000 {
            self.read_low(addr)
        } else {
            self.read_rom(cart, addr, ctx.open_bus)
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            ctx.open_bus
        } else if addr < 0x8000 {
            self.read_low(addr)
        } else {
            self.peek_rom(cart, addr, ctx.open_bus)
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
        w.write_u8(self.pad);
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
        self.pad = r.read_u8()?;
        self.kick_master = r.read_bool()?;
        Ok(())
    }
}
