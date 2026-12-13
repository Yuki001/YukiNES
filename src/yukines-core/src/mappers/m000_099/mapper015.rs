//! Mapper 15 — 100-in-1 multicart latch.
//!
//! Every write latches the full
//! address/data pair; the low two address bits select one of three bank
//! layouts for the four 8 KiB PRG slots, and data bit 6 picks mirroring. CHR
//! writes are protected in layout 3.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn mirror_from_bit(bit: bool) -> Mirroring {
    if bit {
        Mirroring::Horizontal
    } else {
        Mirroring::Vertical
    }
}

/// Mapper 15.
pub struct Mapper015 {
    latchea: u16,
    latched: u8,
    preg: [u8; 4],
    chr_writable: bool,
}

impl Mapper015 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper015 {
        let mut board = Mapper015 {
            latchea: 0x8000,
            latched: 0,
            preg: [0; 4],
            chr_writable: true,
        };
        board.sync_state(&mut CartData::default());
        board
    }

    fn sync_state(&mut self, cart: &mut CartData) {
        let bank = i32::from((self.latched & 0x3F) << 1);
        match self.latchea & 0x03 {
            0 => {
                self.preg[0] = bank as u8;
                self.preg[1] = (bank + 1) as u8;
                self.preg[2] = (bank + 2) as u8;
                self.preg[3] = (bank + 3) as u8;
            }
            2 => {
                let bank = bank | i32::from(self.latched >> 7);
                self.preg = [bank as u8; 4];
            }
            _ => {
                self.preg[0] = bank as u8;
                self.preg[1] = (bank + 1) as u8;
                let bank2 = if (self.latchea & 0x02) == 0 {
                    bank | 0xE
                } else {
                    bank
                };
                self.preg[2] = bank2 as u8;
                self.preg[3] = (bank2 + 1) as u8;
            }
        }
        cart.mirroring = mirror_from_bit((self.latched >> 6) & 1 != 0);
    }
}

impl Mapper for Mapper015 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.latchea = 0x8000;
        self.latched = 0;
        self.chr_writable = true;
        self.sync_state(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.power_on(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let prg_banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let b = i32::from(self.preg[((addr >> 13) & 3) as usize]).rem_euclid(prg_banks);
        cart.prg
            .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let prg_banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let b = i32::from(self.preg[((addr >> 13) & 3) as usize]).rem_euclid(prg_banks);
        cart.prg
            .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.latchea = addr;
        self.latched = value;
        // CHR write protection only in mode 3
        self.chr_writable = (self.latchea & 3) != 3;
        self.sync_state(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        cart.wram
            .get(usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        let index = usize::from(addr & 0x1FFF);
        if index < cart.wram.len() {
            cart.wram[index] = val;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        cart.chr
            .get(usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram && self.chr_writable {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.latchea);
        w.write_u8(self.latched);
        w.write_bytes(&self.preg);
        w.write_bool(self.chr_writable);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latchea = r.read_u16()?;
        self.latched = r.read_u8()?;
        r.read_into(&mut self.preg)?;
        self.chr_writable = r.read_bool()?;
        self.sync_state(cart);
        Ok(())
    }
}
