//! Mappers 64 (Tengen 800032 "RAMBO-1") and 158 (Tengen 800037).
//!
//! Including
//! `irq_clock_064` reload offsets and the mapper 158 per-quadrant CIRAM A10.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg8(cart: &CartData, bank: i32, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / 8192);
    let b = bank.rem_euclid(banks);
    cart.prg
        .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
        .copied()
        .unwrap_or(0)
}

/// Mappers 64 and 158.
pub struct Mapper064 {
    has_wram: bool,
    is158: bool,
    cmd: u8,
    mirr: u8,
    regs: [u8; 11],
    chr_bank: [i32; 8],
    rmode: u8,
    irq_mode: u8,
    irq_count: u8,
    irq_latch: u8,
    irq_a: u8,
    irq_asserted: bool,
    // A12 scanline filter
    ppu_cycle: i64,
    last_a12_high_cycle: i64,
    // CPU-cycle IRQ accumulator (`RAMBO1IRQHook` smallcount)
    small_count: i32,
    // reload offset and assert delay
    irq_delay: u8,
    plus_clock: u8,
    irq_reload: bool,
    // mapper 158 per-quadrant CIRAM A10
    nt_map: [u8; 4],
    nt_ram: Vec<u8>,
}

impl Mapper064 {
    /// Creates the board (`is158` selects the Alien Syndrome variant).
    pub fn new(is158: bool, cart: &mut CartData) -> Mapper064 {
        let mut board = Mapper064 {
            has_wram: cart.has_prg_ram(),
            is158,
            cmd: 0,
            mirr: 0,
            regs: [0xFF; 11],
            chr_bank: [0; 8],
            rmode: 0,
            irq_mode: 0,
            irq_count: 0,
            irq_latch: 0,
            irq_a: 0,
            irq_asserted: false,
            ppu_cycle: 0,
            last_a12_high_cycle: -16,
            small_count: 0,
            irq_delay: 0,
            plus_clock: 0,
            irq_reload: false,
            nt_map: [0; 4],
            nt_ram: vec![0u8; 2048],
        };
        board.sync_chr(cart);
        board.update_mirroring(cart);
        board
    }

    /// CHR write wrapper (mapper 158 also drives CIRAM A10 per quadrant).
    fn c_wrap(&mut self, cart: &CartData, addr: i32, value: u8) {
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let index = usize::from((addr as u16) >> 10);
        self.chr_bank[index & 7] = i32::from(value).rem_euclid(banks);
        if self.is158 && addr < 0x1000 {
            self.nt_map[usize::from((addr as u16) >> 10) & 3] = (value >> 7) & 1;
        }
    }

    fn sync_chr(&mut self, cart: &CartData) {
        // index bit 7 inverts CHR A12 (page XOR 0x1000)
        let swap = i32::from(self.cmd & 0x80) << 5;
        if (self.cmd & 0x20) != 0 {
            self.c_wrap(cart, swap, self.regs[0]);
            self.c_wrap(cart, 0x0400 ^ swap, self.regs[8]);
            self.c_wrap(cart, 0x0800 ^ swap, self.regs[1]);
            self.c_wrap(cart, 0x0C00 ^ swap, self.regs[9]);
        } else {
            self.c_wrap(cart, swap, self.regs[0] & 0xFE);
            self.c_wrap(cart, 0x0400 ^ swap, (self.regs[0] & 0xFE) | 1);
            self.c_wrap(cart, 0x0800 ^ swap, self.regs[1] & 0xFE);
            self.c_wrap(cart, 0x0C00 ^ swap, (self.regs[1] & 0xFE) | 1);
        }
        self.c_wrap(cart, 0x1000 ^ swap, self.regs[2]);
        self.c_wrap(cart, 0x1400 ^ swap, self.regs[3]);
        self.c_wrap(cart, 0x1800 ^ swap, self.regs[4]);
        self.c_wrap(cart, 0x1C00 ^ swap, self.regs[5]);
    }

    fn update_mirroring(&self, cart: &mut CartData) {
        if self.is158 {
            return; // mapper 158 manages mirroring via CHR pages
        }
        cart.mirroring = if (self.mirr & 1) != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }

    fn prg_map(&self, cart: &CartData, addr: u16) -> i32 {
        // index bit 6 rotates the three switchable banks
        let prg_swap = (self.cmd & 0x40) != 0;
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xA000 {
            i32::from(if prg_swap {
                self.regs[10]
            } else {
                self.regs[6]
            })
        } else if addr < 0xC000 {
            i32::from(if prg_swap { self.regs[6] } else { self.regs[7] })
        } else if addr < 0xE000 {
            i32::from(if prg_swap {
                self.regs[7]
            } else {
                self.regs[10]
            })
        } else {
            -1 // ~0 -> last bank
        };
        let mut b = bank & (banks - 1);
        if b < 0 {
            b += banks;
        }
        b
    }

    /// `RAMBO1HBHook`, driven from [`Mapper::ppu_clock`] via the 16-dot A12
    /// filter. Only clocks when `IRQmode == 0`.
    fn scanline_irq(&mut self) {
        if self.irq_mode != 0 {
            return;
        }
        self.rmode = 0;
        self.clock_irq();
    }

    /// reload through the latch with the plus_clock
    /// offset; the IRQ asserts two CPU cycles after the counter hits zero.
    fn clock_irq(&mut self) {
        if self.irq_count == 0 {
            self.irq_count =
                self.irq_latch
                    .wrapping_add(if self.irq_reload { self.plus_clock } else { 0 });
            if self.irq_count == 0 && self.irq_reload && self.irq_a != 0 {
                self.irq_delay = 2;
            }
        } else {
            self.irq_count -= 1;
            if self.irq_count == 0 && self.irq_a != 0 {
                self.irq_delay = 2;
            }
        }
        self.irq_reload = false;
    }

    fn nt_index(&self, addr: u16) -> usize {
        (usize::from(self.nt_map[usize::from((addr >> 10) & 3)]) << 10) | usize::from(addr & 0x3FF)
    }
}

impl Mapper for Mapper064 {
    fn wram_enabled(&self) -> bool {
        self.has_wram
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.is158, cart);
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn handles_nametables(&self) -> bool {
        self.is158
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg8(cart, self.prg_map(cart, addr), addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg8(cart, self.prg_map(cart, addr), addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0xF001 {
            0xA000 => {
                if !self.is158 {
                    self.mirr = (value & 1) ^ 1;
                    self.update_mirroring(cart);
                }
            }
            0x8000 => {
                self.cmd = value;
                self.sync_chr(cart);
            }
            0x8001 => {
                if (self.cmd & 0xF) < 10 {
                    self.regs[usize::from(self.cmd & 0xF)] = value;
                } else if (self.cmd & 0xF) == 0xF {
                    self.regs[10] = value;
                }
                self.sync_chr(cart);
            }
            0xC000 => self.irq_latch = value,
            0xC001 => {
                // counter restarts through the reload flag
                self.rmode = 1;
                self.small_count = 0;
                self.irq_count = 0;
                self.irq_reload = true;
                self.plus_clock = if self.ppu_cycle - self.last_a12_high_cycle < 16 {
                    0
                } else {
                    1
                };
                self.irq_mode = value & 1;
            }
            0xE000 => {
                self.irq_a = 0;
                self.irq_asserted = false;
            }
            _ => self.irq_a = 1, // 0xE001
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let b = self.chr_bank[usize::from(addr >> 10)].rem_euclid(banks);
        cart.chr
            .get((b * 1024) as usize | usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let b = self.chr_bank[usize::from(addr >> 10)].rem_euclid(banks);
        let index = (b * 1024) as usize | usize::from(addr & 0x3FF);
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

    fn ppu_clock(&mut self, _cart: &mut CartData, addr_bus: u16, _ctx: &PpuBusCtx) {
        self.ppu_cycle += 1;
        if (addr_bus & 0x1000) != 0 {
            if self.ppu_cycle - self.last_a12_high_cycle >= 16 {
                self.scanline_irq();
            }
            self.last_a12_high_cycle = self.ppu_cycle;
        }
    }

    /// `RAMBO1IRQHook` (`IRQmode == 1`); also counts down the assert delay
    /// Every CPU cycle.
    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_delay != 0 {
            self.irq_delay -= 1;
            if self.irq_delay == 0 {
                self.irq_asserted = true;
            }
        }
        if self.irq_mode == 0 {
            return;
        }
        self.small_count += 1;
        while self.small_count >= 4 {
            self.small_count -= 4;
            self.clock_irq();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        w.write_u8(self.cmd);
        w.write_u8(self.mirr);
        w.write_u8(self.rmode);
        w.write_u8(self.irq_mode);
        w.write_u8(self.irq_count);
        w.write_u8(self.irq_a);
        w.write_u8(self.irq_latch);
        w.write_bool(self.irq_asserted);
        w.write_i64(self.ppu_cycle);
        w.write_i64(self.last_a12_high_cycle);
        w.write_i32(self.small_count);
        w.write_u8(self.irq_delay);
        w.write_u8(self.plus_clock);
        w.write_bool(self.irq_reload);
        if self.is158 {
            w.write_bytes(&self.nt_map);
            w.write_bytes(&self.nt_ram);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        self.cmd = r.read_u8()?;
        self.mirr = r.read_u8()?;
        self.rmode = r.read_u8()?;
        self.irq_mode = r.read_u8()?;
        self.irq_count = r.read_u8()?;
        self.irq_a = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_asserted = r.read_bool()?;
        self.ppu_cycle = r.read_i64()?;
        self.last_a12_high_cycle = r.read_i64()?;
        self.small_count = r.read_i32()?;
        self.irq_delay = r.read_u8()?;
        self.plus_clock = r.read_u8()?;
        self.irq_reload = r.read_bool()?;
        if self.is158 {
            r.read_into(&mut self.nt_map)?;
            r.read_into(&mut self.nt_ram)?;
        }
        self.sync_chr(cart);
        self.update_mirroring(cart);
        Ok(())
    }
}
