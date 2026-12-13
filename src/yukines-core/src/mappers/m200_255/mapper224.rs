//! Mapper 224 — KT-008 / MINDKIDS (mapper 268 wiring).
//!
//! As used by the KT-008 board
//! (GPL-2.0+). The board re-implements the whole MMC3 PRG and CHR mapping on top
//! of the outer registers: `exp[0..3]` supply bank masks/offsets, `$A000` writes
//! hold the mirroring bit, and `$5000-$5FFF` programs the outer registers
//! (index 2 additionally masked by its own earlier value).
//!
//! Boards that carry CHR ROM and CHR RAM at once can overlay the RAM page when
//! `exp[4]` matches the raw CHR bank.

use crate::error::EmuResult;
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 224.
#[derive(Clone, Debug, Default)]
pub struct M224 {
    a000b: u8,
    has_chr_ram: bool,
}

impl M224 {
    /// Creates the board.
    pub fn new(cart: &CartData) -> M224 {
        M224 {
            a000b: 0,
            has_chr_ram: !cart.chr_is_ram && cart.chr_ram_size > 0,
        }
    }

    fn compute_prg_masks(core: &Mmc3Core) -> (i32, i32, i32) {
        let mask_mmc3 = (if (core.exp[3] & 0x10) != 0 { 0x00 } else { 0x0F })
            | (if (core.exp[0] & 0x40) != 0 { 0x00 } else { 0x10 })
            | (if (core.exp[1] & 0x80) != 0 { 0x00 } else { 0x20 })
            | (if (core.exp[1] & 0x40) != 0 { 0x40 } else { 0x00 })
            | (if (core.exp[1] & 0x20) != 0 { 0x80 } else { 0x00 });
        let mask_gnrom = if (core.exp[3] & 0x10) != 0 {
            if (core.exp[1] & 0x02) != 0 {
                0x03
            } else {
                0x01
            }
        } else {
            0x00
        };
        let mut offset = i32::from(core.exp[3] & 0x0E)
            | ((i32::from(core.exp[0]) << 4) & 0x0070)
            | ((i32::from(core.exp[1]) << 3) & 0x0080)
            | ((i32::from(core.exp[1]) << 6) & 0x0300)
            | ((i32::from(core.exp[0]) << 6) & 0x0C00)
            | ((!i32::from(core.exp[1]) << 12) & 0x1000);
        offset &= !(mask_mmc3 | mask_gnrom);
        (mask_mmc3, mask_gnrom, offset)
    }

    fn apply_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if (self.a000b & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn reset_outer(&mut self, cart: &mut CartData) {
        self.a000b = 0;
        self.apply_mirror(cart);
    }
}

impl Mmc3Variant for M224 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn peek_prg_override(
        &self,
        core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if addr < 0x8000 {
            return None;
        }
        let (mask_mmc3, mask_gnrom, offset) = Self::compute_prg_masks(core);
        let v = match addr {
            a if a < 0xA000 => {
                if (core.bank_select & 0x40) == 0 {
                    i32::from(core.regs[6])
                } else {
                    0xFE
                }
            }
            a if a < 0xC000 => i32::from(core.regs[7]),
            a if a < 0xE000 => {
                if (core.bank_select & 0x40) == 0 {
                    0xFE
                } else {
                    i32::from(core.regs[6])
                }
            }
            _ => 0xFF,
        };
        let bank = (v & mask_mmc3) | offset | ((i32::from(addr) >> 13) & mask_gnrom);
        let banks = core.prg_banks8(cart);
        let index = (bank.rem_euclid(banks) * 8192) as usize | usize::from(addr & 0x1FFF);
        Some(cart.prg.get(index).copied().unwrap_or(0))
    }

    fn map_chr_override(&mut self, core: &Mmc3Core, addr: u16) -> Option<(i32, bool)> {
        let slot = i32::from(addr >> 10);
        let phys = ((core.bank_select & 0x80) << 5) ^ (slot * 0x400);
        let raw = if phys < 0x1000 {
            let reg = i32::from(core.regs[usize::from((phys >> 11) as u8)]);
            if ((phys >> 10) & 1) != 0 {
                reg | 1
            } else {
                reg & !1
            }
        } else {
            i32::from(core.regs[(2 + ((phys - 0x1000) >> 10)) as usize])
        };
        let mask_mmc3 = if (core.exp[3] & 0x10) != 0 {
            0x00
        } else if (core.exp[0] & 0x80) != 0 {
            0x7F
        } else {
            0xFF
        };
        let mask_gnrom = if (core.exp[3] & 0x10) != 0 { 0x07 } else { 0x00 };
        let mut offset = ((i32::from(core.exp[0]) << 9) & 0xC00)
            | ((i32::from(core.exp[0]) << 4) & 0x380)
            | ((i32::from(core.exp[2]) << 3) & 0x078);
        offset &= !(mask_mmc3 | mask_gnrom);
        let bank = (raw & mask_mmc3) | offset | ((i32::from(addr) >> 10) & mask_gnrom);
        // Boards with both CHR ROM and RAM can select the RAM overlay.
        let ram = self.has_chr_ram
            && (core.exp[4] & 0x01) != 0
            && (raw & 0xFE) == (i32::from(core.exp[4]) & 0xFE);
        Some((bank, ram))
    }

    fn cmd_write(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if (addr & 0xE001) == 0xA000 {
            self.a000b = value;
            self.apply_mirror(cart);
            return;
        }
        core.default_cmd_write(cart, addr, value);
    }

    fn read_wram(&self, core: &Mmc3Core, cart: &CartData, addr: u16, _open_bus: u8) -> u8 {
        if (core.a001b & 0xA0) != 0 {
            cart.wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0)
        } else {
            0xFF // open bus
        }
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if ((core.a001b & 0x80) != 0 && (core.a001b & 0x40) == 0) || (core.a001b & 0x20) != 0 {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
        }
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn write_exp(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        if !(0x5000..=0x5FFF).contains(&addr) {
            return;
        }
        let index = usize::from(addr & 7);
        if (core.exp[3] & 0x80) == 0 || index == 2 {
            let mut v = value;
            if index == 2 {
                if (core.exp[2] & 0x80) != 0 {
                    v = (v & 0x0F) | (core.exp[2] & !0x0F);
                }
                v &= (((!core.exp[2]) >> 3) & 0xE) | 0xF1;
            }
            if index <= 5 {
                core.exp[index] = v;
            }
        }
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        core.exp = [0; 8];
        self.reset_outer(cart);
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        core.exp = [0; 8];
        self.reset_outer(cart);
    }

    fn on_state_loaded(&mut self, _core: &mut Mmc3Core, cart: &mut CartData) {
        // 224's mirror lives in a000b/exp[0], not in the core's a000b
        self.apply_mirror(cart);
    }

    fn save_extra(&self, w: &mut StateWriter) {
        w.write_u8(self.a000b);
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.a000b = r.read_u8()?;
        Ok(())
    }
}
