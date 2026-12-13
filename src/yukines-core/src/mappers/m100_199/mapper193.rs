//! Mapper 193 — NTDEC Fighting Hero.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 193.
pub struct Mapper193 {
    reg: [u8; 8],
}

impl Mapper193 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper193 {
        // setmirror(mirror ^ 1) with mirror stuck at 0 -> always
        // vertical.
        cart.mirroring = Mirroring::Vertical;
        Mapper193 { reg: [0; 8] }
    }
}

impl Mapper for Mapper193 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    // the board has no WRAM; $6000-$6003 are the bank registers, the rest is
    // unmapped
    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0xFF
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x6000..=0x6003).contains(&addr) {
            self.reg[(addr & 3) as usize] = value;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let prg_banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = match addr {
            a if a < 0xA000 => i32::from(self.reg[3]),
            a if a < 0xC000 => 0xD,
            a if a < 0xE000 => 0xE,
            _ => 0xF,
        };
        cart.prg
            .get((bank.rem_euclid(prg_banks) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let prg_banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = match addr {
            a if a < 0xA000 => i32::from(self.reg[3]),
            a if a < 0xC000 => 0xD,
            a if a < 0xE000 => 0xE,
            _ => 0xF,
        };
        cart.prg
            .get((bank.rem_euclid(prg_banks) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        // registers only at $6000-$6003 (reached via cpu_write_wram)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let bank = match addr {
            a if a < 0x1000 => i32::from(self.reg[0] >> 2),
            a if a < 0x1800 => i32::from(self.reg[1] >> 1),
            _ => i32::from(self.reg[2] >> 1),
        };
        if addr < 0x1000 {
            let banks4 = i32::max(1, cart.chr.len() as i32 / 4096);
            return cart
                .chr
                .get((bank.rem_euclid(banks4) * 4096) as usize | usize::from(addr & 0xFFF))
                .copied()
                .unwrap_or(0);
        }

        let banks2 = i32::max(1, cart.chr.len() as i32 / 2048);
        let index = ((bank.rem_euclid(banks2) * 2 + i32::from((addr >> 10) & 1)) * 1024) as usize
            | usize::from(addr & 0x3FF);
        cart.chr.get(index).copied().unwrap_or(0)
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
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        Ok(())
    }
}
