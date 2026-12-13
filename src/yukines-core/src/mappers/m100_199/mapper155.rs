//! iNES mapper 155: MMC1A — MMC1 without the WRAM disable bit.
//!
//! Split out of
//! `mappers/misc1.rs` with unchanged behaviour and save-state layout.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 155.
pub struct Mapper155 {
    dregs: [u8; 4],
    buffer: u8,
    buffer_shift: u8,
}

impl Mapper155 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper155 {
        let board = Mapper155 {
            dregs: [0x0C, 0, 0, 0],
            buffer: 0,
            buffer_shift: 0,
        };
        board.update_mirroring(cart);
        board
    }

    fn update_mirroring(&self, cart: &mut CartData) {
        cart.mirroring = match self.dregs[0] & 3 {
            0 => Mirroring::SingleLow,
            1 => Mirroring::SingleHigh,
            2 => Mirroring::Vertical,
            _ => Mirroring::Horizontal,
        };
    }
}

impl Mapper for Mapper155 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let offs = i32::from(self.dregs[1] & 0x10); // SUROM-style high PRG bit
        let prg = i32::from(self.dregs[3]);
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = match self.dregs[0] & 0xC {
            0xC => {
                if addr < 0xC000 {
                    prg + offs
                } else {
                    0xF + offs
                }
            }
            0x8 => {
                if addr < 0xC000 {
                    offs
                } else {
                    prg + offs
                }
            }
            _ => {
                if addr < 0xC000 {
                    (prg & !1) + offs
                } else {
                    (prg & !1) + offs + 1
                }
            }
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let offs = i32::from(self.dregs[1] & 0x10);
        let prg = i32::from(self.dregs[3]);
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = match self.dregs[0] & 0xC {
            0xC => {
                if addr < 0xC000 {
                    prg + offs
                } else {
                    0xF + offs
                }
            }
            0x8 => {
                if addr < 0xC000 {
                    offs
                } else {
                    prg + offs
                }
            }
            _ => {
                if addr < 0xC000 {
                    (prg & !1) + offs
                } else {
                    (prg & !1) + offs + 1
                }
            }
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (value & 0x80) != 0 {
            self.dregs[0] |= 0x0C;
            self.buffer = 0;
            self.buffer_shift = 0;
            return;
        }

        self.buffer |= (value & 1) << self.buffer_shift;
        self.buffer_shift += 1;
        if self.buffer_shift != 5 {
            return;
        }
        self.buffer_shift = 0;

        let n = usize::from((addr >> 13) - 4);
        self.dregs[n] = self.buffer;
        self.buffer = 0;
        if n == 0 {
            self.update_mirroring(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 4096);
        let bank = if (self.dregs[0] & 0x10) != 0 {
            // 4 KiB mode
            if addr < 0x1000 {
                i32::from(self.dregs[1])
            } else {
                i32::from(self.dregs[2])
            }
        } else if addr < 0x1000 {
            // 8 KiB mode: setchr8(DRegs[1] >> 1)
            i32::from(self.dregs[1] & 0xFE)
        } else {
            i32::from((self.dregs[1] & 0xFE) | 1)
        };
        cart.chr
            .get((bank.rem_euclid(banks) * 4096) as usize | usize::from(addr & 0xFFF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.dregs);
        w.write_u8(self.buffer);
        w.write_u8(self.buffer_shift);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.dregs)?;
        self.buffer = r.read_u8()?;
        self.buffer_shift = r.read_u8()?;
        self.update_mirroring(cart);
        Ok(())
    }
}
