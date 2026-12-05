//! Mapper 117 — Future Media board with a scanline IRQ.
//!
//! PRG and CHR are fully
//! banked, `$D000` selects mirroring, and the scanline counter is driven by a
//! 114-CPU-cycle prescaler (341/3 PPU dots) rather than the A12 hook.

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

/// Mapper 117.
pub struct Mapper117 {
    prgreg: [u8; 4],
    chrreg: [u8; 8],
    mirror: u8,
    irq_a: u8,
    irq_count: u8,
    irq_latch: u8,
    irq_asserted: bool,
    scan_prescaler: i32,
}

impl Mapper117 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper117 {
        Mapper117 {
            prgreg: [0xFC, 0xFD, 0xFE, 0xFF],
            chrreg: [0; 8],
            mirror: 0,
            irq_a: 0,
            irq_count: 0,
            irq_latch: 0,
            irq_asserted: false,
            scan_prescaler: 0,
        }
    }
}

impl Mapper for Mapper117 {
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
        if addr < 0x8004 {
            self.prgreg[(addr & 3) as usize] = value;
        } else if (0xA000..=0xA007).contains(&addr) {
            self.chrreg[(addr & 7) as usize] = value;
        } else {
            match addr {
                0xC001 => self.irq_latch = value,
                0xC003 => {
                    self.irq_count = self.irq_latch;
                    self.irq_a |= 2;
                }
                0xE000 => {
                    self.irq_a &= 1;
                    self.irq_a |= value & 1;
                    self.irq_asserted = false;
                }
                0xC002 => self.irq_asserted = false,
                0xD000 => {
                    self.mirror = value & 1;
                    cart.mirroring = mirror_from_bit((self.mirror & 1) != 0);
                }
                _ => {}
            }
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        // 341/3 CPU cycles per PPU scanline
        self.scan_prescaler += 1;
        if self.scan_prescaler < 114 {
            return;
        }
        self.scan_prescaler = 0;
        if self.irq_a == 3 && self.irq_count != 0 {
            self.irq_count -= 1;
            if self.irq_count == 0 {
                self.irq_a &= 1;
                self.irq_asserted = true;
            }
        }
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
        w.write_u8(self.irq_a);
        w.write_u8(self.irq_count);
        w.write_u8(self.irq_latch);
        w.write_bool(self.irq_asserted);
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
        self.irq_a = r.read_u8()?;
        self.irq_count = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_asserted = r.read_bool()?;
        Ok(())
    }
}
