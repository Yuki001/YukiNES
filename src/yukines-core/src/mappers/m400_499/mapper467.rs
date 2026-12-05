//! Mapper 467 — 47-2 (`467.c`).

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper467 {
    core: Nes2Mmc3Core,
    exp0: u8,
}

impl Mapper467 {
    pub fn new(cart: &mut CartData) -> Mapper467 {
        let mut board = Mapper467 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            exp0: 0,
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
        let exp0 = self.exp0;
        for slot in 0..4u8 {
            let addr = 0x8000u16 | (u16::from(slot) << 13);
            let value = self.core.prg_bank(slot);
            if (exp0 & 0x20) != 0 {
                let prg_and = if (exp0 & 0x40) != 0 { 0x0F } else { 0x03 };
                let prg_or = ((i32::from(exp0) << 1) & 0x3C) | 0x40;
                self.core.prg8[usize::from(slot)] =
                    (value & prg_and) | (prg_or & !prg_and);
            } else if (addr & 0x2000) == 0 {
                self.core.set_prg16(addr, i32::from(exp0 & 0x1F));
            }
        }
        for slot in 0..8u8 {
            let addr = u16::from(slot) << 10;
            if (addr & 0x0800) != 0 {
                continue;
            }
            let mapped = (addr & !0x400) | ((addr << 1) & 0x800);
            let value = self.core.chr_bank(slot);
            let bank = if (exp0 & 0x40) != 0 {
                value | 0x100
            } else {
                (value & !3) | (i32::from(mapped >> 11) & 3)
            };
            self.core.set_chr2(mapped, bank);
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
        if (0x9000..0xA000).contains(&addr) {
            self.exp0 = value;
            self.sync(cart);
            let mirror = if (value & 0x80) != 0 {
                Mirroring::Horizontal
            } else {
                Mirroring::Vertical
            };
            self.core.set_mirror(cart, mirror);
            return;
        }
        if addr < 0xC000 {
            let value = if addr < 0x9000 && (addr & 1) == 0 {
                value & 0x3F
            } else {
                value
            };
            self.core.write_cmd(addr, value);
            self.sync(cart);
        } else {
            self.write_irq(addr, value);
        }
    }
}

impl Mapper for Mapper467 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.reset_regs();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.irq_asserted = false;
        self.exp0 = 0;
        self.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x5FFF => ctx.open_bus,
            0x6000..=0x7FFF => 0,
            _ => self.core.read_prg(cart, addr),
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x5FFF => ctx.open_bus,
            0x6000..=0x7FFF => 0,
            _ => self.core.read_prg(cart, addr),
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_rom(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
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
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.exp0 = r.read_u8()?;
        Ok(())
    }
}
