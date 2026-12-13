//! Mapper 190 — Magic Kid Googoo.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 190.
pub struct Mapper190 {
    preg: u8,
    creg: [u8; 4],
}

impl Mapper190 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper190 {
        // M190Power: setmirror(MI_V)
        cart.mirroring = Mirroring::Vertical;
        Mapper190 {
            preg: 0,
            creg: [0; 4],
        }
    }
}

impl Mapper for Mapper190 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            i32::from(self.preg)
        } else {
            0
        };
        cart.prg
            .get((bank.rem_euclid(banks16) * 16384) as usize | usize::from(addr & 0x3FFF))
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
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            i32::from(self.preg)
        } else {
            0
        };
        cart.prg
            .get((bank.rem_euclid(banks16) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
            return;
        }
        if addr < 0xA000 {
            self.preg = value & 7;
        } else if addr < 0xC000 {
            self.creg[(addr & 3) as usize] = value;
        } else if addr < 0xE000 {
            self.preg = 8 | (value & 7);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks2 = i32::max(1, cart.chr.len() as i32 / 2048);
        let bank = i32::from((addr >> 11) & 3);
        let v = (i32::from(self.creg[bank as usize]).rem_euclid(banks2)) * 2
            + i32::from((addr >> 10) & 1);
        cart.chr
            .get((v * 1024) as usize | usize::from(addr & 0x3FF))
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
        w.write_u8(self.preg);
        w.write_bytes(&self.creg);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.preg = r.read_u8()?;
        r.read_into(&mut self.creg)?;
        Ok(())
    }
}
