//! Mappers 56 (UNL KS202) and 142 (UNL KS7032) — FDS conversions.
//!
//! `is_ks7032`
//! selects the mapper 142 wire-up: KS202 keeps WRAM at `$6000-$7FFF` and 1 KiB
//! CHR banks, KS7032 maps PRG bank 3 there and a flat 8 KiB CHR page.
//!
//! The IRQ is a 16-bit CPU-cycle counter that reloads from the nibble-written
//! latch and asserts at `$FFFF`.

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

/// Mappers 56 and 142.
pub struct MapperKs7032 {
    reg: [u8; 8],
    creg: [u8; 8],
    mirr: u8,
    cmd: u8,
    irqa: u8,
    irq_count: i32,
    irq_latch: i32,
    irq_asserted: bool,
    is_ks7032: bool,
}

impl MapperKs7032 {
    /// Creates the board (`is_ks7032` selects mapper 142 over mapper 56).
    pub fn new(is_ks7032: bool, _cart: &mut CartData) -> MapperKs7032 {
        MapperKs7032 {
            reg: [0; 8],
            creg: [0; 8],
            mirr: 0,
            cmd: 0,
            irqa: 0,
            irq_count: 0,
            irq_latch: 0,
            irq_asserted: false,
            is_ks7032,
        }
    }
}

impl Mapper for MapperKs7032 {
    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    // KS202 has WRAM at $6000-$7FFF; KS7032 has PRG bank 3 there
    fn wram_enabled(&self) -> bool {
        !self.is_ks7032
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, i32::from(self.reg[3]), 8192, addr)
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = match addr {
            a if a < 0xA000 => i32::from(self.reg[0]),
            a if a < 0xC000 => i32::from(self.reg[1]),
            a if a < 0xE000 => i32::from(self.reg[2]),
            _ => -1, // setprg8(0xE000, ~0)
        };
        prg_page(cart, bank, 8192, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = match addr {
            a if a < 0xA000 => i32::from(self.reg[0]),
            a if a < 0xC000 => i32::from(self.reg[1]),
            a if a < 0xE000 => i32::from(self.reg[2]),
            _ => -1,
        };
        prg_page(cart, bank, 8192, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0xF000 {
            0x8000 => self.irq_latch = (self.irq_latch & 0xFFF0) | i32::from(value & 0x0F),
            0x9000 => self.irq_latch = (self.irq_latch & 0xFF0F) | (i32::from(value & 0x0F) << 4),
            0xA000 => self.irq_latch = (self.irq_latch & 0xF0FF) | (i32::from(value & 0x0F) << 8),
            0xB000 => self.irq_latch = (self.irq_latch & 0x0FFF) | (i32::from(value) << 12),
            0xC000 => {
                self.irqa = value & 0xF;
                if self.irqa != 0 {
                    self.irq_count = self.irq_latch;
                }
                self.irq_asserted = false;
            }
            0xD000 => self.irq_asserted = false,
            0xE000 => self.cmd = value & 7,
            0xF000 => {
                let bank = i32::from(self.cmd) - 1;
                if (0..3).contains(&bank) {
                    let b = bank as usize;
                    self.reg[b] = (self.reg[b] & 0x10) | (value & 0x0F);
                } else if bank == 3 {
                    self.reg[3] = value;
                }
                match addr & 0xFC00 {
                    0xF000 => {
                        if (0..8).contains(&bank) && (addr & 3) < 3 {
                            let b = bank as usize;
                            self.reg[b] = (self.reg[b] & 0x0F) | (value & 0x10);
                        }
                    }
                    0xF800 => {
                        self.mirr = value & 1;
                        if !self.is_ks7032 {
                            cart.mirroring = if self.mirr != 0 {
                                Mirroring::Vertical
                            } else {
                                Mirroring::Horizontal
                            };
                        }
                    }
                    _ => self.creg[usize::from(addr & 7)] = value,
                }
            }
            _ => {}
        }
    }

    // UNLSMB2JIRQHook: 16-bit CPU-cycle counter, reload + IRQ at 0xFFFF
    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irqa == 0 {
            return;
        }
        self.irq_count += 1;
        if self.irq_count >= 0xFFFF {
            self.irq_count = self.irq_latch;
            self.irq_asserted = true;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        if self.is_ks7032 {
            return chr_page(cart, 0, 8192, addr); // setchr8(0)
        }
        chr_page(cart, i32::from(self.creg[usize::from(addr >> 10)]), 1024, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        w.write_bytes(&self.creg);
        w.write_u8(self.mirr);
        w.write_u8(self.cmd);
        w.write_u8(self.irqa);
        w.write_i32(self.irq_count);
        w.write_i32(self.irq_latch);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        r.read_into(&mut self.creg)?;
        self.mirr = r.read_u8()?;
        self.cmd = r.read_u8()?;
        self.irqa = r.read_u8()?;
        self.irq_count = r.read_i32()?;
        self.irq_latch = r.read_i32()?;
        self.irq_asserted = r.read_bool()?;
        Ok(())
    }
}
