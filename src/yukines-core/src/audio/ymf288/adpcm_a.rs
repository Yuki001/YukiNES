//! Six fixed-address ADPCM-A percussion voices.

use super::ADPCM_ROM_SIZE;
use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

const BOUNDARIES: [u16; 7] = [0, 0x1c0, 0x440, 0x1b80, 0x1d00, 0x1f80, 0x2000];
const STEPS: [i32; 49] = [
    16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130,
    143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796,
    876, 963, 1060, 1166, 1282, 1411, 1552,
];
const STEP_CHANGE: [i8; 8] = [-1, -1, -1, -1, 2, 5, 7, 9];

#[derive(Default)]
struct Voice {
    playing: bool,
    nibble: u16,
    accumulator: i16,
    step: u8,
}

pub(super) struct AdpcmA {
    rom: Box<[u8; ADPCM_ROM_SIZE]>,
    regs: [u8; 16],
    voices: [Voice; 6],
}

impl AdpcmA {
    pub(super) fn new(rom: Option<&[u8]>) -> Self {
        let mut chip = Self {
            rom: Box::new([0; ADPCM_ROM_SIZE]),
            regs: [0; 16],
            voices: Default::default(),
        };
        if let Some(bytes) = rom.filter(|bytes| bytes.len() == ADPCM_ROM_SIZE) {
            chip.rom.copy_from_slice(bytes);
        }
        chip.reset();
        chip
    }

    pub(super) fn reset(&mut self) {
        self.regs = [0; 16];
        self.regs[8..14].fill(0xdf);
        self.voices = Default::default();
    }

    pub(super) fn write(&mut self, addr: usize, data: u8) {
        self.regs[addr] = data;
        if addr != 0 {
            return;
        }
        for (channel, voice) in self.voices.iter_mut().enumerate() {
            if data & (1 << channel) != 0 {
                if data & 0x80 == 0 {
                    *voice = Voice {
                        playing: true,
                        nibble: BOUNDARIES[channel] * 2,
                        ..Voice::default()
                    };
                } else {
                    voice.playing = false;
                }
            }
        }
    }

    pub(super) fn clock_and_mix(&mut self, envelope_clock: u32, stereo: &mut [i32; 2]) {
        for (channel, voice) in self.voices.iter_mut().enumerate() {
            // Cymbal and earlier voices clock every envelope tick. Tom and rim
            // clock on alternate envelope ticks.
            let mask = if channel < 4 { 3 } else { 7 };
            if envelope_clock & mask == 0 {
                voice.clock(&self.rom, BOUNDARIES[channel + 1] * 2);
            }
            let pan = self.regs[8 + channel];
            let vol = i32::from((pan & 31) ^ 31) + i32::from((self.regs[1] & 63) ^ 63);
            if vol < 63 {
                let signed = i32::from(voice.accumulator << 4);
                let sample = ((signed * (15 - (vol & 7))) >> (5 + (vol >> 3))) & !3;
                if pan & 0x80 != 0 {
                    stereo[0] += sample;
                }
                if pan & 0x40 != 0 {
                    stereo[1] += sample;
                }
            }
        }
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        for voice in &self.voices {
            w.write_bool(voice.playing);
            w.write_u16(voice.nibble);
            w.write_i16(voice.accumulator);
            w.write_u8(voice.step);
        }
    }

    pub(super) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        for (channel, voice) in self.voices.iter_mut().enumerate() {
            voice.playing = r.read_bool()?;
            voice.nibble = r.read_u16()?;
            voice.accumulator = r.read_i16()?;
            voice.step = r.read_u8()?;
            if (voice.playing
                && !(BOUNDARIES[channel] * 2..=BOUNDARIES[channel + 1] * 2).contains(&voice.nibble))
                || !(0..0x1000).contains(&voice.accumulator)
                || voice.step > 48
            {
                return Err(EmuError::corrupt_state("Invalid YMF288 rhythm voice."));
            }
        }
        Ok(())
    }
}

impl Voice {
    fn clock(&mut self, rom: &[u8; ADPCM_ROM_SIZE], end: u16) {
        if !self.playing || self.nibble >= end {
            self.playing = false;
            self.accumulator = 0;
            return;
        }
        let byte = rom[usize::from(self.nibble / 2)];
        let data = if self.nibble & 1 == 0 {
            byte >> 4
        } else {
            byte & 15
        };
        self.nibble += 1;
        let magnitude = usize::from(data & 7);
        let delta = (2 * magnitude as i32 + 1) * STEPS[usize::from(self.step)] / 8;
        let delta = if data & 8 == 0 { delta } else { -delta };
        self.accumulator = (self.accumulator + delta as i16) & 0xfff;
        self.step = (self.step as i8 + STEP_CHANGE[magnitude]).clamp(0, 48) as u8;
    }
}
