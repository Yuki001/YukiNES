//! TK-8007 nibble protocol and 3-bit ADPCM playback.

use std::collections::VecDeque;
use std::f64::consts::PI;

use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

const FRAMES: usize = 12;
const FRAME_BYTES: usize = 8;
const FRAME_SAMPLES: u32 = 21;
const STEP: [[i16; 21]; 4] = [
    [
        0, 1, 1, 1, 1, 1, 2, 2, 2, 3, 3, 4, 5, 5, 6, 7, 8, 10, 11, 13, 15,
    ],
    [
        1, 3, 3, 3, 4, 4, 6, 6, 7, 9, 10, 12, 15, 16, 19, 22, 25, 30, 34, 40, 46,
    ],
    [
        3, 5, 5, 6, 7, 8, 10, 11, 13, 16, 18, 21, 25, 28, 32, 38, 43, 51, 58, 68, 78,
    ],
    [
        4, 7, 7, 8, 10, 11, 14, 15, 18, 22, 25, 29, 35, 39, 45, 53, 60, 71, 81, 95, 109,
    ],
];

#[derive(Clone, Copy, Default)]
struct Biquad {
    gain: f64,
    d1: f64,
    d2: f64,
    w1: f64,
    w2: f64,
}

pub(super) struct TaikeeAdpcm {
    clock_divider: u8,
    count: u32,
    period: u32,
    command: u8,
    latch: u8,
    data: u8,
    clock: bool,
    ready: bool,
    index: u8,
    output: i8,
    input: [u8; FRAME_BYTES],
    input_len: u8,
    bytes_left: u8,
    frames: VecDeque<u64>,
    filter: [Biquad; 10],
    filtered: f64,
}

impl Default for TaikeeAdpcm {
    fn default() -> Self {
        let mut chip = Self {
            clock_divider: 0,
            count: 0,
            period: 512,
            command: 0xFF,
            latch: 0,
            data: 0,
            clock: false,
            ready: true,
            index: 0,
            output: 0,
            input: [0; FRAME_BYTES],
            input_len: 0,
            bytes_left: 0,
            frames: VecDeque::with_capacity(FRAMES),
            filter: [Biquad::default(); 10],
            filtered: 0.0,
        };
        chip.recalc_filter();
        chip
    }
}

impl TaikeeAdpcm {
    pub fn status(&self, pad: u8) -> u8 {
        (pad & !0x18) | (u8::from(self.ready) << 4) | (u8::from(!self.clock) << 3)
    }

    pub fn set_data(&mut self, value: u8) {
        self.data = value & 15;
    }

    pub fn set_clock(&mut self, clock: bool) {
        if clock && !self.clock {
            self.latch = self.data << 4;
        } else if !clock && self.clock {
            self.receive(self.latch | self.data);
        }
        self.clock = clock;
    }

    fn receive(&mut self, value: u8) {
        if self.command == 0x55 && value == 0xAA {
            // External clock and filter survive an MCU reset at the same period.
            let divider = self.clock_divider;
            let filter = self.filter;
            let filtered = self.filtered;
            let same_period = self.period == 512;
            *self = Self::default();
            self.clock_divider = divider;
            if same_period {
                self.filter = filter;
                self.filtered = filtered;
            }
            return;
        }
        if self.bytes_left == 0 {
            self.command = value;
            self.input_len = 0;
            match value {
                0x03 => {
                    self.bytes_left = 2;
                    self.index = 0;
                    self.output = 0;
                }
                0x04 => {
                    self.frames.clear();
                    self.bytes_left = (FRAMES * FRAME_BYTES) as u8;
                }
                0x06 if self.frames.len() < FRAMES => {
                    self.ready = true;
                    self.bytes_left = FRAME_BYTES as u8;
                }
                0x07 => {
                    self.frames.clear();
                    self.index = 0;
                    self.output = 0;
                }
                _ => {}
            }
            return;
        }

        self.bytes_left -= 1;
        // The flush command consumes 96 bytes without enqueuing playback frames.
        if self.command == 0x04 {
            return;
        }
        self.input[usize::from(self.input_len)] = value;
        self.input_len += 1;
        if self.command == 0x03 && self.bytes_left == 0 {
            let period = u32::from(u16::from_le_bytes([self.input[0], self.input[1]]));
            // Treat zero as the wrap of the 16-bit period counter.
            let period = if period == 0 { 0x10000 } else { period };
            if self.period != period {
                self.period = period;
                self.count %= period * FRAME_SAMPLES;
                self.recalc_filter();
            }
            self.input_len = 0;
        } else if self.input_len == FRAME_BYTES as u8 {
            let frame = u64::from_le_bytes(self.input);
            self.frames
                .push_back(if frame >> 63 != 0 { 0 } else { frame });
            self.input_len = 0;
            if self.command == 0x06 && self.frames.len() < FRAMES {
                self.bytes_left = FRAME_BYTES as u8;
            }
            if self.frames.len() == FRAMES {
                self.ready = false;
            }
        }
    }

    fn recalc_filter(&mut self) {
        // Butterworth.cpp: ten second-order sections, at the OneBus CPU rate.
        let rate = 1_789_772.0;
        let cutoff = (4_090_090.0 / f64::from(self.period) / 2.0).min(rate * 0.499);
        let a = (PI * cutoff / rate).tan();
        let a2 = a * a;
        let n = self.filter.len() as f64;
        for (i, section) in self.filter.iter_mut().enumerate() {
            let r = (PI * (2.0 * i as f64 + 1.0) / (4.0 * n)).sin();
            let s = a2 + 2.0 * a * r + 1.0;
            *section = Biquad {
                gain: a2 / s,
                d1: 2.0 * (1.0 - a2) / s,
                d2: -(a2 - 2.0 * a * r + 1.0) / s,
                ..Biquad::default()
            };
        }
    }

    pub fn tick(&mut self) {
        self.clock_divider += 16;
        while self.clock_divider >= 7 {
            self.clock_divider -= 7;
            self.count += 1;
            if self.count % self.period == 0 {
                if let Some(frame) = self.frames.front_mut() {
                    let code = *frame as usize & 7;
                    *frame >>= 3;
                    let magnitude = code & 3;
                    let step = STEP[magnitude][usize::from(self.index)];
                    let delta = if code & 4 == 0 { step } else { -step };
                    self.output = (i16::from(self.output) + delta).clamp(-128, 127) as i8;
                    self.index = (self.index + [0, 0, 3, 5][magnitude])
                        .saturating_sub(1)
                        .min(20);
                }
                if self.count == self.period * FRAME_SAMPLES {
                    self.count = 0;
                    self.frames.pop_front();
                }
            }
        }

        let mut x = f64::from(self.output) * 256.0 + 1e-15;
        for section in &mut self.filter {
            let w0 = section.d1 * section.w1 + section.d2 * section.w2 + x;
            x = section.gain * (w0 + 2.0 * section.w1 + section.w2);
            section.w2 = section.w1;
            section.w1 = w0;
        }
        self.filtered = x;
    }

    pub fn level(&self) -> f32 {
        self.filtered.trunc() as f32 / 32768.0
    }

    pub fn save(&self, w: &mut StateWriter) {
        for value in [
            self.clock_divider,
            self.command,
            self.latch,
            self.data,
            self.index,
            self.output as u8,
            self.input_len,
            self.bytes_left,
        ] {
            w.write_u8(value);
        }
        w.write_bool(self.clock);
        w.write_bool(self.ready);
        w.write_u32(self.count);
        w.write_u32(self.period);
        w.write_bytes(&self.input);
        w.write_u8(self.frames.len() as u8);
        // Fixed capacity keeps the Libretro serialized size stable during playback.
        for frame in self
            .frames
            .iter()
            .copied()
            .chain(std::iter::repeat(0))
            .take(FRAMES)
        {
            w.write_i64(frame as i64);
        }
        w.write_f64(self.filtered);
        for section in &self.filter {
            w.write_f64(section.w1);
            w.write_f64(section.w2);
        }
    }

    pub fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.clock_divider = r.read_u8()?;
        self.command = r.read_u8()?;
        self.latch = r.read_u8()?;
        self.data = r.read_u8()?;
        self.index = r.read_u8()?;
        self.output = r.read_u8()? as i8;
        self.input_len = r.read_u8()?;
        self.bytes_left = r.read_u8()?;
        self.clock = r.read_bool()?;
        self.ready = r.read_bool()?;
        self.count = r.read_u32()?;
        self.period = r.read_u32()?;
        r.read_into(&mut self.input)?;
        let frames = usize::from(r.read_u8()?);
        if frames > FRAMES
            || self.index > 20
            || usize::from(self.input_len) >= FRAME_BYTES
            || self.clock_divider >= 7
            || !(1..=0x10000).contains(&self.period)
            || self.count >= self.period * FRAME_SAMPLES
            || usize::from(self.bytes_left).div_ceil(FRAME_BYTES) > FRAMES - frames
        {
            return Err(EmuError::corrupt_state("Invalid TK-8007 ADPCM state."));
        }
        self.frames.clear();
        for index in 0..FRAMES {
            let frame = r.read_i64()? as u64;
            if index < frames {
                self.frames.push_back(frame);
            }
        }
        self.recalc_filter();
        self.filtered = r.read_f64()?;
        for section in &mut self.filter {
            section.w1 = r.read_f64()?;
            section.w2 = r.read_f64()?;
        }
        Ok(())
    }
}
