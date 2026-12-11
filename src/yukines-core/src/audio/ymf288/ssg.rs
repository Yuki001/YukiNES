//! SSG square waves, noise and envelope, with the OPN3L 2:9 resampler.

use crate::error::EmuResult;
use crate::savestate::{StateReader, StateWriter};

const AMPLITUDES: [i32; 32] = [
    0, 32, 78, 141, 178, 222, 262, 306, 369, 441, 509, 585, 701, 836, 965, 1112, 1334, 1595, 1853,
    2146, 2576, 3081, 3576, 4135, 5000, 6006, 7023, 8155, 9963, 11976, 14132, 16382,
];

pub(super) struct Ssg {
    regs: [u8; 14],
    tone_count: [u16; 3],
    tone_bits: u8,
    envelope_count: u16,
    envelope_state: u32,
    noise_count: u8,
    noise_state: u32,
    last: i32,
    odd: bool,
}

impl Default for Ssg {
    fn default() -> Self {
        Self {
            regs: [0; 14],
            tone_count: [0; 3],
            tone_bits: 0,
            envelope_count: 0,
            envelope_state: 0,
            noise_count: 0,
            noise_state: 1,
            last: 0,
            odd: false,
        }
    }
}

impl Ssg {
    pub(super) fn read(&self, addr: usize) -> u8 {
        self.regs[addr]
    }

    pub(super) fn write(&mut self, addr: usize, data: u8) {
        self.regs[addr] = data;
        if addr == 13 {
            self.envelope_state = 0;
        }
    }

    fn clock(&mut self) -> i32 {
        for channel in 0..3 {
            let low = self.regs[channel * 2];
            let high = self.regs[channel * 2 + 1] & 15;
            let period = u16::from_le_bytes([low, high]);
            let count = &mut self.tone_count[channel];
            *count = count.wrapping_add(1);
            if *count >= period {
                self.tone_bits ^= 1 << channel;
                *count = 0;
            }
        }

        self.noise_count = self.noise_count.wrapping_add(1);
        if self.noise_count >> 1 >= self.regs[6] & 31 && self.noise_count != 1 {
            let feedback = (self.noise_state ^ (self.noise_state >> 3)) & 1;
            self.noise_state = (self.noise_state >> 1) | (feedback << 16);
            self.noise_count = 0;
        }

        self.envelope_count = self.envelope_count.wrapping_add(1);
        if self.envelope_count >= u16::from_le_bytes([self.regs[11], self.regs[12]]) {
            self.envelope_state = self.envelope_state.wrapping_add(1);
            self.envelope_count = 0;
        }

        let shape = self.regs[13];
        let attack = (shape >> 2) & 1;
        let alternate = (shape >> 1) & 1;
        let envelope = if self.envelope_state >= 32 && (shape & 8 == 0 || shape & 1 != 0) {
            self.envelope_state = 32;
            usize::from(shape & 8 != 0 && attack != alternate) * 31
        } else {
            let rising = attack ^ (alternate & ((self.envelope_state >> 5) as u8));
            (self.envelope_state as usize & 31) ^ (usize::from(rising & 1 == 0) * 31)
        };

        let mixer = self.regs[7];
        let tone = mixer | self.tone_bits;
        let noise = (mixer >> 3) | (if self.noise_state & 1 != 0 { 7 } else { 0 });
        let mut sum = 0;
        for channel in 0..3 {
            if tone & noise & (1 << channel) != 0 {
                let volume = self.regs[8 + channel];
                let level = usize::from(volume & 15);
                let index = if volume & 16 != 0 {
                    envelope
                } else if level == 0 {
                    0
                } else {
                    level * 2 + 1
                };
                sum += AMPLITUDES[index];
            }
        }
        self.last = sum;
        sum
    }

    pub(super) fn generate(&mut self) -> i32 {
        // The fifth SSG sample spans the two output windows equally.
        let mut sum = if self.odd { self.last } else { 0 };
        for _ in 0..4 {
            sum += 2 * self.clock();
        }
        if !self.odd {
            sum += self.clock();
        }
        self.odd = !self.odd;
        // The three SSG channels share a single output with 2/3 gain.
        sum * 2 / 27
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        for count in self.tone_count {
            w.write_u16(count);
        }
        w.write_u8(self.tone_bits);
        w.write_u16(self.envelope_count);
        w.write_u32(self.envelope_state);
        w.write_u8(self.noise_count);
        w.write_u32(self.noise_state);
        w.write_i32(self.last);
        w.write_bool(self.odd);
    }

    pub(super) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        for count in &mut self.tone_count {
            *count = r.read_u16()?;
        }
        self.tone_bits = r.read_u8()?;
        self.envelope_count = r.read_u16()?;
        self.envelope_state = r.read_u32()?;
        self.noise_count = r.read_u8()?;
        self.noise_state = r.read_u32()? & 0x1ffff;
        self.last = r.read_i32()?.clamp(0, 16382 * 3);
        self.odd = r.read_bool()?;
        Ok(())
    }
}
