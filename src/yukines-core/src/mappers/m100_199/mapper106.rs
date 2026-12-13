//! Mapper 106 — SMB2j FDS conversion with a 16-bit CPU-cycle IRQ counter.
//!
//! PRG uses four switchable
//! 8 KiB slots, CHR uses eight 1 KiB slots, and the IRQ counter is clocked
//! once per CPU cycle, firing when the 16-bit count passes `$10000`.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn mirror_from_bit(bit: bool) -> Mirroring {
    if bit {
        Mirroring::Horizontal
    } else {
        Mirroring::Vertical
    }
}

/// Mapper 106.
pub struct Mapper106 {
    reg: [u8; 16],
    irq_enabled: bool,
    irq_count: i32,
    irq_asserted: bool,
}

impl Mapper106 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper106 {
        let mut reg = [0u8; 16];
        // M106Power: reg[8..0xB] = 0xFF
        reg[8] = 0xFF;
        reg[9] = 0xFF;
        reg[0xA] = 0xFF;
        reg[0xB] = 0xFF;
        Mapper106 {
            reg,
            irq_enabled: false,
            irq_count: 0,
            irq_asserted: false,
        }
    }
}

impl Mapper for Mapper106 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        cart.wram
            .get(usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        let index = usize::from(addr & 0x1FFF);
        if index < cart.wram.len() {
            cart.wram[index] = val;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        let prg_banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xA000 {
            i32::from(self.reg[8] & 0xF) | 0x10
        } else if addr < 0xC000 {
            i32::from(self.reg[9] & 0x1F)
        } else if addr < 0xE000 {
            i32::from(self.reg[0xA] & 0x1F)
        } else {
            i32::from(self.reg[0xB] & 0xF) | 0x10
        };
        cart.prg
            .get((bank.rem_euclid(prg_banks) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        let prg_banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xA000 {
            i32::from(self.reg[8] & 0xF) | 0x10
        } else if addr < 0xC000 {
            i32::from(self.reg[9] & 0x1F)
        } else if addr < 0xE000 {
            i32::from(self.reg[0xA] & 0x1F)
        } else {
            i32::from(self.reg[0xB] & 0xF) | 0x10
        };
        cart.prg
            .get((bank.rem_euclid(prg_banks) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let addr = addr & 0xF;
        match addr {
            0xD => {
                self.irq_enabled = false;
                self.irq_count = 0;
                self.irq_asserted = false;
            }
            0xE => self.irq_count = (self.irq_count & 0xFF00) | i32::from(value),
            0xF => {
                self.irq_count = (self.irq_count & 0x00FF) | (i32::from(value) << 8);
                self.irq_enabled = true;
            }
            _ => {
                self.reg[addr as usize] = value;
                cart.mirroring = mirror_from_bit((self.reg[0xC] & 1) != 0);
            }
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_enabled {
            self.irq_count += 1;
            if self.irq_count > 0x10000 {
                self.irq_asserted = true;
                self.irq_enabled = false;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let bank = match addr >> 10 {
            0 => i32::from(self.reg[0] & 0xFE),
            1 => i32::from(self.reg[1] | 1),
            2 => i32::from(self.reg[2] & 0xFE),
            3 => i32::from(self.reg[3] | 1),
            4 => i32::from(self.reg[4]),
            5 => i32::from(self.reg[5]),
            6 => i32::from(self.reg[6]),
            _ => i32::from(self.reg[7]),
        };
        cart.chr
            .get((bank.rem_euclid(banks) * 1024) as usize | usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        w.write_bool(self.irq_enabled);
        w.write_i32(self.irq_count);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.irq_enabled = r.read_bool()?;
        self.irq_count = r.read_i32()?;
        self.irq_asserted = r.read_bool()?;
        Ok(())
    }
}
