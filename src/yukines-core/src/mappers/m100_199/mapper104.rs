//! Mapper 104 — PC10-style board with 8 KiB WRAM and 16 KiB PRG banking.
//!
//! Power-on forces vertical
//! mirroring; `$C000-$FFFF` replaces the low nibble of the first 16 KiB bank
//! and `$8000-$9FFF` with bit 3 set supplies the high nibble for both banks.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 104.
pub struct Mapper104 {
    preg: [u8; 2],
}

impl Mapper104 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper104 {
        cart.mirroring = Mirroring::Vertical; // M104Power: setmirror(MI_V)
        Mapper104 { preg: [0, 0x0F] }
    }
}

impl Mapper for Mapper104 {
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
            i32::from(self.preg[0])
        } else {
            i32::from(self.preg[1])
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
            i32::from(self.preg[0])
        } else {
            i32::from(self.preg[1])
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
        if addr >= 0xC000 {
            // M104WritePreg covers $C000-$FFFF
            self.preg[0] = (self.preg[0] & 0x70) | (value & 0x0F);
        } else if addr < 0xA000 && (value & 8) != 0 {
            self.preg[0] = ((value << 4) & 0x70) | (self.preg[0] & 0x0F);
            self.preg[1] = ((value << 4) & 0x70) | 0x0F;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        cart.chr
            .get(usize::from(addr & 0x1FFF))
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
        w.write_bytes(&self.preg);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.preg)?;
        Ok(())
    }
}
