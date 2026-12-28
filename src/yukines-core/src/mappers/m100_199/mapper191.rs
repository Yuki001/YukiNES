//! Mapper 191 — MMC3 variant with 2 KiB CHR RAM high banks.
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

/// Mapper 191.
#[derive(Clone, Debug)]
pub struct M191 {
    reg: u8,
    ram_select: bool,
}

impl M191 {
    /// Creates the board.
    pub fn new(cart: &CartData) -> M191 {
        M191 {
            reg: if cart.submapper == 1 { 0x00 } else { 0x03 },
            ram_select: false,
        }
    }

    fn fix_slot(&self, fixed_bank: i32) -> i32 {
        if self.reg & 3 == 3 {
            // The normal mode fixes the final 16 KiB even on 160 KiB images.
            fixed_bank
        } else {
            (fixed_bank & !6) | ((i32::from(self.reg) << 1) & 6)
        }
    }
}

impl Mmc3Variant for M191 {
    fn peek_prg_override(
        &self,
        core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if addr < 0x8000 {
            return None;
        }
        let banks = core.prg_banks8(cart);
        let bank = match addr {
            a if a < 0xA000 => {
                if (core.bank_select & 0x40) == 0 {
                    self.p_wrap(core, i32::from(core.regs[6]))
                } else {
                    self.fix_slot(banks - 2)
                }
            }
            a if a < 0xC000 => self.p_wrap(core, i32::from(core.regs[7])),
            a if a < 0xE000 => {
                if (core.bank_select & 0x40) == 0 {
                    self.fix_slot(banks - 2)
                } else {
                    self.p_wrap(core, i32::from(core.regs[6]))
                }
            }
            _ => self.fix_slot(banks - 1),
        };
        Some(prg_bank(cart, bank, 8192, addr))
    }

    fn c_wrap(&mut self, _core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        if (self.reg & 3) == 3 {
            self.ram_select = (v & 0x80) != 0;
            return v & 0x7F;
        }
        self.ram_select = false;
        (v & 0x7F) | 0x80
    }

    fn uses_chr_ram(&mut self, _core: &Mmc3Core, _bank: i32) -> bool {
        self.ram_select
    }

    fn cpu_write_override(
        &mut self,
        core: &mut Mmc3Core,
        cart: &mut CartData,
        addr: u16,
        value: u8,
    ) -> bool {
        if addr == 0x90AA {
            self.reg = value;
            return true;
        }
        if addr < 0xC000 {
            core.default_cmd_write(cart, addr, value);
        } else {
            core.irq_write(addr, value);
        }
        true
    }

    fn save_extra(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
        w.write_bool(self.ram_select);
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        self.ram_select = r.read_bool()?;
        Ok(())
    }
}
