//! Sunsoft 5B expansion audio: a full YM2149/AY-3-8910 core — three square
//! channels with 12-bit tone periods, a 17-bit noise generator, a 32-step
//! envelope generator with the four continue/attack/alternate/hold shape bits,
//! the register-7 tone/noise mixer and the 5-bit dual-resolution DAC.
//!
//! YM2149F / Sunsoft 5B PSG core state machine
//! `xgm/devices/Sound/legacy/emu2149.c`, Copyright (C) 2001-2004 Mitsutaka
//! Okazaki) with the Sunsoft 5B timing: the chip is clocked at CPU/2 and its
//! counters run at clk/16, i.e. one internal tick every 16 CPU cycles, so a
//! full tone cycle is `32*max(period,1)` CPU cycles.

use crate::audio::calibration::SUNSOFT5B_STEP;
use crate::savestate::{StateReader, StateWriter};
use crate::Machine;

/// 32-step YM2149 logarithmic DAC curve (even entries = the 16 fixed-volume
/// levels). Both top codes reach full scale before the shared amplifier.
const VOLUME_TABLE: [i32; 32] = [
    0, 1, 1, 2, 2, 3, 3, 4, 5, 6, 7, 9, 11, 13, 15, 18, 22, 26, 31, 37, 45, 53, 63, 76, 90, 106,
    127, 151, 180, 214, 255, 255,
];

// Gain reduction in Q27, updated at the PSG tick rate. Zero means unity.
const UNITY: u32 = 1 << 27;

const REG_MASK: [u8; 16] = [
    0xFF, 0x0F, 0xFF, 0x0F, 0xFF, 0x0F, 0x1F, 0x3F, 0x1F, 0x1F, 0x1F, 0xFF, 0xFF, 0x0F, 0xFF, 0xFF,
];

/// Sunsoft 5B audio unit.
#[derive(Clone, Debug)]
pub struct Sunsoft5bAudio {
    reg: [u8; 16],

    // tone generators (timers in emu2149 ticks: one tick per 16 CPU cycles)
    tone_freq: [i32; 3],  // 12-bit periods
    tone_timer: [i32; 3],
    tone_edge: [bool; 3],
    tone_mask: [bool; 3], // reg7 bits 0-2: 1 = disabled

    // noise generator
    noise_mask: [bool; 3], // reg7 bits 3-5: 1 = disabled
    noise_freq: i32,       // reg6 doubled (v1.16)
    noise_timer: i32,
    noise_seed: i32,
    noise_bit: bool,

    // envelope generator
    env_freq: i32, // reg 11/12, 16-bit
    env_timer: i32,
    env_ptr: i32,
    env_face: bool,
    env_pause: bool,
    env_continue: bool,
    env_attack: bool,
    env_alternate: bool,
    env_hold: bool,

    // per-channel volume: (reg 8-10 value) << 1; bit 5 = envelope enable
    volume: [i32; 3],

    reduction: u32,
    tick_divider: u32, // 16 CPU cycles per emu2149 tick
}

impl Default for Sunsoft5bAudio {
    fn default() -> Self {
        Sunsoft5bAudio::new()
    }
}

impl Sunsoft5bAudio {
    /// Creates a powered-on unit.
    pub fn new() -> Sunsoft5bAudio {
        Sunsoft5bAudio {
            reg: [0; 16],
            tone_freq: [0; 3],
            tone_timer: [0; 3],
            tone_edge: [false; 3],
            tone_mask: [false; 3],
            noise_mask: [false; 3],
            noise_freq: 1,
            noise_timer: 0x40,
            noise_seed: 0xFFFF,
            noise_bit: false,
            env_freq: 0,
            env_timer: 1,
            env_ptr: 0,
            env_face: false,
            env_pause: false,
            env_continue: false,
            env_attack: false,
            env_alternate: false,
            env_hold: false,
            volume: [0; 3],
            reduction: 0,
            tick_divider: 0,
        }
    }

    /// Writes one of the 16 YM2149 registers (register index 0-15).
    pub fn write_register(&mut self, reg: usize, value: u8) {
        if reg >= 16 {
            return;
        }
        let value = value & REG_MASK[reg];
        self.reg[reg] = value;
        match reg {
            0 | 2 | 4 => {
                let index = reg >> 1;
                self.tone_freq[index] = (self.tone_freq[index] & 0xF00) | i32::from(value);
            }
            1 | 3 | 5 => {
                let index = reg >> 1;
                self.tone_freq[index] =
                    (self.tone_freq[index] & 0x0FF) | (i32::from(value & 0x0F) << 8);
            }
            6 => {
                self.noise_freq = if value == 0 {
                    1
                } else {
                    (i32::from(value & 0x1F)) << 1
                };
            }
            7 => {
                self.tone_mask[0] = (value & 0x01) != 0;
                self.tone_mask[1] = (value & 0x02) != 0;
                self.tone_mask[2] = (value & 0x04) != 0;
                self.noise_mask[0] = (value & 0x08) != 0;
                self.noise_mask[1] = (value & 0x10) != 0;
                self.noise_mask[2] = (value & 0x20) != 0;
            }
            8..=10 => {
                self.volume[reg - 8] = i32::from(value & 0x1F) << 1;
            }
            11 => {
                self.env_freq = (self.env_freq & 0xFF00) | i32::from(value);
            }
            12 => {
                self.env_freq = (self.env_freq & 0x00FF) | (i32::from(value) << 8);
            }
            13 => {
                self.env_continue = (value & 0x08) != 0;
                self.env_attack = (value & 0x04) != 0;
                self.env_alternate = (value & 0x02) != 0;
                self.env_hold = (value & 0x01) != 0;
                self.env_face = self.env_attack;
                self.env_pause = false;
                self.env_ptr = if self.env_attack { 0 } else { 0x1F };
                self.env_timer = self.env_freq.max(1);
            }
            _ => {}
        }
    }

    /// Clocks once per CPU cycle. The YM2149's internal counters run at
    /// clk/16, so one emu2149 tick happens every 16 CPU cycles.
    pub fn clock(&mut self) {
        self.clock_region(Machine::Ntsc);
    }

    /// The analog recovery time is independent of the console crystal.
    pub fn clock_region(&mut self, machine: Machine) {
        self.tick_divider += 1;
        if self.tick_divider < 16 {
            return;
        }
        self.tick_divider = 0;

        // envelope: one step every EP ticks
        self.env_timer -= 1;
        if self.env_timer <= 0 {
            self.env_timer = self.env_freq.max(1);
            self.step_envelope();
        }

        // noise: LFSR shift every 2*NP ticks
        self.noise_timer -= 1;
        if self.noise_timer <= 0 {
            self.noise_timer = self.noise_freq;
            if (self.noise_seed & 1) != 0 {
                self.noise_seed ^= 0x24000;
            }
            self.noise_seed >>= 1;
        }
        self.noise_bit = (self.noise_seed & 1) != 0;

        // tone: toggle every max(TP,1) ticks
        for i in 0..3 {
            self.tone_timer[i] -= 1;
            if self.tone_timer[i] <= 0 {
                self.tone_timer[i] = self.tone_freq[i].max(1);
                self.tone_edge[i] = !self.tone_edge[i];
            }
        }
        self.clock_amplifier(machine);
    }

    fn clock_amplifier(&mut self, machine: Machine) {
        // Leave a single voice linear. Round the knee over ~16 DAC steps,
        // then approximate the measured 2.7:1 dB slope without log or pow.
        // For x = excess / 255, gain ≈ (1+x)^(1/2.7 - 1).
        let excess = (self.dac_sum() - 255).max(0);
        let target = if excess == 0 {
            0
        } else {
            let x = f64::from(excess);
            let knee = x * x / (x + 16.0);
            (f64::from(UNITY) * 0.63 * knee / (255.0 + 0.75 * knee)) as u32
        };
        // Fast attack (~0.1 ms), 30 ms exponential release. Round changes
        // away from zero so the envelope always returns to exact unity.
        if target > self.reduction {
            self.reduction += (target - self.reduction).div_ceil(11);
        } else if target < self.reduction {
            let ticks = (machine.cpu_rate() * 0.030 / 16.0).round() as u32;
            self.reduction -= (self.reduction - target).div_ceil(ticks);
        }
    }

    pub(crate) fn reset_amplifier(&mut self) {
        self.reduction = 0;
    }

    fn step_envelope(&mut self) {
        if self.env_pause {
            return;
        }
        self.env_ptr = (self.env_ptr + if self.env_face { 1 } else { 0x3F }) & 0x3F;
        if (self.env_ptr & 0x20) != 0 {
            // carry or borrow
            if self.env_continue {
                if self.env_alternate != self.env_hold {
                    self.env_face = !self.env_face;
                }
                if self.env_hold {
                    self.env_pause = true;
                }
                self.env_ptr = if self.env_face { 0 } else { 0x1F };
            } else {
                self.env_pause = true;
                self.env_ptr = 0;
            }
        }
    }

    /// Observing the shared output never advances the envelope.
    pub fn output(&self) -> f32 {
        let gain = (UNITY - self.reduction) as f32 / UNITY as f32;
        -(self.dac_sum() as f32) * SUNSOFT5B_STEP * gain
    }

    fn dac_sum(&self) -> i32 {
        let mut sum = 0;
        for i in 0..3 {
            if (self.tone_mask[i] || self.tone_edge[i]) && (self.noise_mask[i] || self.noise_bit) {
                sum += if (self.volume[i] & 32) != 0 {
                    VOLUME_TABLE[(self.env_ptr & 0x1F) as usize]
                } else {
                    VOLUME_TABLE[(self.volume[i] & 31) as usize]
                };
            }
        }
        sum
    }

    /// Serializes the chip in canonical save-state order.
    pub fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        for i in 0..3 {
            w.write_i32(self.tone_freq[i]);
        }
        for i in 0..3 {
            w.write_i32(self.tone_timer[i]);
        }
        for i in 0..3 {
            w.write_bool(self.tone_edge[i]);
        }
        for i in 0..3 {
            w.write_bool(self.tone_mask[i]);
        }
        for i in 0..3 {
            w.write_bool(self.noise_mask[i]);
        }
        w.write_i32(self.noise_freq);
        w.write_i32(self.noise_timer);
        w.write_i32(self.noise_seed);
        w.write_bool(self.noise_bit);
        w.write_i32(self.env_freq);
        w.write_i32(self.env_timer);
        w.write_i32(self.env_ptr);
        w.write_bool(self.env_face);
        w.write_bool(self.env_pause);
        w.write_bool(self.env_continue);
        w.write_bool(self.env_attack);
        w.write_bool(self.env_alternate);
        w.write_bool(self.env_hold);
        for i in 0..3 {
            w.write_i32(self.volume[i]);
        }
        // Legacy divider values are 0..15, so their upper bits decode as unity.
        w.write_u32((self.reduction << 4) | self.tick_divider);
    }

    /// Restores the state written by [`Sunsoft5bAudio::save_state`].
    pub fn load_state(&mut self, r: &mut StateReader<'_>) -> crate::error::EmuResult<()> {
        for reg in &mut self.reg {
            *reg = r.read_u8()?;
        }
        for i in 0..3 {
            self.tone_freq[i] = r.read_i32()?;
        }
        for i in 0..3 {
            self.tone_timer[i] = r.read_i32()?;
        }
        for i in 0..3 {
            self.tone_edge[i] = r.read_bool()?;
        }
        for i in 0..3 {
            self.tone_mask[i] = r.read_bool()?;
        }
        for i in 0..3 {
            self.noise_mask[i] = r.read_bool()?;
        }
        self.noise_freq = r.read_i32()?;
        self.noise_timer = r.read_i32()?;
        self.noise_seed = r.read_i32()?;
        self.noise_bit = r.read_bool()?;
        self.env_freq = r.read_i32()?;
        self.env_timer = r.read_i32()?;
        self.env_ptr = r.read_i32()?;
        self.env_face = r.read_bool()?;
        self.env_pause = r.read_bool()?;
        self.env_continue = r.read_bool()?;
        self.env_attack = r.read_bool()?;
        self.env_alternate = r.read_bool()?;
        self.env_hold = r.read_bool()?;
        for i in 0..3 {
            self.volume[i] = r.read_i32()?;
        }
        let packed = r.read_u32()?;
        self.tick_divider = packed & 15;
        self.reduction = (packed >> 4).min(UNITY);
        Ok(())
    }
}
