//! Mapper 100 — Early MMC3 conversion with separately addressed registers.

use crate::error::EmuResult;
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant, positive_modulo};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_bank(cart: &CartData, bank: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (positive_modulo(bank, banks) * size as i32) as usize
        | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

/// Mapper 100.
#[derive(Clone, Debug)]
pub struct M100 {
    command: u8,
    prg: [u8; 4],
    chr: [u8; 8],
    trainer_boot: bool,
}

impl M100 {
    /// Creates the board.
    pub fn new(cart: &CartData) -> M100 {
        M100 {
            command: 0,
            prg: [0; 4],
            chr: [0; 8],
            // A single JMP at $7000 starts the bootstrap. A table of
            // four-byte JMP entries instead provides callable bank setters.
            trainer_boot: cart.trainer_data.first() == Some(&0x4C)
                && !matches!(
                    cart.trainer_data.as_slice(),
                    [0x4C, _, 0x70 | 0x71, 0, 0x4C, _, 0x70 | 0x71, 0, 0x4C, _, 0x70 | 0x71, ..]
                ),
        }
    }

    fn initialize(&mut self) {
        self.command = 0;
        self.prg = [0, 1, 0xFE, 0xFF];
        for (i, c) in self.chr.iter_mut().enumerate() {
            *c = i as u8;
        }
    }

    fn write_bank(&mut self, value: u8) {
        match self.command {
            0x00 => {
                self.chr[0] = value & 0xFE;
                self.chr[1] = value | 1;
            }
            0x01 => {
                self.chr[2] = value & 0xFE;
                self.chr[3] = value | 1;
            }
            0x02 => self.chr[4] = value,
            0x03 => self.chr[5] = value,
            0x04 => self.chr[6] = value,
            0x05 => self.chr[7] = value,
            0x06 => self.prg[0] = value,
            0x07 => self.prg[1] = value,
            0x46 => self.prg[2] = value,
            0x47 => self.prg[1] = value,
            0x80 => {
                self.chr[4] = value & 0xFE;
                self.chr[5] = value | 1;
            }
            0x81 => {
                self.chr[6] = value & 0xFE;
                self.chr[7] = value | 1;
            }
            0x82 => self.chr[0] = value,
            0x83 => self.chr[1] = value,
            0x84 => self.chr[2] = value,
            0x85 => self.chr[3] = value,
            _ => {}
        }
    }
}

impl Mmc3Variant for M100 {
    fn hard_reset_pc(&self) -> Option<u16> {
        if self.trainer_boot {
            Some(0x7000)
        } else {
            None
        }
    }

    fn peek_prg_override(
        &self,
        _core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        if addr < 0x8000 {
            return None;
        }
        let slot = ((addr - 0x8000) >> 13) as usize;
        Some(prg_bank(cart, i32::from(self.prg[slot]), 8192, addr))
    }

    fn cpu_write_override(
        &mut self,
        core: &mut Mmc3Core,
        cart: &mut CartData,
        addr: u16,
        value: u8,
    ) -> bool {
        match addr & 0xE001 {
            0x8000 => self.command = value,
            0x8001 => self.write_bank(value),
            _ => core.default_cmd_write(cart, addr, value),
        }
        true
    }

    fn ppu_read_override(
        &mut self,
        _core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let bank = i32::from(self.chr[(addr >> 10) as usize]).rem_euclid(banks);
        Some(
            cart.chr
                .get((bank * 1024) as usize | usize::from(addr & 0x03FF))
                .copied()
                .unwrap_or(0),
        )
    }

    fn ppu_write_override(
        &mut self,
        _core: &Mmc3Core,
        cart: &mut CartData,
        addr: u16,
        value: u8,
    ) -> bool {
        if !cart.chr_is_ram {
            return true;
        }
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let bank = i32::from(self.chr[(addr >> 10) as usize]).rem_euclid(banks);
        let index = (bank * 1024) as usize | usize::from(addr & 0x03FF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
        true
    }

    fn on_power_on(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData) {
        self.initialize();
    }

    fn on_reset(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData) {
        self.initialize();
    }

    fn save_extra(&self, w: &mut StateWriter) {
        w.write_u8(self.command);
        w.write_bytes(&self.prg);
        w.write_bytes(&self.chr);
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.command = r.read_u8()?;
        r.read_into(&mut self.prg)?;
        r.read_into(&mut self.chr)?;
        Ok(())
    }
}
