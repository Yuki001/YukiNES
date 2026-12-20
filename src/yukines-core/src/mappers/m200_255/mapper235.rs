//! Mapper 235 — 150-in-1 latch multicart with UNROM fallback mode.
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

/// Mapper 235.
pub struct Mapper235 {
    cmdreg: u16,
    unrom: bool,
    reg: u8,
    openbus: bool,
    mapped_bank: i32,
    mapped16: bool,
}

impl Mapper235 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper235 {
        Mapper235 {
            cmdreg: 0,
            unrom: false,
            reg: 0,
            openbus: false,
            mapped_bank: 0,
            mapped16: false,
        }
    }

    fn fixed_upper(&self, cart: &CartData) -> bool {
        cart.submapper == 1 && !self.unrom && self.cmdreg & 0x18 == 0x18
    }

    fn sync(&mut self, cart: &mut CartData) {
        if cart.submapper == 1 {
            self.openbus = false;
        }
        let banks32 = i32::max(1, cart.prg.len() as i32 / 32768);
        if self.unrom {
            self.mapped16 = true;
            self.mapped_bank = ((cart.prg.len() as i32 / 16384) & 0xC0) | (i32::from(self.reg) & 7);
            cart.mirroring = Mirroring::Vertical;
            return;
        }

        let bank = (i32::from(self.cmdreg & 0x300) >> 3) | (i32::from(self.cmdreg) & 0x1F);
        if (self.cmdreg & 0x400) != 0 {
            cart.mirroring = Mirroring::SingleLow;
        } else {
            cart.mirroring = if (self.cmdreg & 0x2000) == 0 {
                Mirroring::Vertical
            } else {
                Mirroring::Horizontal
            };
        }

        if bank >= banks32 {
            self.openbus = true;
            return; // hardware leaves the previous PRG mapping in place
        }

        self.mapped16 = (self.cmdreg & 0x800) != 0;
        self.mapped_bank = if self.mapped16 {
            (bank << 1) | (i32::from(self.cmdreg >> 12) & 1)
        } else {
            bank
        };
    }
}

impl Mapper for Mapper235 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.cmdreg = 0;
        self.reg = 0;
        self.unrom = cart.submapper == 1 && cart.prg.len() & 0x20000 != 0;
        self.openbus = false;
        self.mapped_bank = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.cmdreg = 0;
        self.reg = 0;
        if (cart.prg.len() & 0x20000) != 0 {
            self.unrom = !self.unrom;
        }
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let result = self.peek_cpu(cart, addr, ctx);
        if cart.submapper != 1 {
            self.openbus = false;
        }
        result
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0xC000 && self.fixed_upper(cart) {
            let bank = ((self.cmdreg >> 3) & 0x60) | (self.cmdreg & 0x1F);
            return prg_page(cart, i32::from((bank << 1) & !7), 16384, addr);
        }
        if self.openbus {
            return if cart.submapper == 1 {
                ctx.open_bus
            } else {
                0xFF
            };
        }
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        if self.unrom {
            if addr < 0xC000 {
                return prg_page(cart, self.mapped_bank, 16384, addr);
            }
            return prg_page(cart, (banks16 & 0xC0) | 7, 16384, addr);
        }
        if self.mapped16 {
            return prg_page(cart, self.mapped_bank, 16384, addr);
        }
        prg_page(cart, self.mapped_bank, 32768, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.cmdreg = addr;
        self.reg = value;
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_page(cart, 0, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.submapper == 1
            && !self.unrom
            && self.cmdreg & 0x2400 == 0x2000
            && !self.fixed_upper(cart)
        {
            return;
        }
        write_chr_page(cart, 0, 8192, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.cmdreg);
        w.write_bool(self.unrom);
        w.write_u8(self.reg);
        w.write_bool(self.openbus);
        w.write_i32(self.mapped_bank);
        w.write_bool(self.mapped16);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.cmdreg = r.read_u16()?;
        self.unrom = r.read_bool()?;
        self.reg = r.read_u8()?;
        self.openbus = r.read_bool()?;
        self.mapped_bank = r.read_i32()?;
        self.mapped16 = r.read_bool()?;
        self.sync(cart);
        Ok(())
    }
}
