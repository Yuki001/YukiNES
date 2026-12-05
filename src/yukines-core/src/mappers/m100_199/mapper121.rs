//! Mapper 121 — A9713-protected multicart.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant, positive_modulo};
use crate::rom::CartData;

fn prg_bank(cart: &CartData, bank: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (positive_modulo(bank, banks) * size as i32) as usize
        | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

const PROT_ARRAY: [u8; 4] = [0x83, 0x83, 0x42, 0x00];

/// Mapper 121.
#[derive(Clone, Debug)]
pub struct M121 {
    prg_len: usize,
    chr_len: usize,
}

impl M121 {
    /// Creates the board.
    pub fn new(cart: &CartData) -> M121 {
        M121 {
            prg_len: cart.prg.len(),
            chr_len: cart.chr.len(),
        }
    }

    fn sync(&mut self, core: &mut Mmc3Core) {
        match core.exp[5] & 0x3F {
            0x20 | 0x29 | 0x2B | 0x3C | 0x3F => {
                core.exp[7] = 1;
                core.exp[0] = core.exp[6];
            }
            0x26 => {
                core.exp[7] = 0;
                core.exp[0] = core.exp[6];
            }
            0x2C => {
                core.exp[7] = 1;
                if core.exp[6] != 0 {
                    core.exp[0] = core.exp[6];
                }
            }
            0x28 => {
                core.exp[7] = 0;
                core.exp[1] = core.exp[6];
            }
            0x2A => {
                core.exp[7] = 0;
                core.exp[2] = core.exp[6];
            }
            0x2F => {}
            _ => core.exp[5] = 0,
        }
    }
}

impl Mmc3Variant for M121 {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        (v & 0x1F) | ((i32::from(core.exp[3]) & 0x80) >> 2)
    }

    fn c_wrap(&mut self, core: &Mmc3Core, phys: i32, v: i32) -> i32 {
        if self.prg_len == self.chr_len {
            return v | ((i32::from(core.exp[3]) & 0x80) << 1);
        }
        if (phys & 0x1000) == ((core.bank_select & 0x80) << 5) {
            return v | 0x100;
        }
        v
    }

    fn cpu_read_override(
        &mut self,
        core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if (0xA000..0xE000).contains(&addr) && (core.exp[5] & 0x3F) != 0 {
            let bank = (if addr < 0xC000 {
                i32::from(core.exp[2])
            } else {
                i32::from(core.exp[1])
            }) | ((i32::from(core.exp[3]) & 0x80) >> 2);
            return Some(prg_bank(cart, bank, 8192, addr));
        }
        if addr >= 0xE000 && (core.exp[5] & 0x3F) != 0 {
            let bank = i32::from(core.exp[0]) | ((i32::from(core.exp[3]) & 0x80) >> 2);
            return Some(prg_bank(cart, bank, 8192, addr));
        }
        None
    }

    fn cmd_write(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 0xE003 {
            0x8000 => core.default_cmd_write(cart, addr, value),
            0x8001 => {
                core.exp[6] = ((value & 1) << 5)
                    | ((value & 2) << 3)
                    | ((value & 4) << 1)
                    | ((value & 8) >> 1)
                    | ((value & 0x10) >> 3)
                    | ((value & 0x20) >> 5);
                if core.exp[7] == 0 {
                    self.sync(core);
                }
                core.default_cmd_write(cart, addr, value);
            }
            0x8003 => {
                core.exp[5] = value;
                self.sync(core);
                core.default_cmd_write(cart, 0x8000, value);
            }
            _ => core.default_cmd_write(cart, addr, value),
        }
    }

    fn read_exp(&mut self, core: &Mmc3Core, _cart: &CartData, addr: u16) -> u8 {
        if (0x5000..=0x5FFF).contains(&addr) {
            core.exp[4]
        } else {
            0xFF
        }
    }

    fn write_exp(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        if !(0x5000..=0x5FFF).contains(&addr) {
            return;
        }
        core.exp[4] = PROT_ARRAY[(value & 3) as usize];
        if (addr & 0x5180) == 0x5180 {
            // A9713 multigame extension
            core.exp[3] = value;
        }
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[3] = 0x80;
        core.exp[5] = 0;
    }
}
