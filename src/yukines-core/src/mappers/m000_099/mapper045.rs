//! Mapper 45 — Multicart with serial EXPREGS programming.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

/// Mapper 45.
#[derive(Clone, Debug)]
pub struct M45 {
    prg_len: usize,
    chr_len: usize,
}

impl M45 {
    /// Creates the board.
    pub fn new(cart: &CartData) -> M45 {
        M45 {
            prg_len: cart.prg.len(),
            chr_len: cart.chr.len(),
        }
    }

    fn prg_open_bus(&self, core: &Mmc3Core) -> bool {
        let prg = self.prg_len;
        (prg < 0x200000 && core.exp[5] == 1 && (core.exp[1] & 0x80) != 0)
            || (prg < 0x200000 && core.exp[5] == 2 && (core.exp[2] & 0x40) != 0)
            || (prg < 0x100000 && core.exp[5] == 3 && (core.exp[1] & 0x40) != 0)
            || (prg < 0x100000 && core.exp[5] == 4 && (core.exp[2] & 0x20) != 0)
    }
}

impl Mmc3Variant for M45 {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn peek_prg_override(
        &self,
        core: &Mmc3Core,
        _cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if addr >= 0x8000 && self.prg_open_bus(core) {
            return Some(0xFF);
        }
        None
    }

    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        let prg_and = !i32::from(core.exp[3]) & 0x3F;
        let prg_or = i32::from(core.exp[1]) | ((i32::from(core.exp[2]) << 2) & 0x300);
        (v & prg_and) | (prg_or & !prg_and)
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        if self.chr_len == 8192 {
            return v;
        }
        let chr_and = 0xFF >> (!core.exp[2] & 0xF);
        let chr_or = i32::from(core.exp[0]) | ((i32::from(core.exp[2]) << 4) & 0xF00);
        (v & chr_and) | (chr_or & !chr_and)
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if (core.exp[3] & 0x40) != 0 {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
            return;
        }
        core.exp[(core.exp[4] & 3) as usize] = value;
        core.exp[4] = (core.exp[4] + 1) & 3;
    }

    fn read_wram(&self, core: &Mmc3Core, cart: &CartData, addr: u16, _open_bus: u8) -> u8 {
        if (core.exp[3] & 0x40) != 0 {
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        0xFF
    }

    fn read_exp(&mut self, core: &Mmc3Core, _cart: &CartData, addr: u16) -> u8 {
        let open_bus = 0xFF;
        if addr < 0x5000 {
            return open_bus;
        }
        let mask = 1i32 << (core.exp[5] + 4);
        if (i32::from(addr) & (mask | (mask - 1))) != 0 {
            open_bus | 1
        } else {
            open_bus
        }
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
        core.exp[1] = 0;
        core.exp[3] = 0;
        core.exp[4] = 0;
        core.exp[5] = 0;
        core.exp[2] = 0x0F;
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
        core.exp[1] = 0;
        core.exp[3] = 0;
        core.exp[4] = 0;
        core.exp[2] = 0x0F;
        core.exp[5] = (core.exp[5] + 1) & 7;
    }
}
