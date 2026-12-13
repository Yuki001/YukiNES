//! Mapper 117 (Future Media). The same pair of bytes holds either a
//! 16-bit CPU timer or an A12 counter and its reload value.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 117.
pub struct Mapper117 {
    prgreg: [u8; 4],
    chrreg: [u8; 8],
    mirror: u8,
    irq_mode: u8,
    irq_enabled: bool,
    irq_reload: bool,
    irq_count: u8,
    irq_latch: u8,
    irq_asserted: bool,
    a12_filter: u8,
}

impl Mapper117 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper117 {
        Mapper117 {
            prgreg: [0xFC, 0xFD, 0xFE, 0xFF],
            chrreg: [0; 8],
            mirror: 0,
            irq_mode: 0,
            irq_enabled: false,
            irq_reload: false,
            irq_count: 0,
            irq_latch: 0,
            irq_asserted: false,
            a12_filter: 0,
        }
    }
}

impl Mapper for Mapper117 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn clear_irq_line(&mut self) {
        self.irq_asserted = false;
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let prg_banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = i32::from(self.prgreg[((addr >> 13) & 3) as usize]);
        cart.prg
            .get((bank.rem_euclid(prg_banks) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let prg_banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = i32::from(self.prgreg[((addr >> 13) & 3) as usize]);
        cart.prg
            .get((bank.rem_euclid(prg_banks) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0xF000 {
            0x8000 => self.prgreg[(addr & 3) as usize] = value,
            0xA000 if addr & 8 == 0 => self.chrreg[(addr & 7) as usize] = value,
            0xC000 => {
                self.irq_asserted = false;
                match addr & 3 {
                    0 => self.irq_count = value,
                    1 => {
                        self.irq_latch = value;
                        self.irq_reload = true;
                    }
                    2 => self.irq_enabled = false,
                    _ => self.irq_enabled = true,
                }
            }
            0xD000 => {
                self.mirror = value & 3;
                cart.mirroring = match self.mirror {
                    0 => Mirroring::Vertical,
                    1 => Mirroring::Horizontal,
                    2 => Mirroring::SingleLow,
                    _ => Mirroring::SingleHigh,
                };
            }
            0xE000 => self.irq_mode = value & 3,
            _ => {}
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.a12_filter = self.a12_filter.saturating_sub(1);
        if self.irq_enabled && self.irq_mode & 2 == 0 {
            let count = u16::from_le_bytes([self.irq_count, self.irq_latch]);
            if count != 0 {
                [self.irq_count, self.irq_latch] = (count - 1).to_le_bytes();
                if count == 1 {
                    self.irq_asserted = true;
                }
            }
        }
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, addr_bus: u16, _ctx: &PpuBusCtx) {
        if self.irq_mode & 1 == 0 || addr_bus & 0x1000 == 0 {
            return;
        }
        // Pattern fetches within a tile row must not clock the counter
        // again until A12 has stayed low for five CPU cycles.
        if self.a12_filter == 0 && self.irq_mode & 2 != 0 {
            if self.irq_count == 0 || self.irq_reload {
                self.irq_count = self.irq_latch;
            } else {
                self.irq_count -= 1;
            }
            self.irq_reload = false;
            if self.irq_count == 0 && self.irq_enabled {
                self.irq_asserted = true;
            }
        }
        self.a12_filter = 5;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let bank = i32::from(self.chrreg[(addr >> 10) as usize]);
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
        w.write_bytes(&self.prgreg);
        w.write_bytes(&self.chrreg);
        w.write_u8(self.mirror);
        w.write_u8((self.irq_mode & 1) | (u8::from(self.irq_enabled) << 1));
        w.write_u8(self.irq_count);
        w.write_u8(self.irq_latch);
        w.write_bool(self.irq_asserted);
        w.write_bytes(b"F117");
        w.write_u8(self.irq_mode);
        w.write_bool(self.irq_reload);
        w.write_u8(self.a12_filter);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.prgreg)?;
        r.read_into(&mut self.chrreg)?;
        self.mirror = r.read_u8()?;
        let legacy_control = r.read_u8()?;
        self.irq_enabled = legacy_control & 2 != 0;
        self.irq_count = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_asserted = r.read_bool()?;
        if r.consume_prefix(b"F117") {
            self.irq_mode = r.read_u8()?;
            self.irq_reload = r.read_bool()?;
            self.a12_filter = r.read_u8()?;
        } else {
            self.irq_mode = 2 | (legacy_control & 1);
            self.irq_reload = false;
            self.a12_filter = 0;
        }
        Ok(())
    }
}
