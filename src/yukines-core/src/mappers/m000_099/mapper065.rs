//! Mapper 65 — IREM H3001 (CPU-cycle IRQ timer).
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

/// Mapper 65.
pub struct Mapper065 {
    preg: [u8; 2],
    creg: [u8; 8],
    reg: [u8; 2],
    irq_enable: u8,
    irq_count: u16,
    irq_reload: u16,
    irq_delay: u8,
    irq_asserted: bool,
}

impl Mapper065 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper065 {
        let mut board = Mapper065 {
            preg: [0, 1],
            creg: [0; 8],
            reg: [0; 2],
            irq_enable: 0,
            irq_count: 0,
            irq_reload: 0,
            irq_delay: 0,
            irq_asserted: false,
        };
        for (i, r) in board.creg.iter_mut().enumerate() {
            *r = i as u8;
        }
        board.update_mirror(cart);
        board
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = match self.reg[1] >> 6 {
            0 => Mirroring::Vertical,
            2 => Mirroring::Horizontal,
            _ => Mirroring::SingleLow,
        };
    }

    fn prg_bank(&self, addr: u16) -> i32 {
        let swap = (self.reg[0] & 0x80) != 0;
        if addr < 0xA000 {
            i32::from(if swap { 0xFE } else { self.preg[0] })
        } else if addr < 0xC000 {
            i32::from(self.preg[1])
        } else if addr < 0xE000 {
            i32::from(if swap { self.preg[0] } else { 0xFE })
        } else {
            0xFF
        }
    }
}

impl Mapper for Mapper065 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg8(cart, self.prg_bank(addr), addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg8(cart, self.prg_bank(addr), addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0xF000 {
            0x8000 => self.preg[0] = value,
            0xA000 => self.preg[1] = value,
            0x9000 => match addr & 7 {
                0 => self.reg[0] = value,
                1 => {
                    self.reg[1] = value;
                    self.update_mirror(cart);
                }
                3 => {
                    self.irq_enable = value & 0x80;
                    self.irq_asserted = false;
                }
                4 => {
                    self.irq_count = self.irq_reload;
                    self.irq_asserted = false;
                }
                5 => self.irq_reload = (self.irq_reload & 0x00FF) | (u16::from(value) << 8),
                6 => self.irq_reload = (self.irq_reload & 0xFF00) | u16::from(value),
                _ => {}
            },
            0xB000 => self.creg[usize::from(addr & 7)] = value,
            _ => {}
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
        if self.irq_delay != 0 {
            self.irq_delay -= 1;
            if self.irq_delay == 0 {
                self.irq_asserted = true;
            }
        }

        if self.irq_enable != 0 && self.irq_count != 0 {
            self.irq_count -= 1;
            if self.irq_count == 0 {
                self.irq_enable = 0;
                self.irq_delay = 1;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.preg);
        w.write_bytes(&self.creg);
        w.write_u8(self.reg[0]);
        w.write_u8(self.reg[1]);
        w.write_u8(self.irq_enable);
        w.write_u16(self.irq_count);
        w.write_u16(self.irq_reload);
        w.write_u8(self.irq_delay);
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
        self.reg[0] = r.read_u8()?;
        self.reg[1] = r.read_u8()?;
        self.irq_enable = r.read_u8()?;
        self.irq_count = r.read_u16()?;
        self.irq_reload = r.read_u16()?;
        self.irq_delay = r.read_u8()?;
        self.irq_asserted = r.read_bool()?;
        self.update_mirror(cart);
        Ok(())
    }
}
