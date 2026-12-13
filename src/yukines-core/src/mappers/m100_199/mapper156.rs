//! Mapper 156 — DIS23C01 DAOU ROM CONTROLLER (Korea).
//!
//! Two 8-entry CHR register
//! files describe a 16-bit 1 KiB bank, `$C010` switches the 16 KiB PRG bank,
//! and `$C014` enables an inverted mirroring register once written.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 156.
pub struct Mapper156 {
    chr_lo: [u8; 8],
    chr_hi: [u8; 8],
    prg: u8,
    mirr: u8,
    mirr_is_used: bool,
}

impl Mapper156 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper156 {
        let mut board = Mapper156 {
            chr_lo: [0; 8],
            chr_hi: [0; 8],
            prg: 0,
            mirr: 0,
            mirr_is_used: false,
        };
        board.update_mirroring(cart);
        board
    }

    /// `if (mirrisused) setmirror(mirr ^ 1); else setmirror(MI_0);`
    fn update_mirroring(&mut self, cart: &mut CartData) {
        if !self.mirr_is_used {
            cart.mirroring = Mirroring::SingleLow; // MI_0
            return;
        }
        let m = self.mirr ^ 1;
        // setmirror() only handles 0-3; other values leave the mapping
        // unchanged.
        if m > 3 {
            return;
        }
        cart.mirroring = match m {
            0 => Mirroring::Horizontal,
            1 => Mirroring::Vertical,
            2 => Mirroring::SingleLow,
            _ => Mirroring::SingleHigh,
        };
    }
}

impl Mapper for Mapper156 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            i32::from(self.prg)
        } else {
            banks - 1
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            i32::from(self.prg)
        } else {
            banks - 1
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0xC000..=0xC003 => self.chr_lo[(addr & 3) as usize] = value,
            0xC004..=0xC007 => self.chr_hi[(addr & 3) as usize] = value,
            0xC008..=0xC00B => self.chr_lo[4 + (addr & 3) as usize] = value,
            0xC00C..=0xC00F => self.chr_hi[4 + (addr & 3) as usize] = value,
            0xC010 => self.prg = value,
            0xC014 => {
                self.mirr = value;
                self.mirr_is_used = true;
                self.update_mirroring(cart);
            }
            _ => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let slot = (addr >> 10) as usize;
        let bank = i32::from(self.chr_lo[slot]) | (i32::from(self.chr_hi[slot]) << 8);
        cart.chr
            .get((bank.rem_euclid(banks) * 1024) as usize | usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let addr = addr & 0x1FFF;
            let banks = i32::max(1, cart.chr.len() as i32 / 1024);
            let slot = (addr >> 10) as usize;
            let bank = i32::from(self.chr_lo[slot]) | (i32::from(self.chr_hi[slot]) << 8);
            let index = (bank.rem_euclid(banks) * 1024) as usize | usize::from(addr & 0x3FF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.prg);
        w.write_u8(self.mirr);
        w.write_bool(self.mirr_is_used);
        for i in 0..8 {
            w.write_u8(self.chr_lo[i]);
            w.write_u8(self.chr_hi[i]);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.prg = r.read_u8()?;
        self.mirr = r.read_u8()?;
        self.mirr_is_used = r.read_bool()?;
        for i in 0..8 {
            self.chr_lo[i] = r.read_u8()?;
            self.chr_hi[i] = r.read_u8()?;
        }
        self.update_mirroring(cart);
        Ok(())
    }
}
