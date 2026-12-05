//! Mapper 134 — MMC3 with NROM/CNROM modes and a DIP switch (830717C).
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

/// Mapper 134.
#[derive(Clone, Debug, Default)]
pub struct M134 {
    dip: u8,
}

impl M134 {
    fn prg_and_or(core: &Mmc3Core) -> (i32, i32) {
        let prg_and = if (core.exp[1] & 0x04) != 0 { 0x0F } else { 0x1F };
        let prg_or = ((i32::from(core.exp[1]) << 4) & 0x30) | ((i32::from(core.exp[0]) << 2) & 0x40);
        (prg_and, prg_or)
    }
}

impl Mmc3Variant for M134 {
    fn wram_enabled(&self) -> bool {
        true
    }

    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        let (prg_and, prg_or) = Self::prg_and_or(core);
        (v & prg_and) | (prg_or & !prg_and)
    }

    fn cpu_read_override(
        &mut self,
        core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        // EXPREGS[0] bit 6 replaces PRG with the DIP value
        if addr >= 0x8000 && (core.exp[0] & 0x40) != 0 {
            return Some(self.dip);
        }
        if addr >= 0x8000 && (core.exp[1] & 0x80) != 0 {
            let (prg_and, prg_or) = Self::prg_and_or(core);
            let base6 = i32::from(core.regs[6]);
            let wide = (core.exp[1] & 0x08) != 0;
            let bank = match addr {
                a if a < 0xA000 => {
                    if wide {
                        base6 & !1
                    } else {
                        base6 & !3
                    }
                }
                a if a < 0xC000 => {
                    if wide {
                        (base6 & !1) | 1
                    } else {
                        (base6 & !3) | 1
                    }
                }
                a if a < 0xE000 => {
                    if wide {
                        base6 & !1
                    } else {
                        (base6 & !3) | 2
                    }
                }
                _ => {
                    if wide {
                        (base6 & !1) | 1
                    } else {
                        (base6 & !3) | 3
                    }
                }
            };
            let bank = (bank & prg_and) | (prg_or & !prg_and);
            return Some(prg_bank(cart, bank, 8192, addr));
        }
        None
    }

    fn c_wrap(&mut self, core: &Mmc3Core, phys: i32, v: i32) -> i32 {
        let chr_and = if (core.exp[1] & 0x40) != 0 { 0x7F } else { 0xFF };
        let chr_or =
            ((i32::from(core.exp[1]) << 3) & 0x180) | ((i32::from(core.exp[0]) << 4) & 0x200);
        let v = if (core.exp[0] & 0x08) != 0 {
            (i32::from(core.exp[2]) << 3) | ((phys >> 10) & 7)
        } else {
            v
        };
        (v & chr_and) | (chr_or & !chr_and)
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if (core.exp[0] & 0x80) == 0 {
            core.exp[usize::from(addr & 3)] = value;
        } else if (addr & 3) == 2 {
            core.exp[2] = (core.exp[2] & !3) | (value & 3);
        }
        let index = usize::from(addr & 0x1FFF);
        if index < cart.wram.len() {
            cart.wram[index] = value;
        }
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        // advance the DIP switch, clear EXPREGS
        self.dip = self.dip.wrapping_add(1);
        self.dip &= 15;
        core.exp[0] = 0;
        core.exp[1] = 0;
        core.exp[2] = 0;
        core.exp[3] = 0;
    }

    fn save_extra(&self, w: &mut StateWriter) {
        w.write_u8(self.dip);
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.dip = r.read_u8()?;
        Ok(())
    }
}
