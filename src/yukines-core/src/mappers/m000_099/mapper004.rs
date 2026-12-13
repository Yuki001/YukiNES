//! iNES mapper 4: stock MMC3/MMC6 board.
//!
//! Only the [`StockMmc3`] variant lives here; the shared register/IRQ core
//! and the wrapping board are in `mappers/mmc3.rs` (`Mmc3Core`,
//! `Mmc3Variant`, `Mmc3Board`). Split out of `mappers/mmc3.rs` with unchanged
//! behaviour and save-state layout.

use crate::error::EmuResult;
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Stock MMC3/MMC6 (iNES mapper 4).
#[derive(Clone, Debug)]
pub struct StockMmc3 {
    mmc6_hardware: bool,
    mmc6_wram: Vec<u8>,
}

impl StockMmc3 {
    /// Creates the stock variant; NES 2.0 submapper 1 selects MMC6 hardware.
    pub fn new(cart: &CartData) -> StockMmc3 {
        let mmc6 = cart.nes2 && cart.submapper == 1;
        StockMmc3 {
            mmc6_hardware: mmc6,
            mmc6_wram: if mmc6 { vec![0u8; 1024] } else { Vec::new() },
        }
    }

    /// Whether this is MMC6 hardware.
    pub fn mmc6_hardware(&self) -> bool {
        self.mmc6_hardware
    }
}

impl Mmc3Variant for StockMmc3 {
    fn on_power_on(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        if cart.chr_is_ram && cart.prg.len() == 1024 * 1024 {
            core.prg_and = 0x7F;
        }
    }

    fn peek_prg_override(&self, _core: &Mmc3Core, cart: &CartData, addr: u16) -> Option<u8> {
        // Mini Mix replaces the first INX in a four-byte stride with a
        // host opcode. This site lives in the permanently wired last page.
        (addr == 0xFEC9 && cart.rom_crc32 == 0xA55F_66D7 && cart.prg.get(0x1FEC9) == Some(&0xFC))
            .then_some(0xE8)
    }

    fn set_mmc6_mode(&mut self, core: &mut Mmc3Core, on: bool) {
        core.is_rev_b = !on;
    }

    fn read_wram(&mut self, core: &Mmc3Core, cart: &CartData, addr: u16) -> u8 {
        if !self.mmc6_hardware {
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        // master enable $8000.5, halves gated by
        // $A001 bits 4/5 (lower) and 6/7 (upper); unmapped elsewhere.
        if !(0x7000..0x8000).contains(&addr) {
            return 0xFF;
        }
        if (core.bank_select & 0x20) == 0 {
            return 0xFF;
        }
        let lower = (addr & 0x200) == 0;
        let read_enabled = if lower {
            (core.a001b & 0x20) != 0
        } else {
            (core.a001b & 0x80) != 0
        };
        if read_enabled {
            self.mmc6_wram[usize::from(addr & 0x3FF)]
        } else {
            0xFF
        }
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if !self.mmc6_hardware {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
            return;
        }
        if !(0x7000..0x8000).contains(&addr) {
            return;
        }
        if (core.bank_select & 0x20) == 0 {
            return;
        }
        let lower = (addr & 0x200) == 0;
        let write_enabled = if lower {
            (core.a001b & 0x10) != 0
        } else {
            (core.a001b & 0x40) != 0
        };
        let read_enabled = if lower { 0x20 } else { 0x80 };
        if write_enabled && (core.a001b & read_enabled) != 0 {
            self.mmc6_wram[usize::from(addr & 0x3FF)] = value;
        }
    }

    fn save_extra(&self, w: &mut StateWriter) {
        if self.mmc6_hardware {
            w.write_bytes(&self.mmc6_wram);
        }
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        if self.mmc6_hardware {
            r.read_into(&mut self.mmc6_wram)?;
        }
        Ok(())
    }

    fn battery_blocks(&self) -> Vec<Vec<u8>> {
        if self.mmc6_hardware {
            vec![self.mmc6_wram.clone()]
        } else {
            Vec::new()
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if self.mmc6_hardware {
            if let Some(block) = blocks.first() {
                let len = block.len().min(1024);
                self.mmc6_wram[..len].copy_from_slice(&block[..len]);
            }
        }
    }
}
