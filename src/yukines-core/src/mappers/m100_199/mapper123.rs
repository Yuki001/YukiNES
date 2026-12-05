//! Mapper 123 — UNL-H2288 (MMC3 clone with command permutation).
//!
//! `$8000` command
//! writes run through the H2288 permutation table, `$5000-$5FFF` holds the outer
//! registers, and when `exp[0].6` is set the whole `$8000-$FFFF` window is
//! replaced by one 16 KiB/32 KiB outer page.

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

const M123_PERM: [u8; 8] = [0, 3, 1, 5, 6, 7, 2, 4]; // m114_perm

/// Mapper 123.
#[derive(Clone, Debug, Default)]
pub struct M123;

impl Mmc3Variant for M123 {
    // no WRAM on this board
    fn wram_enabled(&self) -> bool {
        false
    }

    fn read_wram(&mut self, _core: &Mmc3Core, _cart: &CartData, _addr: u16) -> u8 {
        0xFF // open bus
    }

    fn write_wram(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData, _addr: u16, _v: u8) {}

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn read_exp(&mut self, _core: &Mmc3Core, _cart: &CartData, _addr: u16) -> u8 {
        0xFF
    }

    fn write_exp(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        // $5000-$5FFF, decoded on A11
        if (addr & 0x800) != 0 {
            core.exp[usize::from(addr & 1)] = value;
        }
    }

    fn cpu_read_override(
        &mut self,
        core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if addr < 0x8000 {
            return None;
        }
        if (core.exp[0] & 0x40) != 0 {
            let bank = i32::from(core.exp[0] & 5)
                | (i32::from(core.exp[0] & 8) >> 2)
                | (i32::from(core.exp[0] & 0x20) >> 2);
            if (core.exp[0] & 2) != 0 {
                return Some(prg_page(cart, bank >> 1, 32768, addr));
            }
            return Some(prg_page(cart, bank, 16384, addr));
        }
        None
    }

    fn p_wrap(&self, _core: &Mmc3Core, v: i32) -> i32 {
        v & 0x3F // H2288PW else-branch
    }

    fn cmd_write(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        // hardware only remaps $8000-$9FFF; $A000-$BFFF keep plain MMC3 writes
        if addr < 0xA000 {
            match addr & 0x8001 {
                0x8000 => {
                    let v = (value & 0xC0) | M123_PERM[usize::from(value & 7)];
                    core.default_cmd_write(cart, 0x8000, v);
                }
                _ => core.default_cmd_write(cart, 0x8001, value),
            }
            return;
        }
        core.default_cmd_write(cart, addr, value);
    }
}
