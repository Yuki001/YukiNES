//! Mapper 85 — Konami VRC7, including the YM2413 (OPLL) expansion audio.
//!

use crate::audio::channel::AudioChannel;
use crate::audio::opll::{Opll, TONE_VRC7};
use crate::audio::vrc7;
use crate::error::EmuResult;
use crate::machine::Machine;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn mirroring_from(bits: u8) -> Mirroring {
    match bits & 3 {
        0 => Mirroring::Vertical,
        1 => Mirroring::Horizontal,
        2 => Mirroring::SingleLow,
        _ => Mirroring::SingleHigh,
    }
}

fn prg8(cart: &CartData, bank: i32, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / 8192);
    let b = bank.rem_euclid(banks);
    cart.prg
        .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
        .copied()
        .unwrap_or(0)
}

/// Mapper 85.
pub struct MapperVrc7 {
    preg: [u8; 3],
    creg: [u8; 8],
    mirr: u8,
    irq_latch: u8,
    irq_a: u8,
    irq_d: u8,
    irq_count: i32,
    cycle_count: i32,
    irq_asserted: bool,
    // YM2413 (OPLL) FM synth; samples at a fixed 49716 Hz.
    opll: Opll,
    opll_timer: f64,
    opll_out: i32,
    opll_muted: bool, // $E000 bit 6
}

impl MapperVrc7 {
    /// Page outputs before the multicart's outer address lines.
    pub(crate) fn bank_outputs(&self) -> (&[u8; 3], &[u8; 8]) {
        (&self.preg, &self.creg)
    }

    pub(crate) fn set_irq_latch(&mut self, value: u8) {
        self.irq_latch = value;
    }

    pub(crate) fn clock_irq(&mut self, cycle_mode: bool, terminal: u8) {
        if self.irq_a == 0 {
            return;
        }
        if !cycle_mode {
            self.cycle_count += 3;
            if self.cycle_count < 341 {
                return;
            }
            self.cycle_count -= 341;
        }
        let count = (self.irq_count as u8).wrapping_add(1);
        if count == terminal {
            self.irq_count = i32::from(self.irq_latch);
            self.irq_asserted = true;
        } else {
            self.irq_count = i32::from(count);
        }
    }

    /// Creates the board.
    pub fn new(cart: &mut CartData) -> MapperVrc7 {
        let board = MapperVrc7 {
            preg: [0; 3],
            creg: [0, 1, 2, 3, 4, 5, 6, 7],
            mirr: 0,
            irq_latch: 0,
            irq_a: 0,
            irq_d: 0,
            irq_count: 0,
            cycle_count: 0,
            irq_asserted: false,
            opll: Opll::new(3579545, 49716, TONE_VRC7),
            opll_timer: 0.0,
            opll_out: 0,
            opll_muted: false,
        };
        board.update_mirroring(cart);
        board
    }

    fn update_mirroring(&self, cart: &mut CartData) {
        cart.mirroring = mirroring_from(self.mirr);
    }
}

impl Mapper for MapperVrc7 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn audio_clock(&mut self, machine: Machine) {
        if !self.opll_muted {
            vrc7::clock(&mut self.opll, &mut self.opll_timer, &mut self.opll_out, machine);
        }
    }

    fn reset(&mut self, _cart: &mut CartData) {
        self.opll_out = 0;
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        if self.opll_muted {
            0.0
        } else {
            self.opll_out as f32 * vrc7::BOARD_STEP
        }
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Vrc7
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xA000 {
            i32::from(self.preg[0])
        } else if addr < 0xC000 {
            i32::from(self.preg[1])
        } else if addr < 0xE000 {
            i32::from(self.preg[2])
        } else {
            banks - 1
        };
        prg8(cart, bank, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xA000 {
            i32::from(self.preg[0])
        } else if addr < 0xC000 {
            i32::from(self.preg[1])
        } else if addr < 0xE000 {
            i32::from(self.preg[2])
        } else {
            banks - 1
        };
        prg8(cart, bank, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // another two-in-one: fold A3 into A4
        let a = addr | ((addr & 8) << 1);
        if (0xA000..=0xDFFF).contains(&a) {
            let a = a & 0xF010;
            let index = usize::from(((a >> 4) & 1) | ((a - 0xA000) >> 11));
            self.creg[index] = value;
        } else if a == 0x9030 {
            // OPLL (YM2413) register data write
            if !self.opll_muted {
                self.opll.write_io(1, value);
            }
        } else {
            match a & 0xF010 {
                0x8000 => self.preg[0] = value,
                0x8010 => self.preg[1] = value,
                0x9000 => self.preg[2] = value,
                0x9010 => {
                    // OPLL register index; ignored while $E000 bit 6 is set
                    if !self.opll_muted {
                        self.opll.write_io(0, value);
                    }
                }
                0xE000 => {
                    self.mirr = value & 3;
                    self.update_mirroring(cart);
                    // bit 6: writes to $9010/$9030 are disregarded while set
                    self.opll_muted = (value & 0x40) != 0;
                    if self.opll_muted {
                        self.opll_out = 0;
                    }
                }
                0xE010 => {
                    self.set_irq_latch(value);
                    self.irq_asserted = false;
                }
                0xF000 => {
                    self.irq_a = value & 2;
                    self.irq_d = value & 1;
                    if (value & 2) != 0 {
                        self.irq_count = i32::from(self.irq_latch);
                    }
                    self.cycle_count = 0;
                    self.irq_asserted = false;
                }
                _ => {
                    // 0xF010
                    self.irq_a = self.irq_d;
                    self.irq_asserted = false;
                }
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let b = i32::from(self.creg[usize::from(addr >> 10)]).rem_euclid(banks);
        cart.chr
            .get((b * 1024) as usize | usize::from(addr & 0x3FF))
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

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.clock_irq(false, 0);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.preg);
        w.write_bytes(&self.creg);
        w.write_u8(self.mirr);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_a);
        w.write_u8(self.irq_d);
        w.write_i32(self.irq_count);
        w.write_i32(self.cycle_count);
        w.write_bool(self.irq_asserted);
        w.write_f64(self.opll_timer);
        w.write_i32(self.opll_out);
        w.write_bool(self.opll_muted);
        self.opll.save_state(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.preg)?;
        r.read_into(&mut self.creg)?;
        self.mirr = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_a = r.read_u8()?;
        self.irq_d = r.read_u8()?;
        self.irq_count = r.read_i32()?;
        self.cycle_count = r.read_i32()?;
        self.irq_asserted = r.read_bool()?;
        self.opll_timer = r.read_f64()?;
        self.opll_out = r.read_i32()?;
        self.opll_muted = r.read_bool()?;
        self.opll.load_state(r)?;
        self.update_mirroring(cart);
        Ok(())
    }
}
