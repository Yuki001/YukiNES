//! Mapper 188 — Karaoke Studio.
//!
//! The board decodes the microphone and its buttons in the WRAM window, and
//! has one write-only PRG latch and a flat 8 KiB CHR window.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn write_chr(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 188.
pub struct Mapper188 {
    latche: u8,
}

impl Mapper188 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper188 {
        Mapper188 { latche: 0 }
    }
}

impl Mapper for Mapper188 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn read_is_input_poll(&self, _cart: &CartData, addr: u16) -> bool {
        (0x6000..=0x7FFF).contains(&addr)
    }

    fn peek_cpu_wram(&self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        (ctx.open_bus & 0xF8) | (u8::from(ctx.mic_active) << 2) | (!ctx.pad1 & 3)
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            if self.latche != 0 {
                if (self.latche & 0x10) != 0 {
                    i32::from(self.latche & 7)
                } else {
                    i32::from(self.latche & 7) | 8
                }
            } else {
                7 + banks16 // ROM_size >> 4 == number of 16 KiB banks
            }
        } else {
            0x7
        };
        prg_page(cart, bank, 16384, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            if self.latche != 0 {
                if (self.latche & 0x10) != 0 {
                    i32::from(self.latche & 7)
                } else {
                    i32::from(self.latche & 7) | 8
                }
            } else {
                7 + banks16
            }
        } else {
            0x7
        };
        prg_page(cart, bank, 16384, addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.latche = value;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if cart.chr.is_empty() {
            return 0;
        }
        cart.chr[usize::from(addr & 0x1FFF) % cart.chr.len()]
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.latche);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latche = r.read_u8()?;
        Ok(())
    }
}
