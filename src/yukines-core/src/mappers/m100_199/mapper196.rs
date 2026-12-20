//! Mapper 196 — MMC3 register selects driven by different CPU address lines.
//! The MRCM board uses a separate PRG latch in the RAM window.

use crate::mappers::common::mmc3::{positive_modulo, Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

fn prg_bank(cart: &CartData, bank: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (positive_modulo(bank, banks) * size as i32) as usize
        | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

/// Mapper 196.
#[derive(Clone, Debug, Default)]
pub struct M196;

impl M196 {
    fn remap(addr: u16, submapper: u8) -> u16 {
        let bit = match submapper {
            1 | 3 => (addr >> 1) & 1,
            2 => (addr >> 2) & 1,
            _ => u16::from(addr & 0xE != 0) ^ (addr & 1),
        };
        (addr & 0xF000) | bit
    }
}

impl Mmc3Variant for M196 {
    fn dip_at_5000(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn read_wram(&self, _core: &Mmc3Core, cart: &CartData, _addr: u16, open_bus: u8) -> u8 {
        if cart.submapper == 0 {
            0xFF
        } else {
            open_bus
        }
    }

    fn peek_prg_override(&self, core: &Mmc3Core, cart: &CartData, addr: u16) -> Option<u8> {
        if addr >= 0x8000 && (cart.submapper == 3 || (cart.submapper == 0 && core.exp[0] != 0)) {
            return Some(prg_bank(cart, i32::from(core.exp[1]), 32768, addr));
        }
        None
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if cart.submapper == 3 {
            core.exp[1] = value >> 4;
        } else if cart.submapper == 0 && addr <= 0x6FFF {
            core.exp[0] = 1;
            core.exp[1] = (value & 0xF) | (value >> 4);
        }
    }

    fn cpu_write_override(
        &mut self,
        core: &mut Mmc3Core,
        cart: &mut CartData,
        addr: u16,
        value: u8,
    ) -> bool {
        let na = Self::remap(addr, cart.submapper);
        if na < 0xC000 {
            core.default_cmd_write(cart, na, value);
        } else {
            core.irq_write(na, value);
        }
        true
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        if matches!(cart.submapper, 1..=3) {
            core.ax5202p = Some(Default::default());
            core.a000b = 0;
            core.set_mirroring(cart, 0);
        }
        core.exp[0] = 0;
        core.exp[1] = 0;
    }
}
