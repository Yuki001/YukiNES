//! Mapper 236 — 60-260-in-1 latch.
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

/// Mapper 236.
pub struct Mapper236 {
    reg: [u8; 2],
    dip: u8,
    chr_ram_variant: bool,
}

impl Mapper236 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper236 {
        Mapper236 {
            reg: [0; 2],
            dip: 0,
            // chrramvariant = CHRRomSize == 0
            chr_ram_variant: cart.chr_is_ram,
        }
    }

    fn update_mirror(&self, cart: &mut CartData) {
        // setmirror((reg[0] >>5 &1) ^1): bit5=0 -> vertical
        cart.mirroring = if ((self.reg[0] >> 5) & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn prg(&self) -> i32 {
        if self.chr_ram_variant {
            i32::from(self.reg[1] & 7) | (i32::from(self.reg[0]) << 3)
        } else {
            i32::from(self.reg[1] & 0x0F)
        }
    }
}

impl Mapper for Mapper236 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        // soft reset returns to menu and advances DIP (M236Reset)
        self.dip = self.dip.wrapping_add(1);
        self.reg = [0; 2];
        self.update_mirror(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // M236Read: mode 1 replaces the low address nibble with the DIP value
        let addr = if ((self.reg[1] >> 4) & 3) == 1 {
            (addr & !0x0F) | u16::from(self.dip & 0x0F)
        } else {
            addr
        };
        let prg = self.prg();
        match (self.reg[1] >> 4) & 3 {
            0 | 1 => {
                if addr < 0xC000 {
                    prg_page(cart, prg, 16384, addr)
                } else {
                    prg_page(cart, prg | 7, 16384, addr)
                }
            }
            2 => prg_page(cart, prg >> 1, 32768, addr),
            _ => prg_page(cart, prg, 16384, addr),
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let prg = self.prg();
        match (self.reg[1] >> 4) & 3 {
            0 | 1 => {
                if addr < 0xC000 {
                    prg_page(cart, prg, 16384, addr)
                } else {
                    prg_page(cart, prg | 7, 16384, addr)
                }
            }
            2 => prg_page(cart, prg >> 1, 32768, addr),
            _ => prg_page(cart, prg, 16384, addr),
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        // M236WriteReg: reg[A >>14 &1] = A &0xFF (value comes from the ADDRESS)
        if addr >= 0x8000 {
            self.reg[usize::from((addr >> 14) & 1)] = (addr & 0xFF) as u8;
            self.update_mirror(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let chr = if self.chr_ram_variant {
            0
        } else {
            i32::from(self.reg[0] & 0x0F)
        };
        chr_page(cart, chr, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr_page(cart, 0, 8192, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        w.write_u8(self.dip);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.dip = r.read_u8()?;
        self.update_mirror(cart);
        Ok(())
    }
}
