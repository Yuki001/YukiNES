//! Mapper 112 — NTDEC custom board (ASDER).
//!
//! A command register at
//! `$8000` selects one of eight mapping registers written through `$A000`;
//! `$C000` supplies the outer CHR bits for the four 1 KiB slots at
//! `$1000-$1FFF`, and `$E000` selects mirroring.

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

/// Mapper 112.
pub struct Mapper112 {
    reg: [u8; 8],
    mirror: u8,
    cmd: u8,
    bank: u8,
}

impl Mapper112 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper112 {
        Mapper112 {
            reg: [0; 8],
            mirror: u8::from(cart.mirroring == Mirroring::Horizontal),
            cmd: 0,
            bank: 0,
        }
    }
}

impl Mapper for Mapper112 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wram_enabled(&self) -> bool {
        false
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

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        if addr < 0xC000 {
            let prg_banks = i32::max(1, cart.prg.len() as i32 / 8192);
            let bank = if addr < 0xA000 {
                i32::from(self.reg[0])
            } else {
                i32::from(self.reg[1])
            };
            return cart
                .prg
                .get((bank.rem_euclid(prg_banks) * 8192) as usize | usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        let b16 = i32::max(1, cart.prg.len() as i32 / 16384);
        cart.prg
            .get(((b16 - 1) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        if addr < 0xC000 {
            let prg_banks = i32::max(1, cart.prg.len() as i32 / 8192);
            let bank = if addr < 0xA000 {
                i32::from(self.reg[0])
            } else {
                i32::from(self.reg[1])
            };
            return cart
                .prg
                .get((bank.rem_euclid(prg_banks) * 8192) as usize | usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        let b16 = i32::max(1, cart.prg.len() as i32 / 16384);
        cart.prg
            .get(((b16 - 1) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0xE000 => {
                self.mirror = value & 1;
                cart.mirroring = mirror_from_bit((self.mirror & 1) != 0);
            }
            0x8000 => self.cmd = value & 7,
            0xA000 => self.reg[(self.cmd & 7) as usize] = value,
            0xC000 => self.bank = value,
            _ => {}
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        self.cpu_write(cart, addr, value, ctx);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let bank = match addr {
            a if a < 0x0800 => (i32::from(self.reg[2]) >> 1) * 2 + i32::from((a >> 10) & 1),
            a if a < 0x1000 => (i32::from(self.reg[3]) >> 1) * 2 + i32::from((a >> 10) & 1),
            a if a < 0x1400 => (i32::from(self.bank & 0x10) << 4) | i32::from(self.reg[4]),
            a if a < 0x1800 => (i32::from(self.bank & 0x20) << 3) | i32::from(self.reg[5]),
            a if a < 0x1C00 => (i32::from(self.bank & 0x40) << 2) | i32::from(self.reg[6]),
            _ => (i32::from(self.bank & 0x80) << 1) | i32::from(self.reg[7]),
        };
        cart.chr
            .get((bank.rem_euclid(banks) * 1024) as usize | usize::from(addr & 0x3FF))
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
        w.write_bytes(&self.reg);
        w.write_u8(self.mirror);
        w.write_u8(self.cmd);
        w.write_u8(self.bank);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.mirror = r.read_u8()?;
        self.cmd = r.read_u8()?;
        self.bank = r.read_u8()?;
        cart.mirroring = mirror_from_bit(self.mirror & 1 != 0);
        Ok(())
    }
}
