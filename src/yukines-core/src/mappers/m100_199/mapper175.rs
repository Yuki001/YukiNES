//! Mapper 175 — Kaiser KS-7032-like board.
//!
//! `$8000` stores the mirroring
//! register and `$A000` the 16 KiB PRG bank; both arm a "delay" flag that
//! suppresses the PRG update until `$FFFC` is read.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 175.
pub struct Mapper175 {
    reg: u8,
    mirr: u8,
    delay: bool,
    prg16: i32,
    prg8c: i32,
    prg8e: i32,
}

impl Mapper175 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper175 {
        let mut board = Mapper175 {
            reg: 0,
            mirr: 0,
            delay: false,
            prg16: 0,
            prg8c: 0,
            prg8e: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        if !self.delay {
            self.prg16 = i32::from(self.reg);
            self.prg8c = i32::from(self.reg) << 1;
        }
        self.prg8e = (i32::from(self.reg) << 1) + 1;
        cart.mirroring = if (((self.mirr & 4) >> 2) ^ 1) != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }
}

impl Mapper for Mapper175 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wram_enabled(&self) -> bool {
        false // no WRAM on this board
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // reading $FFFC clears the latch, then reads PRG.
        // (`sync` needs the mutable cart for mirroring; a read cannot borrow it
        // mutably here, so the mirroring update is deferred to the next write.)
        if addr == 0xFFFC {
            self.delay = false;
            self.prg16 = i32::from(self.reg);
            self.prg8c = i32::from(self.reg) << 1;
            self.prg8e = (i32::from(self.reg) << 1) + 1;
        }
        if addr < 0xC000 {
            let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
            return cart
                .prg
                .get((self.prg16.rem_euclid(banks16) * 16384) as usize | usize::from(addr & 0x3FFF))
                .copied()
                .unwrap_or(0);
        }
        let banks8 = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xE000 { self.prg8c } else { self.prg8e };
        cart.prg
            .get((bank.rem_euclid(banks8) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0xC000 {
            let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
            return cart
                .prg
                .get((self.prg16.rem_euclid(banks16) * 16384) as usize | usize::from(addr & 0x3FFF))
                .copied()
                .unwrap_or(0);
        }
        let banks8 = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xE000 { self.prg8c } else { self.prg8e };
        cart.prg
            .get((bank.rem_euclid(banks8) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x8000 => {
                self.mirr = value;
                self.delay = true;
                self.sync(cart);
            }
            0xA000 => {
                self.reg = value & 0x0F;
                self.delay = true;
                self.sync(cart);
            }
            _ => {}
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0xFF // open bus
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        cart.chr
            .get(
                (i32::from(self.reg).rem_euclid(banks) * 8192) as usize
                    | usize::from(addr & 0x1FFF),
            )
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let banks = i32::max(1, cart.chr.len() as i32 / 8192);
            let index = (i32::from(self.reg).rem_euclid(banks) * 8192) as usize
                | usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
        w.write_u8(self.mirr);
        w.write_bool(self.delay);
        w.write_i32(self.prg16);
        w.write_i32(self.prg8c);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        self.mirr = r.read_u8()?;
        self.delay = r.read_bool()?;
        self.prg16 = r.read_i32()?;
        self.prg8c = r.read_i32()?;
        self.sync(cart);
        Ok(())
    }
}
