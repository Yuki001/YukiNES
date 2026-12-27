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
        Self::with_submapper(cart, cart.submapper)
    }

    pub(crate) fn with_submapper(cart: &CartData, submapper: u8) -> Mapper242 {
        // Some boards use two PRG chips of unequal size.
        let two_chips = (cart.prg.len() & 0x20000) != 0 && cart.prg.len() > 0x20000;
        Mapper242 {
            latche: 0,
            dipswitch: 0,
            two_chips,
            chr_writable: true,
            submapper,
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
    fn power_on(&mut self, cart: &mut CartData) {
        self.dipswitch = 0;
        self.latche = 0;
        self.chr_writable = true;
        self.sync_mirror(cart);
    }

    // Return to the menu with the next pad setting.
    fn reset(&mut self, cart: &mut CartData) {
        self.dipswitch = self.dipswitch.wrapping_add(1);
        self.dipswitch &= 31;
        self.chr_writable = true;
        self.latche = 0;
        self.sync_mirror(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, mut addr: u16, ctx: &CpuBusCtx) -> u8 {
        let menu = self.latche & 0x01FF == 0x0100;
        let second_menu =
            self.two_chips && (self.latche & 0x03FF == 0x00C0 || self.latche & 0x0800 != 0);
        if menu || second_menu {
            match self.submapper {
                // Legacy images mix single games and multicarts. Keep the
                // original address-line behavior at the standard port.
                0 if menu => addr |= u16::from(self.dipswitch),
                // A two-position pad controls chip enable, leaving A0 intact.
                3 if self.dipswitch & 1 != 0 => return ctx.open_bus,
                3 => {}
                _ => {
                    let mask = if self.submapper == 2 { 0x1F } else { 0x0F };
                    addr = (addr & !mask) | (u16::from(self.dipswitch) & mask);
                }
            }
        }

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
