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
    battery: bool,
}

impl MapperMmc2 {
    /// Creates the board.
    pub fn new(kind: Mmc2Kind, cart: &mut CartData) -> MapperMmc2 {
        let battery = cart.battery;
        // power-on mirr=0 -> MI_H
        cart.mirroring = Mirroring::Horizontal;
        MapperMmc2 {
            kind,
            creg: [0; 4],
            preg: 0,
            mirr: 0,
            latch0: 1, // power-on: both latches = 1
            latch1: 1,
            battery,
        }
    }

    fn chr_banks4(cart: &CartData) -> i32 {
        i32::max(1, cart.chr.len() as i32 / 4096)
    }

    /// `$FD`/`$FE` latch detect.
    fn ppu_hook(&mut self, addr: u16) {
        let addr = addr & 0x1FFF;
        let h = addr >> 8;
        if (h & 0xF) == 0xF {
            let l = addr & 0xF0;
            if h < 0x10 {
                if l == 0xD0 {
                    self.latch0 = 0;
                } else if l == 0xE0 {
                    self.latch0 = 1;
                }
            } else if l == 0xD0 {
                self.latch1 = 0;
            } else if l == 0xE0 {
                self.latch1 = 1;
            }
        }
    }

    fn chr_bank(&self, addr: u16) -> usize {
        let bank = if addr < 0x1000 {
            self.creg[usize::from(self.latch0)]
        } else {
            self.creg[usize::from(self.latch1) + 2]
        };
        i32::from(bank) as usize
    }
}

impl Mapper for MapperMmc2 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.kind, cart);
    }

    // only maps WRAM at $6000-$7FFF when the battery flag is set
    // (Mike Tyson's Punch-Out!! PC10 save RAM); otherwise open bus.
    fn wram_enabled(&self) -> bool {
        self.kind == Mmc2Kind::Mmc4 || self.battery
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
        if !ctx.display_only {
            self.ppu_hook(addr);
        }
        let addr = addr & 0x1FFF;
        let banks = Self::chr_banks4(cart);
        let bank = self.chr_bank(addr).rem_euclid(banks as usize);
        cart.chr
            .get((bank * 4096) | usize::from(addr & 0xFFF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.ppu_hook(addr);
        if cart.chr_is_ram {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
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
