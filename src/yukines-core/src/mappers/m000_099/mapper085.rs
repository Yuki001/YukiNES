//! Mapper 85 — Konami VRC7, including the YM2413 (OPLL) expansion audio.
//!

use crate::audio::channel::AudioChannel;
use crate::audio::opll::{Opll, TONE_VRC7};
use crate::audio::vrc7;
use crate::error::EmuResult;
use crate::machine::Machine;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::{CartData, RomQuirk};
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
    has_wram: bool,
    preg: [u8; 3],
    creg: [u8; 8],
    mirr: u8,
    irq_latch: u8,
    irq_a: u8,
    irq_control: u8, // D2 cycle mode, D0 enable after acknowledge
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
            has_wram: cart.has_prg_ram(),
            preg: [0; 3],
            creg: [0, 1, 2, 3, 4, 5, 6, 7],
            mirr: if cart.quirk == RomQuirk::Vrc7BootRam { 0x80 } else { 0 },
            irq_latch: 0,
            irq_a: 0,
            irq_control: 0,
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
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        self.has_wram && self.mirr & 0x80 != 0
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn audio_clock(&mut self, machine: Machine) {
        if !self.opll_muted {
            vrc7::clock(
                &mut self.opll,
                &mut self.opll_timer,
                &mut self.opll_out,
                machine,
            );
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
        // Boards without a specified wiring accept either pin. Multicarts
        // pass an already decoded register select on A4.
        let select = match (cart.mapper_number, cart.submapper) {
            (85, 1) => 0x08,
            (85, 2) => 0x10,
            (85, _) => 0x18,
            _ => 0x10,
        };
        let index = u16::from(addr & select != 0);
        match (addr & 0xF000) | (index << 4) {
            0x8000 => self.preg[0] = value,
            0x8010 => self.preg[1] = value,
            0x9000 => self.preg[2] = value,
            0x9010 => {
                if !self.opll_muted {
                    self.opll.write_io(u32::from((addr >> 5) & 1), value);
                }
            }
            0xA000..=0xD010 => {
                let slot = ((addr >> 12) - 0xA) * 2 + index;
                self.creg[usize::from(slot)] = value;
            }
            0xE000 => {
                self.mirr = value & 0x83;
                self.update_mirroring(cart);
                self.opll_muted = value & 0x40 != 0;
                if self.opll_muted {
                    self.opll_out = 0;
                }
            }
            0xE010 => self.set_irq_latch(value),
            0xF000 => {
                self.irq_a = value & 2;
                self.irq_control = value & 5;
                if self.irq_a != 0 {
                    self.irq_count = i32::from(self.irq_latch);
                    self.cycle_count = 0;
                }
                self.irq_asserted = false;
            }
            0xF010 => {
                self.irq_a = self.irq_control & 1;
                self.irq_asserted = false;
            }
            _ => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let bank = self.creg[usize::from((addr >> 10) & 7)];
        cart.read_chr_bank(i32::from(bank), 1024, usize::from(addr))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let bank = self.creg[usize::from((addr >> 10) & 7)];
        cart.write_chr_bank(i32::from(bank), 1024, usize::from(addr), value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.clock_irq(self.irq_control & 4 != 0, 0);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.preg);
        w.write_bytes(&self.creg);
        w.write_u8(self.mirr);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_a);
        w.write_u8(self.irq_control);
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
        self.irq_control = r.read_u8()?;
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
