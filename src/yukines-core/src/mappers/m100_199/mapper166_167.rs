//! Mappers 166 / 167 — Subor.
//!
//! Both boards feed the
//! same four `$8000`-indexed registers through an XOR-based outer-bank decoder;
//! `is167` selects the mapper 167 bank order, the 16 KiB/32 KiB mirror pair, and
//! keeps the default 8 KiB WRAM (mapper 166 has none).
//!
//! `setchr8(0)` is wired straight to the cart image, so a CHR-less cart reads 0.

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

/// Mappers 166 and 167.
pub struct MapperSubor {
    regs: [u8; 4],
    is167: bool,
}

impl MapperSubor {
    /// Creates the board (`is167` selects the mapper 167 bank order).
    pub fn new(is167: bool, cart: &mut CartData) -> MapperSubor {
        if !is167 {
            // Sync with all regs 0
            cart.mirroring = Mirroring::Vertical;
        }
        MapperSubor {
            regs: [0; 4],
            is167,
        }
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if (self.regs[0] & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn banks(&self) -> (i32, i32) {
        let base = (i32::from(self.regs[0] ^ self.regs[1]) & 0x10) << 1;
        let mut bank = i32::from(self.regs[2] ^ self.regs[3]) & 0x1F;
        if (self.regs[1] & 0x08) != 0 {
            bank &= 0xFE;
            if self.is167 {
                // swapped relative to mapper 166
                (base + bank + 1, base + bank)
            } else {
                (base + bank, base + bank + 1)
            }
        } else if (self.regs[1] & 0x04) != 0 {
            (0x1F, base + bank)
        } else if self.is167 {
            (base + bank, 0x20)
        } else {
            (base + bank, 0x07)
        }
    }
}

impl Mapper for MapperSubor {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.is167, cart);
    }

    // mapper 166 has no WRAM; the Subor 167 board keeps the default 8 KiB RAM
    fn wram_enabled(&self) -> bool {
        self.is167
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0xFF // open bus
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let (b8000, b_c000) = self.banks();
        let bank = if addr < 0xC000 { b8000 } else { b_c000 };
        prg_page(cart, bank, 16384, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let (b8000, b_c000) = self.banks();
        let bank = if addr < 0xC000 { b8000 } else { b_c000 };
        prg_page(cart, bank, 16384, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.regs[usize::from((addr >> 13) & 0x03)] = value;
        if !self.is167 {
            self.update_mirror(cart);
        }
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
        w.write_bytes(&self.regs);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        if !self.is167 {
            self.update_mirror(cart);
        }
        Ok(())
    }
}
