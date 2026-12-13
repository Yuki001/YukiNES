//! Mapper 219 — UNL-A9746.
//!
//! Two outer registers
//! at `$5000`/`$5001` add PRG/CHR bank bits, and `$8002` holds the "scrambled"
//! mode that permutes the CHR and PRG register writes.

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

/// Mapper 219.
#[derive(Clone, Debug, Default)]
pub struct M219;

impl Mmc3Variant for M219 {
    // no WRAM on this board
    fn wram_enabled(&self) -> bool {
        false
    }

    fn read_wram(&self, _core: &Mmc3Core, _cart: &CartData, _addr: u16, _open_bus: u8) -> u8 {
        0xFF
    }

    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        let and = if (core.exp[0] & 0x40) != 0 { 0x0F } else { 0x1F };
        let or = ((i32::from(core.exp[0]) << 4) & 0x10) | (i32::from(core.exp[1]) & 0x20);
        (v & and) | (or & !and)
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        let and = if (core.exp[0] & 0x80) != 0 { 0x7F } else { 0xFF };
        let or = ((i32::from(core.exp[0]) << 4) & 0x80) | ((i32::from(core.exp[1]) << 3) & 0x100);
        (v & and) | (or & !and)
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn write_exp(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        // UNLA9746WriteOuter ($5000-$5FFF)
        core.exp[usize::from(addr & 1)] = value;
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        // UNLA9746Power
        core.exp[0] = 0x00;
        core.exp[1] = 0x20;
        core.exp[2] = 0x00;
    }

    fn cmd_write(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if (addr & 1) != 0 {
            // register data
            if (core.exp[2] & 0x20) == 0 {
                core.default_cmd_write(cart, addr, value); // scrambled mode inactive
                return;
            }
            if (0x08..=0x1F).contains(&core.bank_select) {
                // scrambled CHR register
                let index = ((core.bank_select - 8) >> 2) as usize;
                if (core.bank_select & 1) != 0 {
                    // LSB nibble
                    core.regs[index] = (core.regs[index] & !0x0F) | ((value >> 1) & 0x0F);
                } else {
                    // MSB nibble
                    core.regs[index] = (core.regs[index] & !0xF0) | ((value << 4) & 0xF0);
                }
            } else if (0x25..=0x26).contains(&core.bank_select) {
                // scrambled PRG register
                core.regs[(6 | (core.bank_select & 1)) as usize] = ((value >> 5) & 1)
                    | ((value >> 3) & 2)
                    | ((value >> 1) & 4)
                    | ((value << 1) & 8);
            }
            return;
        }
        // register index
        core.default_cmd_write(cart, addr, value);
        if (addr & 2) != 0 {
            core.exp[2] = value;
        }
    }
}
