//! Mapper 226 — BMC 42-in-1.
//!
//! Two latches on
//! `$8000`/`$8001` build the outer game index (with an optional 1.5 MiB bank
//! reorder table) plus the NROM-128/`setprg32` mode and the mirroring bit.
//!
//! A soft reset returns to the multicart menu by clearing both latches.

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

const M226_BANKS: [i32; 4] = [0, 0, 1, 2];

/// Mapper 226.
pub struct Mapper226 {
    latche: [u8; 2],
    reorder_banks: bool,
}

impl Mapper226 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper226 {
        let reorder_banks = cart.prg.len() / 1024 == 1536;
        // Sync with latches 0 (bit6 = 0)
        cart.mirroring = Mirroring::Horizontal;
        Mapper226 {
            latche: [0; 2],
            reorder_banks,
        }
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if (self.latche[0] & 0x40) != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }

    fn base(&self) -> i32 {
        let mut base = i32::from(self.latche[0] >> 7) | (i32::from(self.latche[1] & 1) << 1);
        if self.reorder_banks {
            base = M226_BANKS[base as usize];
        }
        base
    }
}

impl Mapper for Mapper226 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    // no WRAM on this board
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0xFF // open bus
    }

    // soft reset returns to the multicart menu
    fn reset(&mut self, cart: &mut CartData) {
        self.latche = [0; 2];
        cart.mirroring = Mirroring::Horizontal;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = (self.base() << 5) | i32::from(self.latche[0] & 0x1F);
        if (self.latche[0] & 0x20) == 0 {
            return prg_page(cart, bank >> 1, 32768, addr); // setprg32
        }
        prg_page(cart, bank, 16384, addr) // NROM-128
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = (self.base() << 5) | i32::from(self.latche[0] & 0x1F);
        if (self.latche[0] & 0x20) == 0 {
            return prg_page(cart, bank >> 1, 32768, addr);
        }
        prg_page(cart, bank, 16384, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.latche[usize::from(addr & 1)] = value;
        self.update_mirror(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        // setchr8(0)
        if cart.chr.is_empty() {
            return 0;
        }
        cart.chr[usize::from(addr & 0x1FFF) % cart.chr.len()]
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.latche);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.latche)?;
        self.update_mirror(cart);
        Ok(())
    }
}
