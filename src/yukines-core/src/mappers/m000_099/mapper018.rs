//! Mapper 18 — Jaleco SS88006.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg8(cart: &CartData, bank: i32, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / 8192);
    let b = bank.rem_euclid(banks);
    cart.prg
        .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
        .copied()
        .unwrap_or(0)
}

/// Mapper 18.
pub struct Mapper018 {
    preg: [u8; 4],
    creg: [u8; 8],
    mirr: u8,
    irq_a: u8,
    irq_count: i32,
    irq_latch: i32,
    irq_asserted: bool,
}

impl Mapper018 {
    /// Creates the board (M18Power).
    pub fn new(cart: &mut CartData) -> Mapper018 {
        let board = Mapper018 {
            preg: [0, 1, 0xFE, 0], // $9002 disables WRAM at power-on
            creg: [0; 8],
            mirr: 0,
            irq_a: 0,
            irq_count: 0,
            irq_latch: 0,
            irq_asserted: false,
        };
        board.update_mirror(cart);
        board
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = match self.mirr & 3 {
            0 => Mirroring::Horizontal,
            1 => Mirroring::Vertical,
            2 => Mirroring::SingleLow,
            _ => Mirroring::SingleHigh,
        };
    }
}

impl Mapper for Mapper018 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        // Only the fully writable mode can use the bus's direct WRAM path.
        self.preg[3] & 3 == 3
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.preg[3] & 1 != 0 {
            cart.wram[usize::from(addr & 0x1FFF)]
        } else {
            ctx.open_bus
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = if addr < 0xA000 {
            i32::from(self.preg[0])
        } else if addr < 0xC000 {
            i32::from(self.preg[1])
        } else if addr < 0xE000 {
            i32::from(self.preg[2])
        } else {
            -1 // ~0 -> last 8 KiB
        };
        prg8(cart, bank, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = if addr < 0xA000 {
            i32::from(self.preg[0])
        } else if addr < 0xC000 {
            i32::from(self.preg[1])
        } else if addr < 0xE000 {
            i32::from(self.preg[2])
        } else {
            -1
        };
        prg8(cart, bank, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0xA000 {
            // M18WritePrg: nibble-wide PRG bank registers
            let i = usize::from(((addr >> 1) & 1) | ((addr - 0x8000) >> 11));
            let shift = (addr & 1) << 2;
            self.preg[i] = (self.preg[i] & (0xF0 >> shift)) | ((value & 0xF) << shift);
        } else if addr < 0xE000 {
            // M18WriteChr: nibble-wide CHR bank registers
            let i = usize::from(((addr >> 1) & 1) | ((addr - 0xA000) >> 11));
            let shift = (addr & 1) << 2;
            self.creg[i] = (self.creg[i] & (0xF0 >> shift)) | ((value & 0xF) << shift);
        } else {
            // M18WriteIRQ
            match addr & 0xF003 {
                0xE000 => self.irq_latch = (self.irq_latch & 0xFFF0) | i32::from(value & 0x0F),
                0xE001 => {
                    self.irq_latch = (self.irq_latch & 0xFF0F) | (i32::from(value & 0x0F) << 4);
                }
                0xE002 => {
                    self.irq_latch = (self.irq_latch & 0xF0FF) | (i32::from(value & 0x0F) << 8);
                }
                0xE003 => {
                    self.irq_latch = (self.irq_latch & 0x0FFF) | (i32::from(value & 0x0F) << 12);
                }
                0xF000 => {
                    self.irq_count = self.irq_latch;
                    self.irq_asserted = false;
                }
                0xF001 => {
                    self.irq_a = value & 0x0F;
                    self.irq_asserted = false;
                }
                0xF002 => {
                    self.mirr = value & 3;
                    self.update_mirror(cart);
                }
                _ => {} // $F003 is the speech control port.
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let b = i32::from(self.creg[usize::from(addr >> 10)]).rem_euclid(banks);
        cart.chr
            .get((b * 1024) as usize | usize::from(addr & 0x3FF))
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

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_a & 1 == 0 {
            return;
        }
        // The narrowest selected width wins. Upper nibbles retain their value.
        let mask = match self.irq_a & 0x0E {
            0 => 0xFFFF,
            2 => 0x0FFF,
            4 | 6 => 0x00FF,
            _ => 0x000F,
        };
        let count = self.irq_count.wrapping_sub(1) & mask;
        self.irq_count = (self.irq_count & !mask) | count;
        if count == 0 {
            self.irq_asserted = true;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.preg);
        w.write_bytes(&self.creg);
        w.write_u8(self.mirr);
        w.write_u8(self.irq_a);
        w.write_i32(self.irq_count);
        w.write_i32(self.irq_latch);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.preg)?;
        r.read_into(&mut self.creg)?;
        self.mirr = r.read_u8()?;
        self.irq_a = r.read_u8()?;
        self.irq_count = r.read_i32()?;
        self.irq_latch = r.read_i32()?;
        self.irq_asserted = r.read_bool()?;
        self.update_mirror(cart);
        Ok(())
    }
}
