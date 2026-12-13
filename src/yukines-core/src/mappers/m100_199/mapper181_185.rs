//! Mappers 181 / 185 — protected CHR boards.
//!
//! Mapper 181 is the
//! Hummer/Ninja single-screen variant; mapper 185 adds the `$13` protection key.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mappers 181 and 185 (185 has the protection check).
pub struct Mapper185 {
    datareg: u8,
    /// Protection dummy CHR RAM, filled with 0xFF.
    chr_ram: Vec<u8>,
    hummer: bool, // mapper 181: Hummer/Ninja single-screen variant
}

impl Mapper185 {
    /// Creates the board (`hummer` selects the mapper 181 behaviour).
    pub fn new(hummer: bool, _cart: &mut CartData) -> Mapper185 {
        Mapper185 {
            datareg: 0,
            chr_ram: vec![0xFF; 8192],
            hummer,
        }
    }

    fn chr_rom_enabled(&self, cart: &CartData) -> bool {
        // mapper 181 only tests bit 0; mapper 185 also rejects the $13 key
        if self.hummer {
            (self.datareg & 1) != 0
        } else if (4..=7).contains(&cart.submapper) {
            self.datareg & 3 == cart.submapper & 3
        } else {
            (self.datareg & 3) != 0 && self.datareg != 0x13
        }
    }
}

impl Mapper for Mapper185 {
    fn power_on(&mut self, _cart: &mut CartData) {
        self.datareg = 0;
        self.chr_ram.fill(0xFF);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 { 0 } else { banks16 - 1 };
        cart.prg
            .get((bank * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 { 0 } else { banks16 - 1 };
        cart.prg
            .get((bank * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        self.datareg = if !self.hummer && (4..=7).contains(&cart.submapper) {
            value & self.peek_cpu(cart, addr, ctx)
        } else {
            value
        };
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let index = usize::from(addr & 0x1FFF);
        if self.chr_rom_enabled(cart) {
            cart.chr.get(index).copied().unwrap_or(0)
        } else {
            self.chr_ram.get(index).copied().unwrap_or(0xFF)
        }
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let index = usize::from(addr & 0x1FFF);
        if !self.chr_rom_enabled(cart) {
            if self.hummer || !(4..=7).contains(&cart.submapper) {
                self.chr_ram[index] = value;
            }
        } else if cart.chr_is_ram && index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.datareg);
        w.write_bytes(&self.chr_ram);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.datareg = r.read_u8()?;
        r.read_into(&mut self.chr_ram)?;
        Ok(())
    }
}
