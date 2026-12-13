//! Mapper 198 — Tenchi o Kurau II.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::error::EmuResult;
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 198.
#[derive(Clone, Debug, Default)]
pub struct M198 {
    wram16: Vec<u8>,
    nvram_len: usize,
}

impl M198 {
    /// Creates the board.
    pub fn new(cart: &CartData) -> M198 {
        M198 {
            wram16: vec![0u8; 16 * 1024],
            nvram_len: cart.saved_work_ram_len(16 * 1024),
        }
    }
}

impl Mmc3Variant for M198 {
    fn on_power_on(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData) {
        self.wram16[self.nvram_len..].fill(0);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn p_wrap(&self, _core: &Mmc3Core, v: i32) -> i32 {
        if v >= 0x50 {
            v & 0x4F
        } else {
            v
        }
    }

    fn read_wram(&self, _core: &Mmc3Core, _cart: &CartData, addr: u16, _open_bus: u8) -> u8 {
        self.wram16[usize::from(addr & 0x1FFF)]
    }

    fn write_wram(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        self.wram16[usize::from(addr & 0x1FFF)] = value;
    }

    fn read_exp(&self, _core: &Mmc3Core, _cart: &CartData, addr: u16) -> u8 {
        if addr >= 0x5000 {
            self.wram16[0x2000 | usize::from(addr & 0x0FFF)]
        } else {
            0xFF
        }
    }

    fn write_exp(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        if addr >= 0x5000 {
            self.wram16[0x2000 | usize::from(addr & 0x0FFF)] = value;
        }
    }

    fn save_extra(&self, w: &mut StateWriter) {
        w.write_bytes(&self.wram16);
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.wram16)?;
        Ok(())
    }

    fn battery_blocks(&self) -> Vec<Vec<u8>> {
        if self.nvram_len == 0 {
            Vec::new()
        } else {
            vec![self.wram16[..self.nvram_len].to_vec()]
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if let Some(block) = blocks.first() {
            let len = block.len().min(self.nvram_len);
            self.wram16[..len].copy_from_slice(&block[..len]);
        }
    }
}
