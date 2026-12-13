//! Mapper 127 — Double Dragon II pirate board.
//!
//! 

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 127.
pub struct Mapper127 {
    prg: [u8; 4],
    chr: [u8; 8],
    nt: [u8; 4],
    nt_ram: Vec<u8>,
    irq_count: u16,
    irq_enabled: bool,
    irq_asserted: bool,
}

impl Mapper127 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper127 {
        Mapper127 {
            prg: [0x0F, 0x0F, 0x0F, 0x0F],
            chr: [0; 8],
            nt: [0; 4],
            nt_ram: vec![0u8; 2048],
            irq_count: 0,
            irq_enabled: false,
            irq_asserted: false,
        }
    }

    fn nt_index(&self, addr: u16) -> usize {
        (usize::from(self.nt[usize::from((addr >> 10) & 3)] & 1) * 1024) | usize::from(addr & 0x3FF)
    }
}

impl Mapper for Mapper127 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let slot = usize::from((addr - 0x8000) >> 13);
        let bank = i32::from(self.prg[slot] & 0x0F) % banks;
        cart.prg
            .get((bank * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0x73 {
            0x00..=0x03 => {
                self.prg[usize::from(addr & 3)] = value;
                self.prg[3] |= 0x0C;
            }
            0x10..=0x13 | 0x20..=0x23 => {
                let index = usize::from(((addr >> 3) & 4) | (addr & 3));
                self.chr[index] = value;
            }
            0x30..=0x33 => self.irq_enabled = true,
            0x40..=0x43 => {
                self.irq_enabled = false;
                self.irq_count = 0;
                self.irq_asserted = false;
            }
            0x50..=0x53 => self.nt[usize::from(addr & 3)] = value,
            _ => {}
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if !self.irq_enabled {
            return;
        }
        self.irq_count = self.irq_count.wrapping_add(1);
        if (self.irq_count & 0x100) != 0 {
            self.irq_asserted = true;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let bank = i32::from(self.chr[usize::from(addr >> 10)] & 0x7F) % banks;
        cart.chr
            .get((bank * 1024) as usize | usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let bank = i32::from(self.chr[usize::from(addr >> 10)] & 0x7F) % banks;
        let index = (bank * 1024) as usize | usize::from(addr & 0x3FF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_ram[self.nt_index(addr)]
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_ram[self.nt_index(addr)]
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        let index = self.nt_index(addr);
        self.nt_ram[index] = value;
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.prg);
        w.write_bytes(&self.chr);
        w.write_bytes(&self.nt);
        w.write_bytes(&self.nt_ram);
        w.write_u16(self.irq_count);
        w.write_bool(self.irq_enabled);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.prg)?;
        r.read_into(&mut self.chr)?;
        r.read_into(&mut self.nt)?;
        r.read_into(&mut self.nt_ram)?;
        self.irq_count = r.read_u16()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_asserted = r.read_bool()?;
        Ok(())
    }
}
