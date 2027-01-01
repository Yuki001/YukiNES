//! Mappers 9 (MMC2) and 10 (MMC4): dual 4 KiB CHR banks selected by the
//! `$FD`/`$FE` tile latches.
//!
//! Split out of
//! `mappers/misc1.rs` with unchanged behaviour and save-state layout.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Which MMC2/MMC4 variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mmc2Kind {
    /// Mapper 9 (MMC2, 8 KiB PRG banks).
    Mmc2,
    /// Mapper 10 (MMC4, 16 KiB PRG banks).
    Mmc4,
}

/// Mappers 9 and 10: dual 4 KiB CHR banks selected by the `$FD`/`$FE` tile
/// latches.
pub struct MapperMmc2 {
    kind: Mmc2Kind,
    creg: [u8; 4],
    preg: u8,
    mirr: u8,
    latch0: u8,
    latch1: u8,
    has_wram: bool,
}

impl MapperMmc2 {
    /// Creates the board.
    pub fn new(kind: Mmc2Kind, cart: &mut CartData) -> MapperMmc2 {
        let has_wram = match kind {
            Mmc2Kind::Mmc2 => cart.battery || cart.trainer || cart.prg_ram_size + cart.prg_ram_save_size > 0,
            Mmc2Kind::Mmc4 => cart.has_prg_ram(),
        };
        // power-on mirr=0 -> MI_H
        cart.mirroring = Mirroring::Horizontal;
        MapperMmc2 {
            kind,
            creg: [0; 4],
            preg: 0,
            mirr: 0,
            latch0: 1, // power-on: both latches = 1
            latch1: 1,
            has_wram,
        }
    }

    // Only a pattern read clocks the latches. MMC2 decodes all address
    // bits in the left table, while the other inputs ignore A0-A2.
    fn latch_after_read(&mut self, addr: u16) {
        let trigger = if self.kind == Mmc2Kind::Mmc2 && addr < 0x1000 {
            addr
        } else {
            addr & !7
        };
        match trigger {
            0x0FD8 => self.latch0 = 0,
            0x0FE8 => self.latch0 = 1,
            0x1FD8 => self.latch1 = 0,
            0x1FE8 => self.latch1 = 1,
            _ => {}
        }
    }

    fn chr_bank(&self, addr: u16) -> i32 {
        let bank = if addr < 0x1000 {
            self.creg[usize::from(self.latch0)]
        } else {
            self.creg[usize::from(self.latch1) + 2]
        };
        i32::from(bank)
    }
}

impl Mapper for MapperMmc2 {
    // The FD/FE latches change on pattern reads in ppu_read.
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.kind, cart);
    }

    fn wram_enabled(&self) -> bool {
        self.has_wram
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        match self.kind {
            Mmc2Kind::Mmc2 => {
                let banks = i32::max(1, cart.prg.len() as i32 / 8192);
                let bank = match addr {
                    a if a < 0xA000 => i32::from(self.preg),
                    a if a < 0xC000 => -3,
                    a if a < 0xE000 => -2,
                    _ => -1,
                };
                let b = bank.rem_euclid(banks);
                cart.prg
                    .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
                    .copied()
                    .unwrap_or(0)
            }
            Mmc2Kind::Mmc4 => {
                let banks = i32::max(1, cart.prg.len() as i32 / 16384);
                let bank = if addr < 0xC000 {
                    i32::from(self.preg)
                } else {
                    -1
                };
                let b = bank.rem_euclid(banks);
                cart.prg
                    .get((b * 16384) as usize | usize::from(addr & 0x3FFF))
                    .copied()
                    .unwrap_or(0)
            }
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        match self.kind {
            Mmc2Kind::Mmc2 => {
                let banks = i32::max(1, cart.prg.len() as i32 / 8192);
                let bank = match addr {
                    a if a < 0xA000 => i32::from(self.preg),
                    a if a < 0xC000 => -3,
                    a if a < 0xE000 => -2,
                    _ => -1,
                };
                let b = bank.rem_euclid(banks);
                cart.prg
                    .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
                    .copied()
                    .unwrap_or(0)
            }
            Mmc2Kind::Mmc4 => {
                let banks = i32::max(1, cart.prg.len() as i32 / 16384);
                let bank = if addr < 0xC000 {
                    i32::from(self.preg)
                } else {
                    -1
                };
                let b = bank.rem_euclid(banks);
                cart.prg
                    .get((b * 16384) as usize | usize::from(addr & 0x3FFF))
                    .copied()
                    .unwrap_or(0)
            }
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0xF000 {
            0xA000 => self.preg = value & 0xF,
            0xB000 => self.creg[0] = value & 0x1F,
            0xC000 => self.creg[1] = value & 0x1F,
            0xD000 => self.creg[2] = value & 0x1F,
            0xE000 => self.creg[3] = value & 0x1F,
            0xF000 => {
                self.mirr = (value & 1) ^ 1;
                cart.mirroring = if self.mirr != 0 {
                    Mirroring::Vertical
                } else {
                    Mirroring::Horizontal
                };
            }
            _ => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let value = cart.read_chr_bank(self.chr_bank(addr), 4096, usize::from(addr));
        if !ctx.display_only {
            self.latch_after_read(addr);
        }
        value
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        cart.write_chr_bank(self.chr_bank(addr), 4096, usize::from(addr), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.creg);
        w.write_u8(self.preg);
        w.write_u8(self.mirr);
        w.write_u8(self.latch0);
        w.write_u8(self.latch1);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.creg)?;
        self.preg = r.read_u8()?;
        self.mirr = r.read_u8()?;
        // clamped
        self.latch0 = r.read_u8()? & 1;
        self.latch1 = r.read_u8()? & 1;
        cart.mirroring = if self.mirr != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
        Ok(())
    }
}
