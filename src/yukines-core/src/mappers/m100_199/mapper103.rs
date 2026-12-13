//! Mapper 103 — UNSMB2J FDS conversion with 16 KiB WRAM.
//!
//! PRG is split into a fixed
//! 8 KiB window, three sub-bank views of `$C`/`$D`/`$E`, and a 16 KiB WRAM
//! window at `$B800-$D7FF`; register 2 bit 4 redirects reads at
//! `$6000-$7FFF` to PRG bank `reg0` while writes still reach WRAM.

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

/// Mapper 103.
pub struct Mapper103 {
    reg0: u8,
    reg1: u8,
    reg2: u8,
    wram: Vec<u8>,
}

impl Mapper103 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper103 {
        Mapper103 {
            reg0: 0,
            reg1: 0,
            reg2: 0,
            wram: vec![0u8; 16384],
        }
    }
}

impl Mapper for Mapper103 {
    crate::mappers::private_ram!(wram);

    fn power_on(&mut self, _cart: &mut CartData) {
        self.reg0 = 0;
        self.reg1 = 0;
        self.reg2 = 0;
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // When reg2 bit 4 is set, reads see the selected PRG bank while writes
        // still reach the first 8 KiB of WRAM (the board wires /WE separately).
        if (self.reg2 & 0x10) != 0 {
            let banks8 = i32::max(1, cart.prg.len() as i32 / 8192);
            let index = (i32::from(self.reg0).rem_euclid(banks8) * 8192) as usize
                | usize::from(addr & 0x1FFF);
            return cart.prg.get(index).copied().unwrap_or(0);
        }
        self.wram
            .get(usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        let index = usize::from(addr & 0x1FFF);
        if index < self.wram.len() {
            self.wram[index] = val;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks8 = i32::max(1, cart.prg.len() as i32 / 8192);
        if (self.reg2 & 0x10) != 0 {
            let bank: i32 = if addr < 0xA000 {
                0xC
            } else if addr < 0xC000 {
                0xD
            } else if addr < 0xE000 {
                0xE
            } else {
                0xF
            };
            let index = (bank.rem_euclid(banks8) * 8192) as usize | usize::from(addr & 0x1FFF);
            return cart.prg.get(index).copied().unwrap_or(0);
        }
        let banks4 = i32::max(1, cart.prg.len() as i32 / 4096);
        let banks2 = i32::max(1, cart.prg.len() as i32 / 2048);
        let index = if addr < 0xA000 {
            (0xCi32.rem_euclid(banks8) * 8192) as usize | usize::from(addr & 0x1FFF)
        } else if addr < 0xB000 {
            (((0xDi32 << 1).rem_euclid(banks4)) * 4096) as usize | usize::from(addr & 0xFFF)
        } else if addr < 0xB800 {
            ((((0xDi32 << 2) + 2).rem_euclid(banks2)) * 2048) as usize | usize::from(addr & 0x7FF)
        } else if addr < 0xD800 {
            return self.wram[0x2000 + usize::from(addr - 0xB800)];
        } else if addr < 0xE000 {
            ((((0xEi32 << 2) + 3).rem_euclid(banks2)) * 2048) as usize | usize::from(addr & 0x7FF)
        } else {
            (0xFi32.rem_euclid(banks8) * 8192) as usize | usize::from(addr & 0x1FFF)
        };
        cart.prg.get(index).copied().unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let mut clone = Mapper103 {
            reg0: self.reg0,
            reg1: self.reg1,
            reg2: self.reg2,
            wram: self.wram.clone(),
        };
        clone.cpu_read(cart, addr, ctx)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // $B800-$D7FF is the WRAM window (write handler
        // unconditionally)
        if (0xB800..=0xD7FF).contains(&addr) {
            self.wram[0x2000 + usize::from(addr - 0xB800)] = value;
            return;
        }
        match addr & 0xF000 {
            0x8000 if addr < 0x9000 => self.reg0 = value & 0xF,
            0xE000 => {
                self.reg1 = (value >> 3) & 1;
                cart.mirroring = mirror_from_bit((self.reg1 & 1) != 0);
            }
            0xF000 => self.reg2 = value,
            _ => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        cart.chr
            .get(usize::from(addr & 0x1FFF))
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
        w.write_u8(self.reg0);
        w.write_u8(self.reg1);
        w.write_u8(self.reg2);
        w.write_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg0 = r.read_u8()?;
        self.reg1 = r.read_u8()?;
        self.reg2 = r.read_u8()?;
        r.read_into(&mut self.wram)?;
        Ok(())
    }
}
