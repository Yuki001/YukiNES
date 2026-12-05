//! Mapper 242 — Wai Xing Zhan Shi address latch.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn chr_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.chr.get(index).copied().unwrap_or(0)
}

fn write_chr_page(cart: &mut CartData, page: i32, size: usize, addr: u16, value: u8) {
    if !cart.chr_is_ram {
        return;
    }
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    if index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 242.
pub struct Mapper242 {
    latche: u16,
    dipswitch: u8,
    two_chips: bool,
    chr_writable: bool,
    submapper: u8,
}

impl Mapper242 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper242 {
        // M242TwoChips: PRG made of two 128KB chips
        let two_chips = (cart.prg.len() & 0x20000) != 0 && cart.prg.len() > 0x20000;
        Mapper242 {
            latche: 0,
            dipswitch: 0,
            two_chips,
            chr_writable: true,
            submapper: cart.submapper,
        }
    }

    fn sync_mirror(&self, cart: &mut CartData) {
        // setmirror(((latche >>1)&1)^1): bit1=0 -> vertical
        cart.mirroring = if ((self.latche >> 1) & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }
}

impl Mapper for Mapper242 {
    // Mapper242_Reset: advance DIP and return to menu
    fn reset(&mut self, cart: &mut CartData) {
        self.dipswitch = self.dipswitch.wrapping_add(1);
        self.dipswitch &= 31;
        self.latche = 0;
        self.sync_mirror(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // M242Read: latch bit8 set with zero low byte ORs the DIP into the address
        let addr = if addr >= 0x8000 && (self.latche & 0x0100) != 0 && (self.latche & 0x00FF) == 0 {
            addr | u16::from(self.dipswitch)
        } else {
            addr
        };

        let s = i32::from(self.latche & 1);
        let mut p = i32::from((self.latche >> 2) & 0x1F);
        let l = i32::from((self.latche >> 9) & 1);
        if self.two_chips {
            if (self.latche & 0x600) != 0 {
                p &= 0x1F; // first chip
            } else {
                p &= 0x07; // second chip
                p += 0x20;
            }
        }
        if ((self.latche >> 7) & 1) != 0 {
            if s != 0 {
                return prg_page(cart, p >> 1, 32768, addr);
            }
            return prg_page(cart, p, 16384, addr);
        }
        let (lo_bank, hi_bank) = if s != 0 {
            (
                p & 0x3E,
                if l != 0 { p | 7 } else { p & 0x38 },
            )
        } else {
            (p, if l != 0 { p | 7 } else { p & 0x38 })
        };
        if addr < 0xC000 {
            return prg_page(cart, lo_bank, 16384, addr);
        }
        prg_page(cart, hi_bank, 16384, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let s = i32::from(self.latche & 1);
        let mut p = i32::from((self.latche >> 2) & 0x1F);
        let l = i32::from((self.latche >> 9) & 1);
        if self.two_chips {
            if (self.latche & 0x600) != 0 {
                p &= 0x1F;
            } else {
                p &= 0x07;
                p += 0x20;
            }
        }
        if ((self.latche >> 7) & 1) != 0 {
            if s != 0 {
                return prg_page(cart, p >> 1, 32768, addr);
            }
            return prg_page(cart, p, 16384, addr);
        }
        let (lo_bank, hi_bank) = if s != 0 {
            (p & 0x3E, if l != 0 { p | 7 } else { p & 0x38 })
        } else {
            (p, if l != 0 { p | 7 } else { p & 0x38 })
        };
        if addr < 0xC000 {
            return prg_page(cart, lo_bank, 16384, addr);
        }
        prg_page(cart, hi_bank, 16384, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        // Latch_Init: any write in $8000-$FFFF latches the address
        self.latche = addr;
        // CHR-RAM write protection only used on multicarts (submapper > 0)
        self.chr_writable = (addr & 0x80) == 0 || self.submapper == 0;
        self.sync_mirror(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_page(cart, 0, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if self.chr_writable {
            write_chr_page(cart, 0, 8192, addr, value);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.latche);
        w.write_u8(self.dipswitch);
        w.write_bool(self.chr_writable);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latche = r.read_u16()?;
        self.dipswitch = r.read_u8()?;
        self.chr_writable = r.read_bool()?;
        self.sync_mirror(cart);
        Ok(())
    }
}
