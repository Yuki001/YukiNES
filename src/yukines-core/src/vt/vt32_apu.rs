//! VT32 sample engines and arithmetic unit.

use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

const DEFAULT_PERIOD: u8 = 0x6F;
const CHANNEL_BITS: [u8; 2] = [0x10, 0x08];
const INDEX: [i32; 8] = [-1, -1, -1, -1, 1, 2, 4, 6];
const STEP: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

#[derive(Default)]
struct Channel {
    address: u32,
    remaining: u8,
    sample: i16,
    playing: bool,
    adpcm: bool,
    step_index: u8,
    second_nibble: bool,
}

impl Channel {
    fn start(&mut self, address: u32, adpcm: bool) {
        *self = Self {
            address,
            playing: true,
            adpcm,
            ..Self::default()
        };
    }

    fn stop(&mut self) {
        self.playing = false;
        self.sample = 0;
        self.remaining = 0;
    }

    fn clock(&mut self, period: u8, prg: &[u8]) {
        if !self.playing {
            return;
        }
        if self.remaining == 0 {
            if prg.is_empty() {
                self.stop();
                return;
            }
            let address = self.address as usize % prg.len();
            let value = prg[address];
            if self.adpcm {
                if value == 0 && prg[(address + 1) % prg.len()] == 0xFF {
                    self.stop();
                    return;
                }
                let nibble = if self.second_nibble {
                    self.address = (address + 1) as u32;
                    value & 15
                } else {
                    value >> 4
                };
                self.second_nibble = !self.second_nibble;
                let step = STEP[usize::from(self.step_index)];
                let mut delta = step >> 3;
                for bit in 0..3 {
                    if nibble & (4 >> bit) != 0 {
                        delta += step >> bit;
                    }
                }
                if nibble & 8 != 0 {
                    delta = -delta;
                }
                self.sample = (i32::from(self.sample) + delta).clamp(-2048, 2047) as i16;
                self.step_index = (i32::from(self.step_index) + INDEX[usize::from(nibble & 7)])
                    .clamp(0, 88) as u8;
            } else {
                if value == 0xFF {
                    self.stop();
                    return;
                }
                self.address = (address + 1) as u32;
                self.sample = (i16::from(value) - 0x80) << 4;
            }
            self.remaining = period;
        }
        self.remaining -= 1;
    }

    fn save(&self, w: &mut StateWriter) {
        w.write_u32(self.address);
        w.write_u8(self.remaining);
        w.write_i16(self.sample);
        w.write_bool(self.playing);
        w.write_bool(self.adpcm);
        w.write_u8(self.step_index);
        w.write_bool(self.second_nibble);
    }

    fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.address = r.read_u32()?;
        self.remaining = r.read_u8()?;
        self.sample = r.read_i16()?;
        self.playing = r.read_bool()?;
        self.adpcm = r.read_bool()?;
        self.step_index = r.read_u8()?;
        self.second_nibble = r.read_bool()?;
        if self.step_index > 88 || !(-2048..=2047).contains(&self.sample) {
            return Err(EmuError::corrupt_state(
                "Invalid VT32 sample decoder state.",
            ));
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Alu {
    operand14: u32,
    operand56: u16,
    operand67: u16,
    pub(crate) busy: u8,
}

impl Alu {
    pub(crate) fn read(&self, addr: u16) -> Option<u8> {
        let bytes = self.operand14.to_le_bytes();
        let product_or_remainder = self.operand56.to_le_bytes();
        match addr {
            0x4130..=0x4133 | 0x4138..=0x413B => Some(bytes[usize::from(addr & 3)]),
            0x4134..=0x4135 | 0x413C..=0x413D => Some(product_or_remainder[usize::from(addr & 1)]),
            0x4136 => Some(self.busy),
            _ => None,
        }
    }

    pub(crate) fn write(&mut self, addr: u16, value: u8) {
        match addr {
            0x4130..=0x4133 => {
                let mut bytes = self.operand14.to_le_bytes();
                bytes[usize::from(addr & 3)] = value;
                self.operand14 = u32::from_le_bytes(bytes);
            }
            0x4134 => self.operand56 = (self.operand56 & 0xFF00) | u16::from(value),
            0x4135 => {
                self.operand56 = (self.operand56 & 0xFF) | (u16::from(value) << 8);
                self.operand14 = (self.operand14 & 0xFFFF) * u32::from(self.operand56);
                self.busy = 16;
            }
            0x4136 => self.operand67 = (self.operand67 & 0xFF00) | u16::from(value),
            0x4137 => {
                self.operand67 = (self.operand67 & 0xFF) | (u16::from(value) << 8);
                let divisor = u32::from(self.operand67);
                if divisor != 0 {
                    self.operand56 = (self.operand14 % divisor) as u16;
                    self.operand14 /= divisor;
                    self.busy = 32;
                }
            }
            _ => unreachable!(),
        }
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_u32(self.operand14);
        w.write_u16(self.operand56);
        w.write_u16(self.operand67);
        w.write_u8(self.busy);
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.operand14 = r.read_u32()?;
        self.operand56 = r.read_u16()?;
        self.operand67 = r.read_u16()?;
        self.busy = r.read_u8()?;
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    gain: f64,
    feedback: [f64; 2],
    delay: [f64; 2],
}

struct PcmFilter {
    // Period 0 selects the reference power-on filter (10th order, 4800 Hz).
    // A $4032 write selects the 20th-order filter at half the PCM rate.
    period: u16,
    stages: [Biquad; 10],
}

impl PcmFilter {
    fn new(period: u16) -> Self {
        let mut stages = [Biquad::default(); 10];
        let (count, ratio) = if period == 0 {
            (5, 4800.0 / 1_789_773.0)
        } else {
            (10, 0.5 / f64::from(period))
        };
        let pi = std::f64::consts::PI;
        let a = (pi * ratio).tan();
        let a2 = a * a;
        for (i, stage) in stages[..count].iter_mut().enumerate() {
            let r = (pi * (2 * i + 1) as f64 / (4 * count) as f64).sin();
            let scale = a2 + 2.0 * a * r + 1.0;
            stage.gain = a2 / scale;
            stage.feedback = [2.0 * (1.0 - a2) / scale, -(a2 - 2.0 * a * r + 1.0) / scale];
        }
        Self { period, stages }
    }

    fn output(&mut self, mut value: f64) -> f64 {
        // Period 1 puts the cutoff at Nyquist, where the cascade is unity.
        if self.period == 1 {
            return value;
        }
        let count = if self.period == 0 { 5 } else { 10 };
        for stage in &mut self.stages[..count] {
            let [last, previous] = stage.delay;
            let next = stage.feedback[0] * last + stage.feedback[1] * previous + value;
            value = stage.gain * (next + 2.0 * last + previous);
            stage.delay = [next, last];
        }
        value
    }
}

pub(crate) struct Vt32Apu {
    address: u32,
    period: u8,
    channels: [Channel; 2],
    alu: Alu,
    filter: PcmFilter,
    pub low_pass: bool,
    pub stereo_accum: f64,
}

impl Default for Vt32Apu {
    fn default() -> Self {
        Self {
            address: 0,
            period: DEFAULT_PERIOD,
            channels: std::array::from_fn(|_| Channel::default()),
            alu: Alu::default(),
            filter: PcmFilter::new(0),
            low_pass: true,
            stereo_accum: 0.0,
        }
    }
}

impl Vt32Apu {
    pub fn set_cutoff_period(&mut self, period: u16) {
        self.filter = PcmFilter::new(period);
    }

    pub fn reset_channels(&mut self) {
        self.channels = std::array::from_fn(|_| Channel::default());
        self.period = DEFAULT_PERIOD;
    }

    pub fn read(&self, addr: u16) -> Option<u8> {
        match addr {
            0x4014 => Some(self.status()),
            0x4119 => Some(0),
            _ => self.alu.read(addr),
        }
    }

    fn status(&self) -> u8 {
        u8::from(self.channels[0].playing) | (u8::from(self.channels[1].playing) << 1)
    }

    /// Returns whether the VT32 block consumes the write before the base APU.
    pub fn write(&mut self, addr: u16, value: u8) -> bool {
        match addr {
            0x4010 => return self.status() != 0,
            0x4012 => {
                self.address = (self.address & !(0xFF << 6)) | (u32::from(value) << 6);
                return false;
            }
            0x4031 => {}
            0x4032 => {
                if value != 0 {
                    self.period = value;
                    self.set_cutoff_period(u16::from(value));
                }
            }
            0x4033 => {
                let mut started = false;
                for (channel, bit) in self.channels.iter_mut().zip(CHANNEL_BITS) {
                    if value & bit != 0 && !channel.playing {
                        channel.start(self.address, value & 0x40 != 0);
                        started = true;
                    }
                    if value & 0xC0 == 0
                        || (value & 0x80 != 0 && value & bit == 0 && channel.playing)
                    {
                        channel.stop();
                    }
                }
                // Channel::start in the reference resets the shared filter.
                if started {
                    self.set_cutoff_period(u16::from(DEFAULT_PERIOD));
                }
            }
            0x4035 => {
                self.address = (self.address & !(0x7F << 14)) | (u32::from(value & 0x7F) << 14)
            }
            0x4036 => self.address = (self.address & !(0xFF << 21)) | (u32::from(value) << 21),
            0x4037..=0x4038 => self.channels[usize::from(addr - 0x4037)].stop(),
            0x4039 => {
                for (channel, bit) in self.channels.iter_mut().zip(CHANNEL_BITS) {
                    if value & bit != 0 {
                        channel.stop();
                    }
                }
            }
            0x4130..=0x4137 => {
                self.alu.write(addr, value);
                // The mapper still sees the write in the shared register file.
                return false;
            }
            _ => return false,
        }
        true
    }

    pub fn clock(&mut self, prg: &[u8]) -> f64 {
        self.alu.busy = self.alu.busy.saturating_sub(1);
        if self.status() == 0 {
            return 0.0;
        }
        for channel in &mut self.channels {
            channel.clock(self.period, prg);
        }
        // Both channels have fixed volume 128, yielding sample * 128 >> 4.
        let sum =
            f64::from(i32::from(self.channels[0].sample) + i32::from(self.channels[1].sample));
        let level = sum * 8.0;
        let level = if self.low_pass {
            self.filter.output(level)
        } else {
            level
        };
        level / 32767.0
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.write_u32(self.address);
        w.write_u8(self.period);
        for channel in &self.channels {
            channel.save(w);
        }
        self.alu.save(w);
        w.write_bool(self.low_pass);
        w.write_f64(self.stereo_accum);
        w.write_u16(self.filter.period);
        for stage in &self.filter.stages {
            for delay in stage.delay {
                w.write_f64(delay);
            }
        }
    }

    pub fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.address = r.read_u32()? & 0x1FFF_FFC0;
        self.period = r.read_u8()?.max(1);
        for channel in &mut self.channels {
            channel.load(r)?;
        }
        self.alu.load(r)?;
        self.low_pass = r.read_bool()?;
        self.stereo_accum = r.read_f64()?;
        self.filter = PcmFilter::new(r.read_u16()?);
        for stage in &mut self.filter.stages {
            for delay in &mut stage.delay {
                *delay = r.read_f64()?;
            }
        }
        Ok(())
    }
}
