//! Mapper 57 — GK-47 6-in-1.
//!
//! `$8000` latches the
//! CHR/protect register and `$8800` the PRG mode; `$6000` returns the hard-wired
//! DIP flag, which the reset handler advances to select the next game.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn chr_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.chr.get(index).copied().unwrap_or(0)
}

fn write_chr(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 57.
pub struct Mapper057 {
    regs: [u8; 2],
    hrd_flag: u8,
}

impl Mapper057 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper057 {
        Mapper057 {
            regs: [0; 2],
            hrd_flag: 1,
        }
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if ((self.regs[1] & 8) >> 3) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }
}

impl Mapper for Mapper057 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    // no WRAM; $6000 returns the hard-wired DIP/protect flag
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr == 0x6000 {
            self.hrd_flag
        } else {
            0xFF
        }
    }

    // M57Reset: always return to the menu and advance the select register
    fn reset(&mut self, cart: &mut CartData) {
        self.regs = [0; 2];
        self.hrd_flag = self.hrd_flag.wrapping_add(1);
        self.hrd_flag &= 3;
        self.update_mirror(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr == 0x6000 {
            return self.hrd_flag;
        }
        if (self.regs[1] & 0x10) != 0 {
            return prg_page(cart, i32::from((self.regs[1] >> 6) & 3), 32768, addr);
        }
        prg_page(cart, i32::from((self.regs[1] >> 5) & 7), 16384, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr == 0x6000 {
            return self.hrd_flag;
        }
        if (self.regs[1] & 0x10) != 0 {
            return prg_page(cart, i32::from((self.regs[1] >> 6) & 3), 32768, addr);
        }
        prg_page(cart, i32::from((self.regs[1] >> 5) & 7), 16384, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0x8800 {
            0x8000 => self.regs[0] = value,
            0x8800 => self.regs[1] = value,
            _ => {}
        }
        self.update_mirror(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let bank = i32::from(self.regs[0] & 7)
            | i32::from(self.regs[1] & 7)
            | i32::from((self.regs[0] & 0x40) >> 3);
        chr_page(cart, bank, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        w.write_u8(self.hrd_flag);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        self.hrd_flag = r.read_u8()?;
        Ok(())
    }
}
