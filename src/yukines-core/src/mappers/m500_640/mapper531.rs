//! LittleCom PC-95. The outer PRG latches follow CPU windows even when
//! the AX5202P swaps its R6 and second-to-last bank.
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

pub struct LittleCom;

impl Mmc3Variant for LittleCom {
    fn wram_enabled(&self) -> bool {
        true
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _: &mut CartData) {
        core.exp[..2].fill(0xe0);
    }

    fn write_exp(&mut self, core: &mut Mmc3Core, _: &mut CartData, addr: u16, value: u8) {
        if matches!(addr, 0x4c00 | 0x4c01) {
            core.exp[usize::from(addr & 1)] = value & 0xe0;
        }
    }

    fn peek_prg_override(&self, core: &Mmc3Core, cart: &CartData, addr: u16) -> Option<u8> {
        let slot = usize::from(addr >> 13 & 3);
        let swap = (core.bank_select & 0x40) != 0;
        let inner = match slot {
            0 if !swap => core.regs[6],
            1 => core.regs[7],
            2 if swap => core.regs[6],
            3 => 31,
            _ => 30,
        };
        let outer = if slot < 2 { core.exp[slot] } else { 0xe0 };
        Some(cart.read_prg_bank(
            i32::from(outer | (inner & 31)),
            8192,
            usize::from(addr & 8191),
        ))
    }

    fn cpu_read_override(&mut self, core: &Mmc3Core, cart: &CartData, addr: u16) -> Option<u8> {
        self.peek_prg_override(core, cart, addr)
    }
}
