//! Mapper 126 — 12-in-1 multicart (TEC9719).
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].
//!
//! This module also owns the legacy-dump CHR fix used by the board's
//! constructor ([`apply_old_dump_chr_fix`], [`compute_rom_crc`]).

use crate::error::EmuResult;
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant, positive_modulo};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_bank(cart: &CartData, bank: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (positive_modulo(bank, banks) * size as i32) as usize
        | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

/// CRC-32 (reflected, init `0xFFFF_FFFF`, final xor) over PRG then CHR.
pub fn compute_rom_crc(prg: &[u8], chr: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &value in prg.iter().chain(chr.iter()) {
        crc ^= u32::from(value);
        for _ in 0..8 {
            crc = if (crc & 1) != 0 {
                0xEDB8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Early mapper 126 dumps have CHR A18 inverted in each 512 KiB half. Their
/// CRCs and byte swaps for legacy Mapper 126 dump compatibility.
pub fn apply_old_dump_chr_fix(chr: &mut [u8], rom_crc: u32) -> bool {
    if !matches!(rom_crc, 0xEAD8_0031 | 0x6FCB_C309) || chr.len() < 0x100000 {
        return false;
    }
    swap_blocks(chr, 0x00000, 0x40000, 0x40000);
    swap_blocks(chr, 0x80000, 0xC0000, 0x40000);
    true
}

/// Applies [`apply_old_dump_chr_fix`] to a cartridge's CHR ROM.
pub fn apply_old_dump_chr_fix_cart(cart: &mut CartData) -> bool {
    if cart.chr_is_ram {
        return false;
    }
    let crc = compute_rom_crc(&cart.prg, &cart.chr);
    apply_old_dump_chr_fix(&mut cart.chr, crc)
}

fn swap_blocks(chr: &mut [u8], a: usize, b: usize, size: usize) {
    for i in 0..size {
        chr.swap(a + i, b + i);
    }
}
/// Mapper 126.
#[derive(Clone, Debug)]
pub struct M126 {
    submapper: u8,
    sl0: i32,
}

impl M126 {
    /// Creates the board (applying the legacy old-dump CHR fix when needed
    /// constructor does).
    pub fn new(cart: &mut CartData) -> M126 {
        apply_old_dump_chr_fix_cart(cart);
        M126 {
            submapper: cart.submapper,
            sl0: 0,
        }
    }

    fn get_mmc3_bank(&self, core: &Mmc3Core, bank: i32) -> i32 {
        let mut bank = bank;
        if (bank & 1) == 0 && (core.bank_select & 0x40) != 0 {
            bank ^= 2;
        }
        if (bank & 2) != 0 {
            0xFE | (bank & 1)
        } else {
            i32::from(core.regs[(6 | (bank & 1)) as usize])
        }
    }

    fn prg_and_or(&self, core: &Mmc3Core) -> (i32, i32) {
        let mut prg_and = if (core.exp[0] & 0x40) != 0 { 0x0F } else { 0x1F };
        let mut prg_or = ((i32::from(core.exp[0]) << 4 & 0x70)
            | ((i32::from(core.exp[0]) ^ 0x20) << 3 & 0x180))
            & !prg_and;
        if self.submapper == 1 {
            prg_or = (prg_or & 0x7F) | ((prg_or >> 1) & 0x80);
        }
        if self.submapper == 2 {
            prg_or = (prg_or & 0x7F) | ((i32::from(core.exp[1]) << 5) & 0x80);
        }
        if self.submapper == 3 && (core.exp[0] & 0x04) != 0 {
            prg_and &= !0x02;
            prg_or |= if (core.exp[0] & 0x20) != 0 { 0x00 } else { 0x02 };
        }
        (prg_and, prg_or)
    }
}

impl Mmc3Variant for M126 {
    fn peek_prg_override(
        &self,
        core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if addr < 0x8000 {
            return Some(
                cart.wram
                    .get(usize::from(addr & 0x1FFF))
                    .copied()
                    .unwrap_or(0),
            );
        }
        // readPRG: EXPREGS[1] bit 0 replaces A0 with the SL0 input
        let addr = if (core.exp[1] & 1) != 0 {
            (addr & !1) | ((self.sl0 & 1) as u16)
        } else {
            addr
        };
        let (prg_and, prg_or) = self.prg_and_or(core);
        let a = i32::from((addr >> 13) & 3);
        let ct3 = i32::from(core.exp[3]);
        let sel = if (ct3 & 0x0D) == 0x0D {
            2
        } else if (ct3 & 0x01) != 0 {
            0
        } else {
            3
        };
        let mut v = self.get_mmc3_bank(core, a & sel);
        if (ct3 & 0x08) != 0 {
            v = match ct3 & 0x03 {
                0 => (v & 3) | ((v << 1) & !3),
                1 => (a & 3) | ((v << 1) & !1),
                2 => (v & 3) | ((v << 2) & !3),
                _ => (a & 3) | ((v << 2) & !3),
            };
        } else if (ct3 & 0x01) != 0 {
            v = (a & 1) | (v & !1);
            if (ct3 & 0x02) != 0 {
                v = (a & 2) | (v & !2);
            }
        }
        v = (v & prg_and) | (prg_or & !prg_and);
        Some(prg_bank(cart, v, 8192, addr))
    }

    fn c_wrap(&mut self, core: &Mmc3Core, phys: i32, v: i32) -> i32 {
        let mut chr_and = if (core.exp[0] & 0x80) != 0 { 0x7F } else { 0xFF };
        // mapper 126: reverseCHR_A18_A19 = 1
        let mut chr_or = ((i32::from(core.exp[0]) << 4 & 0x080)
            | ((i32::from(core.exp[0]) ^ 0x20) << 3 & 0x100)
            | (i32::from(core.exp[0]) << 5 & 0x200))
            & !chr_and;
        if self.submapper == 3 && (core.exp[0] & 0x04) != 0 {
            chr_and &= !0x10;
            chr_or |= if (core.exp[0] & 0x20) != 0 { 0x00 } else { 0x10 };
        }
        if (core.exp[3] & 0x10) != 0 {
            // CNROM mode: the 8KB inner CHR bank comes from outer register 2
            let c8 = (i32::from(core.exp[2]) & (chr_and >> 3)) | ((chr_or & !chr_and) >> 3);
            return c8 * 8 + (phys >> 10);
        }
        (v & chr_and) | chr_or
    }

    fn after_cmd_write(&mut self, core: &Mmc3Core, cart: &mut CartData, addr: u16) {
        // wrapPRG re-applies mirroring after $8000 writes (ANROM depends on
        // register 6)
        if (addr & 0xE000) == 0x8000 {
            let value = core.a000b;
            if (core.exp[3] & 0x20) != 0 {
                // ANROM: single screen from inner PRG bank bit 4
                cart.mirroring = if (core.regs[6] & 0x10) != 0 {
                    Mirroring::SingleHigh
                } else {
                    Mirroring::SingleLow
                };
            } else if (core.exp[1] & 0x02) != 0 {
                cart.mirroring = match value & 3 {
                    0 => Mirroring::Vertical,
                    1 => Mirroring::Horizontal,
                    2 => Mirroring::SingleLow,
                    _ => Mirroring::SingleHigh,
                };
            } else {
                core.set_mirroring(cart, value);
            }
        }
    }

    fn cpu_write_override(
        &mut self,
        core: &mut Mmc3Core,
        cart: &mut CartData,
        addr: u16,
        value: u8,
    ) -> bool {
        if (core.exp[3] & 0x09) == 0x09 {
            // UNROM/ANROM modes: all writes act as $8000/$8001 writes
            let na = 0x8000 | ((if (core.exp[3] & 0x08) != 0 {
                1
            } else {
                addr
            }) & 1);
            if na < 0xC000 {
                core.default_cmd_write(cart, na, value);
            } else {
                core.irq_write(na, value);
            }
        } else if addr < 0xC000 {
            core.default_cmd_write(cart, addr, value);
        } else {
            core.irq_write(addr, value);
        }
        if (addr & 0xE000) == 0x8000 {
            let a000b = core.a000b;
            let exp3 = core.exp[3];
            let exp1 = core.exp[1];
            let reg6 = core.regs[6];
            if (exp3 & 0x20) != 0 {
                cart.mirroring = if (reg6 & 0x10) != 0 {
                    Mirroring::SingleHigh
                } else {
                    Mirroring::SingleLow
                };
            } else if (exp1 & 0x02) != 0 {
                cart.mirroring = match a000b & 3 {
                    0 => Mirroring::Vertical,
                    1 => Mirroring::Horizontal,
                    2 => Mirroring::SingleLow,
                    _ => Mirroring::SingleHigh,
                };
            } else {
                core.set_mirroring(cart, a000b);
            }
        }
        true
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        let index = usize::from(addr & 0x1FFF);
        if index < cart.wram.len() {
            cart.wram[index] = value;
        }
        if (addr & 3) == 2 {
            // CNROM bank latch with enable/lock bits
            let mut latch_mask: i32 = 0xFF;
            if (core.exp[2] & 0x80) != 0 {
                latch_mask &= !0xF0;
            }
            latch_mask &= !((i32::from(core.exp[2]) >> 3) & 0x0E);
            let mask = latch_mask as u8;
            core.exp[2] = (core.exp[2] & !mask) | (value & mask);
        } else if (core.exp[3] & 0x80) == 0 {
            core.exp[usize::from(addr & 3)] = value;
            if (addr & 1) != 0 {
                let value = core.a000b;
                if (core.exp[3] & 0x20) != 0 {
                    cart.mirroring = if (core.regs[6] & 0x10) != 0 {
                        Mirroring::SingleHigh
                    } else {
                        Mirroring::SingleLow
                    };
                } else if (core.exp[1] & 0x02) != 0 {
                    cart.mirroring = match value & 3 {
                        0 => Mirroring::Vertical,
                        1 => Mirroring::Horizontal,
                        2 => Mirroring::SingleLow,
                        _ => Mirroring::SingleHigh,
                    };
                } else {
                    core.set_mirroring(cart, value);
                }
            }
        }
    }

    fn on_power_on(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData) {
        self.sl0 = 0;
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        // reset(): cycle the SL0 DIP input, clear the outer registers
        self.sl0 ^= 1;
        core.exp[0] = 0;
        core.exp[1] = 0;
        core.exp[2] = 0;
        core.exp[3] = 0;
    }

    fn save_extra(&self, w: &mut StateWriter) {
        w.write_i32(self.sl0);
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.sl0 = r.read_i32()?;
        Ok(())
    }
}
