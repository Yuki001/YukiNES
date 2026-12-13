//! Mapper 246 — Fong Shen Bang.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn write_chr_page(cart: &mut CartData, page: i32, size: usize, addr: u16, value: u8) {
    if !cart.chr_is_ram {
        return;
    }
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    if index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 246.
pub struct Mapper246 {
    regs: [u8; 8],
    upper_ram: Vec<u8>,
}

impl Mapper246 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper246 {
        Mapper246 {
            regs: [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0],
            upper_ram: vec![0u8; 4096],
        }
    }
}

impl Mapper for Mapper246 {
    fn power_on(&mut self, _cart: &mut CartData) {
        self.regs = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
        self.upper_ram.fill(0);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x6800..=0x6FFF => cart.wram[usize::from(addr & 0x7FF)],
            0x7000..=0x7FFF => self.upper_ram[usize::from(addr & 0xFFF)],
            _ => 0xFF,
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6800 {
            self.regs[usize::from(addr & 7)] = value;
        } else if addr < 0x7000 {
            cart.wram[usize::from(addr & 0x7FF)] = value;
        } else {
            self.upper_ram[usize::from(addr & 0xFFF)] = value;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let mut bank = self.regs[usize::from((addr >> 13) & 3)];
        // The vector area forces PRG A17 high even with a low bank at $E000.
        if addr & 0xFFE4 == 0xFFE4 {
            bank |= 0x10;
        }
        prg_page(cart, i32::from(bank), 8192, addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks2 = i32::max(1, cart.chr.len() as i32 / 2048);
        let bank = (addr >> 11) as usize;
        let v =
            (i32::from(self.regs[4 + bank]).rem_euclid(banks2)) * 2 + i32::from((addr >> 10) & 1);
        let index = (v * 1024) as usize | usize::from(addr & 0x3FF);
        cart.chr.get(index).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let page = self.regs[4 + usize::from((addr >> 11) & 3)];
        write_chr_page(cart, i32::from(page), 2048, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        w.write_bytes(b"246W");
        w.write_bytes(&self.upper_ram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        if !r.consume_prefix(b"246W") {
            // Older snapshots kept all of $6000-$7FFF in a private buffer.
            r.read_bytes(0x800)?;
            r.read_into(&mut cart.wram[..0x800])?;
        }
        r.read_into(&mut self.upper_ram)?;
        Ok(())
    }
}
