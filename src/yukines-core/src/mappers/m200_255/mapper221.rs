//! Mapper 221 — UNL-N625092.
//!
//! Writes in the two 16 KiB windows latch the outer and inner addresses.
//! The menu reads its selection pads at `$6000-$7FFF`.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn write_chr(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 221.
pub struct Mapper221 {
    reg: [u16; 2],
    pad: u8,
    sub: u8,
    chr_writable: bool,
}

impl Mapper221 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper221 {
        let sub = cart.submapper;
        cart.mirroring = Mirroring::Vertical;
        Mapper221 {
            reg: [0; 2],
            pad: 0,
            sub,
            chr_writable: true,
        }
    }

    fn prg_bank(&self) -> i32 {
        let shift = if self.sub == 1 { 2 } else { 3 };
        (i32::from(self.reg[0] >> shift) & 0x40)
            | ((i32::from(self.reg[0]) >> 2) & 0x38)
            | (i32::from(self.reg[1]) & 0x07)
    }

    fn sync(&mut self, cart: &mut CartData) {
        cart.mirroring = if (self.reg[0] & 0x0001) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
        self.chr_writable = if self.sub == 1 {
            (self.reg[0] & 0x0400) == 0
        } else {
            (self.reg[1] & 0x0008) == 0
        };
    }
}

impl Mapper for Mapper221 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pad = self.pad.wrapping_add(1);
        self.reg.fill(0);
        self.sync(cart);
    }

    // no WRAM on this board
    fn wram_enabled(&self) -> bool {
        false
    }

    fn peek_cpu_wram(&self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pad
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let prg = self.prg_bank();
        if (prg << 14) >= cart.prg.len() as i32 {
            return ctx.open_bus;
        }
        let unrom_bit = if self.sub == 1 { 0x200 } else { 0x100 };
        if (self.reg[0] & unrom_bit) != 0 {
            let bank = if addr < 0xC000 { prg } else { prg | 7 };
            return prg_page(cart, bank, 16384, addr);
        }
        if (self.reg[0] & 0x0002) != 0 {
            return prg_page(cart, prg >> 1, 32768, addr);
        }
        prg_page(cart, prg, 16384, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        // the address itself is the data
        self.reg[usize::from((addr >> 14) & 1)] = addr;
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        // setchr8(0)
        if cart.chr.is_empty() {
            return 0;
        }
        cart.chr[usize::from(addr & 0x1FFF) % cart.chr.len()]
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let index = usize::from(addr & 0x1FFF);
        if self.chr_writable {
            write_chr(cart, index, value);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.reg[0]);
        w.write_u16(self.reg[1]);
        w.write_bytes(b"P221");
        w.write_u8(self.pad);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg[0] = r.read_u16()?;
        self.reg[1] = r.read_u16()?;
        // States without the pad returned $FF throughout the low window.
        self.pad = if r.consume_prefix(b"P221") {
            r.read_u8()?
        } else {
            0xFF
        };
        self.sync(cart);
        Ok(())
    }
}
