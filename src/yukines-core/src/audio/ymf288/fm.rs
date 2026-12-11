//! Six four-operator FM channels with logarithmic attenuation and phase modulation.

use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

const SLOT_OFFSETS: [usize; 4] = [0, 8, 4, 12];
const QUIET: i32 = 0x380;
const LFO_DIVIDERS: [u8; 8] = [109, 78, 72, 68, 63, 45, 9, 6];

// Inputs to operators 2, 3 and 4, followed by the extra carrier mask.
// Inputs 5, 6 and 7 are sums of operators 1+2, 1+3 and 2+3 respectively.
const ALGORITHMS: [(usize, usize, usize, u8); 8] = [
    (1, 2, 3, 0),
    (0, 5, 3, 0),
    (0, 2, 6, 0),
    (1, 0, 7, 0),
    (1, 0, 3, 2),
    (1, 1, 1, 6),
    (1, 0, 0, 6),
    (0, 0, 0, 7),
];

#[derive(Clone, Copy)]
enum Envelope {
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Default)]
struct OperatorParams {
    block_freq: u32,
    detune: i32,
    multiple: u32,
    phase_step: u32,
    total_level: i32,
    sustain_level: i32,
    rates: [u32; 4],
    ssg: u8,
    am: bool,
}

impl OperatorParams {
    fn decode(regs: &[u8; 512], slot: usize, frequency: usize, pm: u8) -> Self {
        let block_freq = u32::from(u16::from_le_bytes([
            regs[frequency],
            regs[frequency + 4] & 63,
        ]));
        let keycode = ((block_freq >> 10) << 1) | ((0xfe80 >> ((block_freq >> 7) & 15)) & 1);
        let tuning = regs[0x30 + slot];
        let detune_abs = i32::from(DETUNE[keycode as usize][usize::from((tuning >> 4) & 3)]);
        let detune = if tuning & 0x40 == 0 {
            detune_abs
        } else {
            -detune_abs
        };
        let attack = regs[0x50 + slot];
        let decay = regs[0x60 + slot];
        let sustain = regs[0x70 + slot];
        let release = regs[0x80 + slot];
        let key_scale = keycode >> ((attack >> 6) ^ 3);
        let rate = |raw: u8| {
            if raw == 0 {
                0
            } else {
                (u32::from(raw) + key_scale).min(63)
            }
        };
        let sustain_level = i32::from(release >> 4);
        let mut params = Self {
            block_freq,
            detune,
            multiple: (u32::from(tuning & 15) * 2).max(1),
            phase_step: 0,
            total_level: i32::from(regs[0x40 + slot] & 127) * 8,
            sustain_level: (sustain_level | ((sustain_level + 1) & 16)) * 32,
            rates: [
                rate((attack & 31) * 2),
                rate((decay & 31) * 2),
                rate((sustain & 31) * 2),
                rate((release & 15) * 4 + 2),
            ],
            ssg: regs[0x90 + slot] & 15,
            am: decay & 0x80 != 0,
        };
        params.phase_step = params.phase_step(pm, 0);
        params
    }

    fn phase_step(&self, sensitivity: u8, pm: i32) -> u32 {
        let mut fnum = (self.block_freq & 0x7ff) << 1;
        if sensitivity != 0 {
            let shifts = LFO_PM_SHIFTS[usize::from(sensitivity)][pm.unsigned_abs() as usize];
            let upper = (self.block_freq >> 4) & 127;
            let adjust = ((upper >> (shifts & 15)) + (upper >> (shifts >> 4)))
                << sensitivity.saturating_sub(5);
            let adjust = (adjust >> 2) as i32;
            fnum = fnum.wrapping_add_signed(if pm < 0 { -adjust } else { adjust }) & 0xfff;
        }
        let step = (fnum << (self.block_freq >> 11)) >> 2;
        ((step.wrapping_add_signed(self.detune) & 0x1ffff) * self.multiple) >> 1
    }
}

struct Operator {
    params: OperatorParams,
    phase: u32,
    attenuation: i32,
    envelope: Envelope,
    inverted: bool,
    keyed: bool,
}

impl Default for Operator {
    fn default() -> Self {
        Self {
            params: OperatorParams::default(),
            phase: 0,
            attenuation: 0x3ff,
            envelope: Envelope::Release,
            inverted: false,
            keyed: false,
        }
    }
}

impl Operator {
    fn attack(&mut self, restart: bool) {
        if matches!(self.envelope, Envelope::Attack) {
            return;
        }
        self.envelope = Envelope::Attack;
        if !restart {
            self.inverted = self.params.ssg & 12 == 12;
            self.phase = 0;
        }
        if self.params.rates[Envelope::Attack as usize] >= 62 {
            self.attenuation = 0;
        }
    }

    fn prepare(&mut self, key: bool) -> bool {
        if self.keyed != key {
            self.keyed = key;
            if key {
                self.attack(false);
            } else if !matches!(self.envelope, Envelope::Release) {
                self.envelope = Envelope::Release;
                if self.inverted {
                    self.attenuation = (0x200 - self.attenuation) & 0x3ff;
                    self.inverted = false;
                }
            }
        }
        self.attenuation < QUIET || !matches!(self.envelope, Envelope::Release)
    }

    fn clock(&mut self, envelope_clock: u32, pm_sensitivity: u8, pm: i32) {
        let shape = self.params.ssg;
        if shape & 8 == 0 {
            self.inverted = false;
        } else if self.attenuation >= 0x200 {
            if shape & 1 != 0 {
                self.inverted = ((shape >> 2) ^ (shape >> 1)) & 1 != 0;
                if !matches!(self.envelope, Envelope::Attack) {
                    self.attenuation = if self.inverted { 0x200 } else { 0x3ff };
                }
            } else {
                self.inverted ^= shape & 2 != 0;
                if matches!(self.envelope, Envelope::Decay | Envelope::Sustain) {
                    self.attack(true);
                }
                if shape & 2 == 0 {
                    self.phase = 0;
                }
            }
            if matches!(self.envelope, Envelope::Release) {
                self.attenuation = 0x3ff;
            }
        }

        if envelope_clock & 3 == 0 {
            self.clock_envelope(envelope_clock >> 2);
        }
        let step = if pm == 0 {
            self.params.phase_step
        } else {
            self.params.phase_step(pm_sensitivity, pm)
        };
        self.phase = self.phase.wrapping_add(step);
    }

    fn clock_envelope(&mut self, clock: u32) {
        if matches!(self.envelope, Envelope::Attack) && self.attenuation == 0 {
            self.envelope = Envelope::Decay;
        }
        if matches!(self.envelope, Envelope::Decay) && self.attenuation >= self.params.sustain_level
        {
            self.envelope = Envelope::Sustain;
        }
        let rate = self.params.rates[self.envelope as usize];
        let shift = rate >> 2;
        let counter = clock << shift;
        if counter & 0x7ff != 0 {
            return;
        }
        let index = (counter >> shift.max(11)) & 7;
        let increment = ((ENVELOPE_INCREMENTS[rate as usize] >> (index * 4)) & 15) as i32;
        if matches!(self.envelope, Envelope::Attack) {
            if rate < 62 {
                self.attenuation += (!self.attenuation * increment) >> 4;
            }
        } else if self.params.ssg & 8 == 0 {
            self.attenuation = (self.attenuation + increment).min(0x3ff);
        } else if self.attenuation < 0x200 {
            self.attenuation += increment * 4;
        }
    }

    fn output(&self, modulation: i32, am: i32) -> i32 {
        if self.attenuation > QUIET {
            return 0;
        }
        let phase = ((self.phase >> 10) as i32 + modulation) as usize;
        let index = if phase & 0x100 == 0 { phase } else { !phase } & 255;
        let envelope = if self.inverted {
            (0x200 - self.attenuation) & 0x3ff
        } else {
            self.attenuation
        };
        let am = if self.params.am { am } else { 0 };
        let total = (envelope + am + self.params.total_level).min(0x3ff) as usize;
        let attenuation = usize::from(LOG_SINE[index]) + (total << 2);
        let power = i32::from(EXPONENT[attenuation & 255] | 0x400) << 2;
        let result = power >> (attenuation >> 8);
        if phase & 0x200 == 0 {
            result
        } else {
            -result
        }
    }

    fn save(&self, w: &mut StateWriter) {
        w.write_u32(self.phase);
        w.write_i32(self.attenuation);
        w.write_u8(self.envelope as u8);
        w.write_bool(self.inverted);
        w.write_bool(self.keyed);
    }

    fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.phase = r.read_u32()?;
        self.attenuation = r.read_i32()?;
        self.envelope = match r.read_u8()? {
            0 => Envelope::Attack,
            1 => Envelope::Decay,
            2 => Envelope::Sustain,
            3 => Envelope::Release,
            _ => return Err(EmuError::corrupt_state("Invalid YMF288 envelope phase.")),
        };
        self.inverted = r.read_bool()?;
        self.keyed = r.read_bool()?;
        if !(0..=0x3ff).contains(&self.attenuation) {
            return Err(EmuError::corrupt_state("Invalid YMF288 attenuation."));
        }
        Ok(())
    }
}

#[derive(Default)]
struct Channel {
    operators: [Operator; 4],
    feedback: [i16; 3],
    keys: u8,
    active: bool,
}

impl Channel {
    fn cache(&mut self, regs: &[u8; 512], index: usize, offset: usize) {
        let pm = regs[0xb4 + offset] & 7;
        let frequencies = if index == 2 && regs[0x27] & 0x40 != 0 {
            [0xa9, 0xaa, 0xa8, 0xa2]
        } else {
            [0xa0 + offset; 4]
        };
        for (operator, (slot, frequency)) in self
            .operators
            .iter_mut()
            .zip(SLOT_OFFSETS.into_iter().zip(frequencies))
        {
            operator.params = OperatorParams::decode(regs, offset + slot, frequency, pm);
        }
    }

    fn prepare(&mut self) {
        self.active = false;
        for (index, operator) in self.operators.iter_mut().enumerate() {
            self.active |= operator.prepare(self.keys & (1 << index) != 0);
        }
    }

    fn clock(&mut self, envelope_clock: u32, pm_sensitivity: u8, pm: i32) {
        self.feedback[0] = self.feedback[1];
        self.feedback[1] = self.feedback[2];
        for operator in &mut self.operators {
            operator.clock(envelope_clock, pm_sensitivity, pm);
        }
    }

    fn mix(&mut self, algorithm: u8, pan: u8, am: i32, stereo: &mut [i32; 2]) {
        let feedback = (algorithm >> 3) & 7;
        let modulation = if feedback == 0 {
            0
        } else {
            (i32::from(self.feedback[0]) + i32::from(self.feedback[1])) >> (10 - feedback)
        };
        let op1 = self.operators[0].output(modulation, am);
        self.feedback[2] = op1 as i16;
        if pan & 0xc0 == 0 {
            return;
        }

        let (in2, in3, in4, carriers) = ALGORITHMS[usize::from(algorithm & 7)];
        let mut output = [0; 8];
        output[1] = op1;
        output[2] = self.operators[1].output(output[in2] >> 1, am);
        output[5] = output[1] + output[2];
        output[3] = self.operators[2].output(output[in3] >> 1, am);
        output[6] = output[1] + output[3];
        output[7] = output[2] + output[3];
        let mut sample = self.operators[3].output(output[in4] >> 1, am) >> 1;
        for (index, carrier) in output[1..4].iter().enumerate() {
            if carriers & (1 << index) != 0 {
                sample += carrier >> 1;
            }
        }
        if pan & 0x80 != 0 {
            stereo[0] += sample;
        }
        if pan & 0x40 != 0 {
            stereo[1] += sample;
        }
    }
}

pub(super) struct Fm {
    pub regs: [u8; 512],
    pub clocks: u8,
    pub envelope_clock: u32,
    lfo_counter: u32,
    channels: [Channel; 6],
    dirty: bool,
    prepare_count: u16,
}

impl Default for Fm {
    fn default() -> Self {
        let mut regs = [0; 512];
        regs[0xb4..=0xb6].fill(0xc0);
        regs[0x1b4..=0x1b6].fill(0xc0);
        Self {
            regs,
            clocks: 0,
            envelope_clock: 0,
            lfo_counter: 0,
            channels: Default::default(),
            dirty: true,
            prepare_count: 0,
        }
    }
}

impl Fm {
    pub(super) fn write(&mut self, address: usize, value: u8) {
        self.dirty = true;
        if address & 0xf0 == 0xa0 {
            if address & 3 == 3 {
                return;
            }
            let latch = (address & 0x100) | 0xb8 | ((address >> 3) & 1);
            if address & 4 != 0 {
                self.regs[latch] = value | 0x80;
            } else if self.regs[latch] & 0x80 != 0 {
                self.regs[address] = value;
                self.regs[address | 4] = self.regs[latch] & 0x3f;
                self.regs[latch] = 0;
            }
        } else if address & 0xf8 != 0xb8 {
            self.regs[address] = value;
            if address == 0x28 && value & 3 != 3 {
                let channel = (value & 3) + (value & 4 != 0) as u8 * 3;
                self.channels[usize::from(channel)].keys = value >> 4;
            }
        }
    }

    fn clock_lfo(&mut self) -> (i32, i32) {
        let control = self.regs[0x22];
        if control & 8 == 0 {
            self.lfo_counter = 0;
            return (63, 0);
        }
        let subcount = self.lfo_counter as u8;
        self.lfo_counter = self.lfo_counter.wrapping_add(1);
        if subcount >= LFO_DIVIDERS[usize::from(control & 7)] {
            self.lfo_counter = self.lfo_counter.wrapping_add(0x101 - u32::from(subcount));
        }
        let phase = (self.lfo_counter >> 8) as i32;
        let am = (phase & 63) ^ if phase & 64 == 0 { 63 } else { 0 };
        let pm = ((phase >> 2) & 7) ^ if phase & 32 == 0 { 0 } else { 7 };
        (am, if phase & 64 == 0 { pm } else { -pm })
    }

    pub(super) fn generate(&mut self, six_channels: bool) -> [i32; 2] {
        self.clocks = self.clocks.wrapping_add(1);
        if self.dirty || self.prepare_count >= 4096 {
            for (index, channel) in self.channels.iter_mut().enumerate() {
                channel.cache(&self.regs, index, channel_offset(index));
                channel.prepare();
            }
            self.dirty = false;
            self.prepare_count = 0;
        } else {
            self.prepare_count += 1;
        }
        self.envelope_clock = self.envelope_clock.wrapping_add(1);
        if self.envelope_clock & 3 == 3 {
            self.envelope_clock = self.envelope_clock.wrapping_add(1);
        }
        let (am, pm) = self.clock_lfo();
        let mut stereo = [0; 2];
        for (index, channel) in self.channels.iter_mut().enumerate() {
            let offset = channel_offset(index);
            let pan = self.regs[0xb4 + offset];
            channel.clock(self.envelope_clock, pan & 7, pm);
            if channel.active && (index < 3 || six_channels) {
                let am_shift = (1 << (((pan >> 4) & 3) ^ 3)) - 1;
                channel.mix(
                    self.regs[0xb0 + offset],
                    pan,
                    (am << 1) >> am_shift,
                    &mut stereo,
                );
            }
        }
        stereo
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        w.write_u8(self.clocks);
        w.write_u32(self.envelope_clock);
        w.write_u32(self.lfo_counter);
        w.write_bool(self.dirty);
        w.write_u16(self.prepare_count);
        for channel in &self.channels {
            w.write_u8(channel.keys);
            w.write_bool(channel.active);
            for feedback in channel.feedback {
                w.write_i16(feedback);
            }
            for operator in &channel.operators {
                operator.save(w);
            }
        }
    }

    pub(super) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        self.clocks = r.read_u8()?;
        self.envelope_clock = r.read_u32()?;
        self.lfo_counter = r.read_u32()?;
        self.dirty = r.read_bool()?;
        self.prepare_count = r.read_u16()?;
        for (index, channel) in self.channels.iter_mut().enumerate() {
            channel.keys = r.read_u8()?;
            channel.active = r.read_bool()?;
            for feedback in &mut channel.feedback {
                *feedback = r.read_i16()?;
            }
            for operator in &mut channel.operators {
                operator.load(r)?;
            }
            channel.cache(&self.regs, index, channel_offset(index));
        }
        Ok(())
    }
}

fn channel_offset(channel: usize) -> usize {
    (channel / 3) * 0x100 + channel % 3
}

// OPN die-derived log-sine and exponent mantissas.

const LOG_SINE: [u16; 256] = [
    0x859, 0x6c3, 0x607, 0x58b, 0x52e, 0x4e4, 0x4a6, 0x471, 0x443, 0x41a, 0x3f5, 0x3d3, 0x3b5,
    0x398, 0x37e, 0x365, 0x34e, 0x339, 0x324, 0x311, 0x2ff, 0x2ed, 0x2dc, 0x2cd, 0x2bd, 0x2af,
    0x2a0, 0x293, 0x286, 0x279, 0x26d, 0x261, 0x256, 0x24b, 0x240, 0x236, 0x22c, 0x222, 0x218,
    0x20f, 0x206, 0x1fd, 0x1f5, 0x1ec, 0x1e4, 0x1dc, 0x1d4, 0x1cd, 0x1c5, 0x1be, 0x1b7, 0x1b0,
    0x1a9, 0x1a2, 0x19b, 0x195, 0x18f, 0x188, 0x182, 0x17c, 0x177, 0x171, 0x16b, 0x166, 0x160,
    0x15b, 0x155, 0x150, 0x14b, 0x146, 0x141, 0x13c, 0x137, 0x133, 0x12e, 0x129, 0x125, 0x121,
    0x11c, 0x118, 0x114, 0x10f, 0x10b, 0x107, 0x103, 0x0ff, 0x0fb, 0x0f8, 0x0f4, 0x0f0, 0x0ec,
    0x0e9, 0x0e5, 0x0e2, 0x0de, 0x0db, 0x0d7, 0x0d4, 0x0d1, 0x0cd, 0x0ca, 0x0c7, 0x0c4, 0x0c1,
    0x0be, 0x0bb, 0x0b8, 0x0b5, 0x0b2, 0x0af, 0x0ac, 0x0a9, 0x0a7, 0x0a4, 0x0a1, 0x09f, 0x09c,
    0x099, 0x097, 0x094, 0x092, 0x08f, 0x08d, 0x08a, 0x088, 0x086, 0x083, 0x081, 0x07f, 0x07d,
    0x07a, 0x078, 0x076, 0x074, 0x072, 0x070, 0x06e, 0x06c, 0x06a, 0x068, 0x066, 0x064, 0x062,
    0x060, 0x05e, 0x05c, 0x05b, 0x059, 0x057, 0x055, 0x053, 0x052, 0x050, 0x04e, 0x04d, 0x04b,
    0x04a, 0x048, 0x046, 0x045, 0x043, 0x042, 0x040, 0x03f, 0x03e, 0x03c, 0x03b, 0x039, 0x038,
    0x037, 0x035, 0x034, 0x033, 0x031, 0x030, 0x02f, 0x02e, 0x02d, 0x02b, 0x02a, 0x029, 0x028,
    0x027, 0x026, 0x025, 0x024, 0x023, 0x022, 0x021, 0x020, 0x01f, 0x01e, 0x01d, 0x01c, 0x01b,
    0x01a, 0x019, 0x018, 0x017, 0x017, 0x016, 0x015, 0x014, 0x014, 0x013, 0x012, 0x011, 0x011,
    0x010, 0x00f, 0x00f, 0x00e, 0x00d, 0x00d, 0x00c, 0x00c, 0x00b, 0x00a, 0x00a, 0x009, 0x009,
    0x008, 0x008, 0x007, 0x007, 0x007, 0x006, 0x006, 0x005, 0x005, 0x005, 0x004, 0x004, 0x004,
    0x003, 0x003, 0x003, 0x002, 0x002, 0x002, 0x002, 0x001, 0x001, 0x001, 0x001, 0x001, 0x001,
    0x001, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000,
];

const EXPONENT: [u16; 256] = [
    0x3fa, 0x3f5, 0x3ef, 0x3ea, 0x3e4, 0x3df, 0x3da, 0x3d4, 0x3cf, 0x3c9, 0x3c4, 0x3bf, 0x3b9,
    0x3b4, 0x3ae, 0x3a9, 0x3a4, 0x39f, 0x399, 0x394, 0x38f, 0x38a, 0x384, 0x37f, 0x37a, 0x375,
    0x370, 0x36a, 0x365, 0x360, 0x35b, 0x356, 0x351, 0x34c, 0x347, 0x342, 0x33d, 0x338, 0x333,
    0x32e, 0x329, 0x324, 0x31f, 0x31a, 0x315, 0x310, 0x30b, 0x306, 0x302, 0x2fd, 0x2f8, 0x2f3,
    0x2ee, 0x2e9, 0x2e5, 0x2e0, 0x2db, 0x2d6, 0x2d2, 0x2cd, 0x2c8, 0x2c4, 0x2bf, 0x2ba, 0x2b5,
    0x2b1, 0x2ac, 0x2a8, 0x2a3, 0x29e, 0x29a, 0x295, 0x291, 0x28c, 0x288, 0x283, 0x27f, 0x27a,
    0x276, 0x271, 0x26d, 0x268, 0x264, 0x25f, 0x25b, 0x257, 0x252, 0x24e, 0x249, 0x245, 0x241,
    0x23c, 0x238, 0x234, 0x230, 0x22b, 0x227, 0x223, 0x21e, 0x21a, 0x216, 0x212, 0x20e, 0x209,
    0x205, 0x201, 0x1fd, 0x1f9, 0x1f5, 0x1f0, 0x1ec, 0x1e8, 0x1e4, 0x1e0, 0x1dc, 0x1d8, 0x1d4,
    0x1d0, 0x1cc, 0x1c8, 0x1c4, 0x1c0, 0x1bc, 0x1b8, 0x1b4, 0x1b0, 0x1ac, 0x1a8, 0x1a4, 0x1a0,
    0x19c, 0x199, 0x195, 0x191, 0x18d, 0x189, 0x185, 0x181, 0x17e, 0x17a, 0x176, 0x172, 0x16f,
    0x16b, 0x167, 0x163, 0x160, 0x15c, 0x158, 0x154, 0x151, 0x14d, 0x149, 0x146, 0x142, 0x13e,
    0x13b, 0x137, 0x134, 0x130, 0x12c, 0x129, 0x125, 0x122, 0x11e, 0x11b, 0x117, 0x114, 0x110,
    0x10c, 0x109, 0x106, 0x102, 0x0ff, 0x0fb, 0x0f8, 0x0f4, 0x0f1, 0x0ed, 0x0ea, 0x0e7, 0x0e3,
    0x0e0, 0x0dc, 0x0d9, 0x0d6, 0x0d2, 0x0cf, 0x0cc, 0x0c8, 0x0c5, 0x0c2, 0x0be, 0x0bb, 0x0b8,
    0x0b5, 0x0b1, 0x0ae, 0x0ab, 0x0a8, 0x0a4, 0x0a1, 0x09e, 0x09b, 0x098, 0x094, 0x091, 0x08e,
    0x08b, 0x088, 0x085, 0x082, 0x07e, 0x07b, 0x078, 0x075, 0x072, 0x06f, 0x06c, 0x069, 0x066,
    0x063, 0x060, 0x05d, 0x05a, 0x057, 0x054, 0x051, 0x04e, 0x04b, 0x048, 0x045, 0x042, 0x03f,
    0x03c, 0x039, 0x036, 0x033, 0x030, 0x02d, 0x02a, 0x028, 0x025, 0x022, 0x01f, 0x01c, 0x019,
    0x016, 0x014, 0x011, 0x00e, 0x00b, 0x008, 0x006, 0x003, 0x000,
];

const ENVELOPE_INCREMENTS: [u32; 64] = [
    0x00000000, 0x00000000, 0x10101010, 0x10101010, 0x10101010, 0x10101010, 0x11101110, 0x11101110,
    0x10101010, 0x10111010, 0x11101110, 0x11111110, 0x10101010, 0x10111010, 0x11101110, 0x11111110,
    0x10101010, 0x10111010, 0x11101110, 0x11111110, 0x10101010, 0x10111010, 0x11101110, 0x11111110,
    0x10101010, 0x10111010, 0x11101110, 0x11111110, 0x10101010, 0x10111010, 0x11101110, 0x11111110,
    0x10101010, 0x10111010, 0x11101110, 0x11111110, 0x10101010, 0x10111010, 0x11101110, 0x11111110,
    0x10101010, 0x10111010, 0x11101110, 0x11111110, 0x10101010, 0x10111010, 0x11101110, 0x11111110,
    0x11111111, 0x21112111, 0x21212121, 0x22212221, 0x22222222, 0x42224222, 0x42424242, 0x44424442,
    0x44444444, 0x84448444, 0x84848484, 0x88848884, 0x88888888, 0x88888888, 0x88888888, 0x88888888,
];

const DETUNE: [[u8; 4]; 32] = [
    [0, 0, 1, 2],
    [0, 0, 1, 2],
    [0, 0, 1, 2],
    [0, 0, 1, 2],
    [0, 1, 2, 2],
    [0, 1, 2, 3],
    [0, 1, 2, 3],
    [0, 1, 2, 3],
    [0, 1, 2, 4],
    [0, 1, 3, 4],
    [0, 1, 3, 4],
    [0, 1, 3, 5],
    [0, 2, 4, 5],
    [0, 2, 4, 6],
    [0, 2, 4, 6],
    [0, 2, 5, 7],
    [0, 2, 5, 8],
    [0, 3, 6, 8],
    [0, 3, 6, 9],
    [0, 3, 7, 10],
    [0, 4, 8, 11],
    [0, 4, 8, 12],
    [0, 4, 9, 13],
    [0, 5, 10, 14],
    [0, 5, 11, 16],
    [0, 6, 12, 17],
    [0, 6, 13, 19],
    [0, 7, 14, 20],
    [0, 8, 16, 22],
    [0, 8, 16, 22],
    [0, 8, 16, 22],
    [0, 8, 16, 22],
];

const LFO_PM_SHIFTS: [[u8; 8]; 8] = [
    [0x77, 0x77, 0x77, 0x77, 0x77, 0x77, 0x77, 0x77],
    [0x77, 0x77, 0x77, 0x77, 0x72, 0x72, 0x72, 0x72],
    [0x77, 0x77, 0x77, 0x72, 0x72, 0x72, 0x17, 0x17],
    [0x77, 0x77, 0x72, 0x72, 0x17, 0x17, 0x12, 0x12],
    [0x77, 0x77, 0x72, 0x17, 0x17, 0x17, 0x12, 0x07],
    [0x77, 0x77, 0x17, 0x12, 0x07, 0x07, 0x02, 0x01],
    [0x77, 0x77, 0x17, 0x12, 0x07, 0x07, 0x02, 0x01],
    [0x77, 0x77, 0x17, 0x12, 0x07, 0x07, 0x02, 0x01],
];
