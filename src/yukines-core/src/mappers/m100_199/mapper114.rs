//! Mapper 114 — Scrambled bank select plus EXPREGS PRG modes.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::error::EmuResult;
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant, positive_modulo};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_bank(cart: &CartData, bank: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (positive_modulo(bank, banks) * size as i32) as usize
        | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

const M114_PERM: [u8; 8] = [0, 3, 1, 5, 6, 7, 2, 4];
const BOOGERMAN_PERM: [u8; 8] = [0, 2, 5, 3, 6, 1, 7, 4];

/// Mapper 114.
#[derive(Clone, Debug)]
pub struct M114 {
    boogerman: bool,
    cmdin: bool,
}

impl M114 {
    /// Creates the board.
    pub fn new(cart: &CartData) -> M114 {
        let boogerman = if cart.nes2 {
            cart.submapper == 1
        } else {
            // Boogerman fallback for iNES 1.0 dumps
            matches!(cart.rom_crc32, 0x80EB_1839 | 0x071E_4EE8)
        };
        M114 {
            boogerman,
            cmdin: false,
        }
    }
}

impl Mmc3Variant for M114 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn read_wram(&self, _core: &Mmc3Core, _cart: &CartData, _addr: u16, _open_bus: u8) -> u8 {
        0xFF
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        if (addr & 1) != 0 {
            core.exp[1] = value;
        } else {
            core.exp[0] = value;
        }
    }

    fn peek_prg_override(
        &self,
        core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if addr >= 0x8000 && (core.exp[0] & 0x80) != 0 {
            if (core.exp[0] & 0x20) != 0 {
                return Some(prg_bank(
                    cart,
                    (i32::from(core.exp[0]) & 0x0F) >> 1,
                    32768,
                    addr,
                ));
            }
            return Some(prg_bank(cart, i32::from(core.exp[0]) & 0x0F, 16384, addr));
        }
        None
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        v | ((i32::from(core.exp[1]) & 1) << 8)
    }

    fn cpu_write_override(
        &mut self,
        core: &mut Mmc3Core,
        cart: &mut CartData,
        addr: u16,
        value: u8,
    ) -> bool {
        if self.boogerman {
            match addr & 0xE001 {
                0x8001 => {
                    if self.cmdin {
                        core.default_cmd_write(cart, 0x8001, value);
                        self.cmdin = false;
                    }
                }
                0xA000 => {
                    let v = (value & 0xC0) | BOOGERMAN_PERM[(value & 7) as usize];
                    core.default_cmd_write(cart, 0x8000, v);
                    self.cmdin = true;
                }
                0xC000 => core.default_cmd_write(cart, 0xA000, value),
                0xA001 => core.irq_reload = true,
                0xC001 => core.irq_latch = value,
                0xE000 => {
                    core.irq_asserted = false;
                    core.irq_enabled = false;
                }
                0xE001 => core.irq_enabled = true,
                _ => {}
            }
        } else {
            match addr & 0xE001 {
                0x8001 => core.default_cmd_write(cart, 0xA000, value),
                0xA000 => {
                    let v = (value & 0xC0) | M114_PERM[(value & 7) as usize];
                    core.default_cmd_write(cart, 0x8000, v);
                    self.cmdin = true;
                }
                0xC000 => {
                    if self.cmdin {
                        core.default_cmd_write(cart, 0x8001, value);
                        self.cmdin = false;
                    }
                }
                0xA001 => core.irq_latch = value,
                0xC001 => core.irq_reload = true,
                0xE000 => {
                    core.irq_asserted = false;
                    core.irq_enabled = false;
                }
                0xE001 => core.irq_enabled = true,
                _ => {}
            }
        }
        true
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
        core.exp[1] = 0;
        self.cmdin = false;
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
        core.exp[1] = 0;
        self.cmdin = false;
    }

    fn save_extra(&self, w: &mut StateWriter) {
        w.write_bool(self.cmdin);
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.cmdin = r.read_bool()?;
        Ok(())
    }
}
