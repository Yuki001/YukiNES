//! C/E BASIC. The CPU bank toggle also changes the font ROM wiring.
//! Nametable writes with PPU A10 high load the upper bits of each tile.
use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper560 {
    extended: bool,
    tile: u8,
    high: [u8; 1024],
    ciram: [u8; 4096],
}

impl Default for Mapper560 {
    fn default() -> Self {
        Self {
            extended: true,
            tile: 0,
            high: [0; 1024],
            ciram: [0; 4096],
        }
    }
}

impl Mapper560 {
    fn pattern(&self, subor: bool, addr: u16) -> Option<usize> {
        let a = usize::from(addr & 0x1fff);
        let tile = usize::from(self.tile);
        if subor {
            if !self.extended || tile & 0xc0 == 0 {
                return Some(a);
            }
            // Each plane is independently enabled. Tile bit 5 replaces A3.
            let plane = if a & 8 == 0 { 0x80 } else { 0x40 };
            return (tile & plane != 0)
                .then_some((tile & 31) << 12 | (a & 0xff7) | (tile & 0x20) >> 2);
        }
        let offset = ((a & 0xff0) >> 1) | (a & 7);
        Some(if self.extended {
            ((tile & 63) << 11) | offset
        } else {
            // Plane one is stored 64 KiB after plane zero.
            ((a & 8) << 13) | offset
        })
    }
}

impl Mapper for Mapper560 {
    fn handles_nametables(&self) -> bool {
        true
    }

    fn power_on(&mut self, _: &mut CartData) {
        *self = Self::default();
    }

    fn reset(&mut self, _: &mut CartData) {
        self.extended = true;
        self.tile = 0;
        self.high.fill(0);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _: &CpuBusCtx) -> u8 {
        cart.read_prg_bank(i32::from(self.extended), 32768, usize::from(addr & 0x7fff))
    }

    fn cpu_write(&mut self, _: &mut CartData, addr: u16, _: u8, _: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.extended = !self.extended;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        self.pattern(cart.submapper == 1, addr).map_or(0, |index| {
            cart.read_chr_bank((index >> 10) as i32, 1024, index & 1023)
        })
    }

    fn ppu_write(&mut self, _: &mut CartData, _: u16, _: u8, _: &PpuBusCtx) {}

    fn read_nt(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        let offset = usize::from(addr & 1023);
        // The attribute fetch between tile number and pattern must not relatch.
        if offset < 0x3c0 {
            self.tile = self.high[offset];
        }
        self.peek_nt(cart, addr, ctx)
    }

    fn peek_nt(&self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        self.ciram[cart.mirroring.ciram_index(addr)]
    }

    fn write_nt(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        self.ciram[cart.mirroring.ciram_index(addr)] = value;
        if addr & 0x400 != 0 {
            self.high[usize::from(addr & 1023)] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bool(self.extended);
        w.write_u8(self.tile);
        w.write_bytes(&self.high);
        w.write_bytes(&self.ciram);
    }

    fn load_state(&mut self, _: &mut CartData, r: &mut StateReader<'_>, _: i32) -> EmuResult<()> {
        self.extended = r.read_bool()?;
        self.tile = r.read_u8()?;
        r.read_into(&mut self.high)?;
        r.read_into(&mut self.ciram)
    }
}
