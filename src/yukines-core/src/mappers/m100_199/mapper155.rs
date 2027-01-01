//! iNES mapper 155: MMC1A — MMC1 without the WRAM disable bit.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 155.
pub struct Mapper155 {
    has_wram: bool,
    dregs: [u8; 4],
    buffer: u8,
    buffer_shift: u8,
    last_write_cycle: Option<i64>,
}

impl Mapper155 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper155 {
        let board = Mapper155 {
            has_wram: cart.has_prg_ram(),
            dregs: [0x0C, 0, 0, 0],
            buffer: 0,
            buffer_shift: 0,
            last_write_cycle: None,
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

    fn prg_bank(&self, addr: u16) -> i32 {
        let prg = self.dregs[3];
        let mut bank = match self.dregs[0] & 0x0C {
            0x0C if addr >= 0xC000 => 15,
            0x08 if addr < 0xC000 => 0,
            0x08 | 0x0C => prg & 15,
            _ => (prg & 14) | ((addr >> 14) as u8 & 1),
        };
        // On MMC1A, D4 drives A17 from D3 even in the fixed window.
        if prg & 0x10 != 0 {
            bank = (bank & 7) | (prg & 8);
        }
        i32::from(bank | (self.dregs[1] & 0x10))
    }

    fn chr_bank(&self, addr: u16) -> i32 {
        let slot = ((addr >> 12) & 1) as u8;
        if self.dregs[0] & 0x10 != 0 {
            i32::from(self.dregs[1 + usize::from(slot)])
        } else {
            i32::from((self.dregs[1] & !1) | slot)
        }
    }
}

impl Mapper for Mapper155 {
    fn wram_enabled(&self) -> bool {
        self.has_wram
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        cart.read_prg_bank(self.prg_bank(addr), 16384, usize::from(addr))
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        let last = self.last_write_cycle.replace(ctx.cpu_cycle);
        if value & 0x80 == 0 && last.is_some_and(|t| ctx.cpu_cycle.wrapping_sub(t) == 1) {
            return;
        }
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
        cart.read_chr_bank(self.chr_bank(addr), 4096, usize::from(addr))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        cart.write_chr_bank(self.chr_bank(addr), 4096, usize::from(addr), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.dregs);
        w.write_u8(self.buffer);
        w.write_u8(self.buffer_shift);
        if let Some(cycle) = self.last_write_cycle {
            w.write_bytes(b"MMC1");
            w.write_i64(cycle);
        }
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
        self.last_write_cycle = if r.consume_prefix(b"MMC1") {
            Some(r.read_i64()?)
        } else {
            None
        };
        self.update_mirroring(cart);
        Ok(())
    }
}
