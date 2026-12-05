//! Mapper 222 — VRC2-like board with protection IRQ counters.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 222.
pub struct Mapper222 {
    prg: [u8; 2],
    chr: [u16; 8],
    mirroring: u8,
    clock_mode: u8,
    pending: u8,
    counter1: u8,
    counter2: u8,
    prescaler: u8,
    irq_asserted: bool,
}

impl Mapper222 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper222 {
        let mut board = Mapper222 {
            prg: [0; 2],
            chr: [0; 8],
            mirroring: 0,
            clock_mode: 0,
            pending: 0,
            counter1: 0,
            counter2: 0,
            prescaler: 0,
            irq_asserted: false,
        };
        board.power_on(cart);
        board
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if (self.mirroring & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }
}

impl Mapper for Mapper222 {
    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.prg = [0; 2];
        for (i, slot) in self.chr.iter_mut().enumerate() {
            *slot = i as u16;
        }
        self.mirroring = 0;
        self.clock_mode = 0;
        self.pending = 0;
        self.counter1 = 0;
        self.counter2 = 0;
        self.prescaler = 0;
        self.irq_asserted = false;
        self.update_mirror(cart);
    }

    // cpuCycle: bit-6 rising-edge prescaler, 4-bit counters,
    // latched pending flag.
    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        let previous = self.prescaler;
        if self.pending != 0 {
            self.prescaler = 0;
        } else {
            self.prescaler = self.prescaler.wrapping_add(1);
        }
        if self.clock_mode != 0 && (previous & 0x40) == 0 && (self.prescaler & 0x40) != 0 {
            self.counter1 = self.counter1.wrapping_add(1);
            if self.counter1 == 0xF {
                self.counter2 = self.counter2.wrapping_add(1);
                if self.counter2 == 0xF {
                    self.pending = 1;
                }
            }
            self.counter1 &= 0xF;
            self.counter2 &= 0xF;
        }
        self.irq_asserted = self.pending != 0;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks8 = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xA000 {
            i32::from(self.prg[0])
        } else if addr < 0xC000 {
            i32::from(self.prg[1])
        } else if addr < 0xE000 {
            0x1E
        } else {
            0x1F
        };
        cart.prg
            .get(((bank & 0x1F).rem_euclid(banks8) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks8 = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xA000 {
            i32::from(self.prg[0])
        } else if addr < 0xC000 {
            i32::from(self.prg[1])
        } else if addr < 0xE000 {
            0x1E
        } else {
            0x1F
        };
        cart.prg
            .get(((bank & 0x1F).rem_euclid(banks8) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let a = (addr & 0xF000)
            | (if (addr & 0x01) != 0 { 1 } else { 0 })
            | (if (addr & 0x02) != 0 { 2 } else { 0 });
        match a & 0xF000 {
            0x8000 | 0xA000 => self.prg[((a >> 13) & 1) as usize] = value,
            0x9000 => {
                self.mirroring = value;
                self.update_mirror(cart);
            }
            0xF000 => match addr & 3 {
                0 => self.clock_mode = 0,
                1 => {
                    self.pending = 0;
                    if self.clock_mode == 0 {
                        self.counter1 = value & 0xF;
                        self.counter2 = value >> 4;
                    }
                }
                2 => self.clock_mode = 1,
                _ => {}
            },
            _ => {
                let index = (((a - 0xB000) >> 11) | ((a >> 1) & 1)) as usize;
                // This board writes both VRC2 nibbles at once; odd addresses
                // are ignored.
                if (a & 1) == 0 {
                    self.chr[index] = u16::from(value);
                }
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let bank = i32::from(self.chr[(addr >> 10) as usize]);
        cart.chr
            .get((bank.rem_euclid(banks) * 1024) as usize | usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let addr = addr & 0x1FFF;
        if cart.chr_is_ram {
            let banks = i32::max(1, cart.chr.len() as i32 / 1024);
            let bank = i32::from(self.chr[(addr >> 10) as usize]);
            let index = (bank.rem_euclid(banks) * 1024) as usize | usize::from(addr & 0x3FF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.prg);
        for x in self.chr {
            w.write_u16(x);
        }
        w.write_u8(self.mirroring);
        w.write_u8(self.clock_mode);
        w.write_u8(self.pending);
        w.write_u8(self.counter1);
        w.write_u8(self.counter2);
        w.write_u8(self.prescaler);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.prg)?;
        for x in &mut self.chr {
            *x = r.read_u16()?;
        }
        self.mirroring = r.read_u8()?;
        self.clock_mode = r.read_u8()?;
        self.pending = r.read_u8()?;
        self.counter1 = r.read_u8()?;
        self.counter2 = r.read_u8()?;
        self.prescaler = r.read_u8()?;
        self.irq_asserted = r.read_bool()?;
        self.update_mirror(cart);
        Ok(())
    }
}
