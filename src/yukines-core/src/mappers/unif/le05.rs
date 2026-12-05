//! `LE05`: FDS conversion card with a
//! 2 KiB BIOS chip mirrored at `$E000-$FFFF` and a single-byte CHR latch.
//!
//! The UNIF loader never populates mapping 1, so the whole `$8000-$DFFF` window
//! reads back as zero; only the BIOS mirror and the `setchr8(chr & 1)` selector
//! are live.

use super::{chr_byte, prg_byte};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::EmuError;

/// `LE05` (FDS conversion, single-byte CHR latch).
#[derive(Clone, Debug)]
pub struct Le05 {
    /// `chr` latch: only bit 0 selects the 8 KiB CHR bank.
    chr_latch: u8,
}

impl Default for Le05 {
    fn default() -> Self {
        Le05::new()
    }
}

impl Le05 {
    /// Creates the board.
    pub fn new() -> Le05 {
        Le05 { chr_latch: 0 }
    }

    fn sync(&self, cart: &mut CartData) {
        cart.mirroring = Mirroring::Vertical;
    }
}

impl Mapper for Le05 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.chr_latch = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            // `setprg2r(0, $E000..$F800, 0)`: the 2 KiB BIOS chip mirrors.
            0xE000..=0xFFFF => prg_byte(cart, usize::from(addr & 0x07FF)),
            // `setprg8r(1, ...)`: mapping 1 is never populated by the UNIF
            // loader, so the whole bottom window reads back as zero.
            _ => {
                let _ = ctx;
                0
            }
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        match addr {
            0xE000..=0xFFFF => prg_byte(cart, usize::from(addr & 0x07FF)),
            _ => 0,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.chr_latch = value;
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        // `setchr8(chr & 1)` over a 16 KiB CHR ROM.
        let bank = i32::from(self.chr_latch & 1);
        let index = (bank as usize) * 8192 + usize::from(addr & 0x1FFF);
        chr_byte(cart, index)
    }

    fn ppu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &PpuBusCtx) {}

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.chr_latch);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> Result<(), EmuError> {
        self.chr_latch = r.read_u8()?;
        self.sync(cart);
        Ok(())
    }
}
