//! Mapper 199 — MMC3 with unbanked CHR RAM.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::error::EmuResult;
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 199.
#[derive(Clone, Debug)]
pub struct M199 {
    wram16: Vec<u8>,
    nvram_len: usize,
}

impl M199 {
    /// Creates the board.
    pub fn new(cart: &CartData) -> M199 {
        M199 {
            wram16: vec![0u8; 16 * 1024],
            nvram_len: cart.saved_work_ram_len(16 * 1024),
        }
    }
}

impl Mmc3Variant for M199 {
    fn on_power_on(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData) {
        self.wram16[self.nvram_len..].fill(0);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn read_wram(&self, _core: &Mmc3Core, _cart: &CartData, addr: u16, _open_bus: u8) -> u8 {
        self.wram16[usize::from(addr & 0x1FFF)]
    }

    fn write_wram(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        self.wram16[usize::from(addr & 0x1FFF)] = value;
    }

    fn read_exp(&self, _core: &Mmc3Core, _cart: &CartData, addr: u16) -> u8 {
        // setprg4r(0x10, 0x5000, 2): $5000-$5FFF maps WRAM offset $2000
        if (0x5000..=0x5FFF).contains(&addr) {
            self.wram16[0x2000 | usize::from(addr & 0x0FFF)]
        } else {
            0xFF
        }
    }

    fn write_exp(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        if (0x5000..=0x5FFF).contains(&addr) {
            self.wram16[0x2000 | usize::from(addr & 0x0FFF)] = value;
        }
    }

    // setchr8(0) means the eight consecutive 1 KiB pages of CHR-RAM bank 0.
    fn c_wrap(&mut self, _core: &Mmc3Core, phys: i32, _v: i32) -> i32 {
        phys >> 10
    }

    fn uses_chr_ram(&mut self, _core: &Mmc3Core, _bank: i32) -> bool {
        true
    }

    // FS309 exposes PRG A19, so the 1 MiB release can address all 128 banks.
    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        v & (core.prg_and | 0x40)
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
