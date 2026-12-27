//! `Transformer`: a
//! keyboard/tape adapter built around a plain NROM layout.
//!
//! The board exposes a 256-entry host keyboard matrix at `$5000-$5004`: the
//! last scancode change is latched (`bit 7` = release) and raises an IRQ, which
//! the adapter clears when the host reads `$5002`. `TransformerCycleCount` is
//! polled every 1000 CPU cycles, so the board asks for a per-cycle tick.

use super::{chr_byte, prg_byte};
use crate::mappers::common::mmc3::bank_mask;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::EmuError;

/// `Transformer` keyboard adapter with an MMC3-less fixed NROM layout.
#[derive(Clone, Debug)]
pub struct Transformer {
    /// `TransformerCycleCount`: polled every 1000 CPU cycles.
    cycle: i32,
    /// `TransformerChar`: last scancode seen, bit 7 = key release.
    key_char: u8,
    old_keys: [bool; 256],
    keys: [bool; 256],
    irq: bool,
}

impl Default for Transformer {
    fn default() -> Self {
        Transformer::new()
    }
}

impl Transformer {
    /// Creates the board.
    pub fn new() -> Transformer {
        Transformer {
            cycle: 0,
            key_char: 0,
            old_keys: [false; 256],
            keys: [false; 256],
            irq: false,
        }
    }

    fn poll(&mut self) {
        for index in 0..256 {
            if self.old_keys[index] != self.keys[index] {
                self.key_char = if self.old_keys[index] {
                    (index as u8) | 0x80
                } else {
                    index as u8
                };
                self.irq = true;
                self.old_keys = self.keys;
                break;
            }
        }
    }

    /// `setprg16(0x8000, 0)` / `setprg16(0xC000, ~0)`.
    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        if addr < 0xC000 {
            prg_byte(cart, usize::from(addr) - 0x8000)
        } else {
            let banks = i32::max(1, cart.prg.len() as i32 / 16384);
            let bank = bank_mask(banks) as usize;
            prg_byte(cart, bank * 16384 + (usize::from(addr) - 0xC000))
        }
    }

    /// `$5000-$5004` scancode/status read; `$5002` acknowledges the IRQ.
    fn read_key(&mut self, addr: u16, ack: bool) -> u8 {
        match addr & 3 {
            0 => self.key_char & 0x0F,
            1 => self.key_char >> 4,
            2 => {
                if ack {
                    self.irq = false;
                }
                0
            }
            _ => 0,
        }
    }
}

impl Mapper for Transformer {
    fn power_on(&mut self, _cart: &mut CartData) {
        *self = Self::new();
    }

    fn read_is_input_poll(&self, _cart: &CartData, addr: u16) -> bool {
        matches!(addr, 0x5000 | 0x5001 | 0x5004)
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.cycle += 1;
        if self.cycle >= 1000 {
            self.cycle -= 1000;
            self.poll();
        }
    }

    fn set_keyboard_key(&mut self, key: u8, pressed: bool) {
        self.keys[usize::from(key)] = pressed;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x8000 {
            return self.read_prg(cart, addr);
        }
        if (0x5000..=0x5004).contains(&addr) {
            return self.read_key(addr, true);
        }
        cart.wram
            .get(usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x8000 {
            return self.read_prg(cart, addr);
        }
        if (0x5000..=0x5004).contains(&addr) {
            return match addr & 3 {
                0 => self.key_char & 0x0F,
                1 => self.key_char >> 4,
                _ => 0,
            };
        }
        cart.wram
            .get(usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
        }
    }

    fn peek_cpu_exp(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if !(0x5000..=0x5004).contains(&addr) {
            return ctx.open_bus;
        }
        self.peek_cpu(cart, addr, ctx)
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if !(0x5000..=0x5004).contains(&addr) {
            return ctx.open_bus;
        }
        self.read_key(addr, true)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_byte(cart, usize::from(addr & 0x1FFF))
    }

    fn ppu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &PpuBusCtx) {}

    fn save_state(&self, w: &mut StateWriter) {
        w.write_i32(self.cycle);
        w.write_u8(self.key_char);
        w.write_bool(self.irq);
        for key in &self.old_keys {
            w.write_bool(*key);
        }
        for key in &self.keys {
            w.write_bool(*key);
        }
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> Result<(), EmuError> {
        self.cycle = r.read_i32()?;
        self.key_char = r.read_u8()?;
        self.irq = r.read_bool()?;
        for key in &mut self.old_keys {
            *key = r.read_bool()?;
        }
        for key in &mut self.keys {
            *key = r.read_bool()?;
        }
        Ok(())
    }
}
