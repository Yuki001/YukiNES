//! VRC6 expansion audio: two pulse channels + one sawtooth.
//!
//! VRC6 expansion audio (two pulse channels + one sawtooth channel):
//! `$9003` halt / 16x / 256x frequency modes, enable-clear phase resets and
//! immediate (timer-independent) volume evaluation. Timing model originally
//! register layout and phase accumulation.

use crate::audio::calibration::PULSE_STEP;
use crate::savestate::{StateReader, StateWriter};

/// One VRC6 square channel.
#[derive(Clone, Copy, Debug, Default)]
struct Square {
    enabled: bool,
    duty: i32, // 0-7
    step: i32, // 0-15
    volume: i32,
    mode: bool, // bit 7: constant volume
    timer: i32,
    frequency: i32, // 12-bit
}

impl Square {
    fn new() -> Square {
        Square {
            timer: 1,
            ..Square::default()
        }
    }

    fn output(&self) -> i32 {
        if !self.enabled {
            0
        } else if self.mode || self.step <= self.duty {
            self.volume
        } else {
            0
        }
    }
}

/// VRC6 audio unit (`$9000-$9003`).
#[derive(Clone, Debug)]
pub struct Vrc6Audio {
    s3: Square,
    s4: Square,

    saw_enabled: bool,
    saw_rate: i32, // 6-bit accumulator rate
    saw_step: i32,
    saw_internal: u8,
    saw_timer: i32,
    saw_frequency: i32,

    halt: bool,           // $9003 bit 0
    frequency_shift: i32, // $9003 bits 1-2: 4 (16x) or 8 (256x)
}

impl Default for Vrc6Audio {
    fn default() -> Self {
        Vrc6Audio::new()
    }
}

impl Vrc6Audio {
    /// Creates a powered-on unit.
    pub fn new() -> Vrc6Audio {
        Vrc6Audio {
            s3: Square::new(),
            s4: Square::new(),
            saw_enabled: false,
            saw_rate: 0,
            saw_step: 0,
            saw_internal: 0,
            saw_timer: 1,
            saw_frequency: 0,
            halt: false,
            frequency_shift: 0,
        }
    }

    /// `index`: 0 = volume/duty/mode, 1 = period low, 2 = period high + enable.
    pub fn write_pulse(&mut self, channel: usize, index: usize, value: u8) {
        let sq = if channel == 0 { &mut self.s3 } else { &mut self.s4 };
        match index {
            0 => {
                sq.volume = i32::from(value & 0x0F);
                sq.duty = i32::from((value & 0x70) >> 4);
                sq.mode = (value & 0x80) != 0;
            }
            1 => sq.frequency = (sq.frequency & 0xF00) | i32::from(value),
            2 => {
                sq.frequency = (sq.frequency & 0x0FF) | (i32::from(value & 0x0F) << 8);
                sq.enabled = (value & 0x80) != 0;
                if !sq.enabled {
                    sq.step = 0;
                }
            }
            _ => {}
        }
    }

    /// `index`: 0 = rate, 1 = period low, 2 = period high + enable.
    pub fn write_saw(&mut self, index: usize, value: u8) {
        match index {
            0 => self.saw_rate = i32::from(value & 0x3F),
            1 => self.saw_frequency = (self.saw_frequency & 0xF00) | i32::from(value),
            2 => {
                self.saw_frequency =
                    (self.saw_frequency & 0x0FF) | (i32::from(value & 0x0F) << 8);
                self.saw_enabled = (value & 0x80) != 0;
                if !self.saw_enabled {
                    // Clearing E forces the accumulator and step to zero; the
                    // frequency divider is NOT reset.
                    self.saw_internal = 0;
                    self.saw_step = 0;
                }
            }
            _ => {}
        }
    }

    /// `$9003`: bit 0 = halt audio, bit 1 = 16x frequency, bit 2 = 256x
    /// frequency (applies to all three channels).
    pub fn write_control(&mut self, value: u8) {
        self.halt = (value & 0x01) != 0;
        self.frequency_shift = if (value & 0x04) != 0 {
            8
        } else if (value & 0x02) != 0 {
            4
        } else {
            0
        };
    }

    /// Clocks once per CPU cycle.
    pub fn clock(&mut self) {
        if self.halt {
            return;
        }
        self.tick_square(0);
        self.tick_square(1);

        if !self.saw_enabled {
            return;
        }
        self.saw_timer -= 1;
        if self.saw_timer == 0 {
            self.saw_timer = ((self.saw_frequency >> self.frequency_shift) & 0x0FFF) + 1;
            self.saw_step = (self.saw_step + 1) % 14;
            if self.saw_step == 0 {
                self.saw_internal = 0;
            } else if (self.saw_step & 1) == 0 {
                self.saw_internal = self.saw_internal.wrapping_add(self.saw_rate as u8);
            }
        }
    }

    fn tick_square(&mut self, channel: usize) {
        let shift = self.frequency_shift;
        let sq = if channel == 0 { &mut self.s3 } else { &mut self.s4 };
        if !sq.enabled {
            return;
        }
        sq.timer -= 1;
        if sq.timer == 0 {
            sq.step = (sq.step + 1) & 0x0F;
            sq.timer = ((sq.frequency >> shift) & 0x0FFF) + 1;
        }
    }

    /// Raw unsigned DAC sum across both pulse channels and the saw channel (`0..=61`).
    pub fn raw_output(&self) -> u8 {
        let saw = if self.saw_enabled {
            i32::from(self.saw_internal >> 3)
        } else {
            0
        };
        (self.s3.output() + self.s4.output() + saw) as u8
    }

    /// Hardware-calibrated linear 6-bit DAC output. One full-volume pulse is
    /// approximately equal to one full-volume 2A03 pulse. Output is evaluated
    /// Immediately from the current phase state, not latched
    /// at timer ticks.
    pub fn output(&self) -> f32 {
        f32::from(self.raw_output()) * PULSE_STEP
    }

    /// Serializes the chip in canonical save-state order.
    pub fn save_state(&self, w: &mut StateWriter) {
        for sq in [&self.s3, &self.s4] {
            w.write_bool(sq.enabled);
            w.write_i32(sq.duty);
            w.write_i32(sq.step);
            w.write_i32(sq.volume);
            w.write_bool(sq.mode);
            w.write_i32(sq.timer);
            w.write_i32(sq.frequency);
        }
        w.write_bool(self.saw_enabled);
        w.write_i32(self.saw_rate);
        w.write_i32(self.saw_step);
        w.write_u8(self.saw_internal);
        w.write_i32(self.saw_timer);
        w.write_i32(self.saw_frequency);
        w.write_bool(self.halt);
        w.write_i32(self.frequency_shift);
    }

    /// Restores the state written by [`Vrc6Audio::save_state`].
    pub fn load_state(&mut self, r: &mut StateReader<'_>) -> crate::error::EmuResult<()> {
        for sq in [&mut self.s3, &mut self.s4] {
            sq.enabled = r.read_bool()?;
            sq.duty = r.read_i32()?;
            sq.step = r.read_i32()?;
            sq.volume = r.read_i32()?;
            sq.mode = r.read_bool()?;
            sq.timer = r.read_i32()?;
            sq.frequency = r.read_i32()?;
        }
        self.saw_enabled = r.read_bool()?;
        self.saw_rate = r.read_i32()?;
        self.saw_step = r.read_i32()?;
        self.saw_internal = r.read_u8()?;
        self.saw_timer = r.read_i32()?;
        self.saw_frequency = r.read_i32()?;
        self.halt = r.read_bool()?;
        self.frequency_shift = r.read_i32()?;
        Ok(())
    }
}
