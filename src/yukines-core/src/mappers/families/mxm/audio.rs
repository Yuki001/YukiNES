//! Sample voices with a programmable interpolation kernel. The CPU uploads
//! two directories of 16-byte records (start, length, loop length, reserved).
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::EmuError;

const FRACTION: u32 = 4096;
const TAPS: i32 = 4;
#[derive(Default, Clone, Copy)]
struct Voice {
    position: u32,
    fraction: u32,
    looped: bool,
}
pub(super) struct Audio {
    regs: [u8; 256],
    kernel: [u8; 1024],
    tables: [[u8; 4096]; 2],
    cursor: [u16; 3],
    voices: [Voice; 8],
    clock: u32,
    output: f32,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            regs: [0; 256],
            kernel: [0; 1024],
            tables: [[0; 4096]; 2],
            cursor: [0; 3],
            voices: [Voice::default(); 8],
            clock: 0,
            output: 0.0,
        }
    }
}
impl Audio {
    pub fn write(&mut self, a: u16, v: u8) {
        match a {
            0x5120..=0x5125 => {
                let i = usize::from((a - 0x5120) / 2);
                if a & 1 == 0 {
                    self.cursor[i] = 0;
                    return;
                }
                let dst: &mut [u8] = if i == 0 {
                    &mut self.kernel
                } else {
                    &mut self.tables[i - 1]
                };
                let offset = usize::from(self.cursor[i]) % dst.len();
                dst[offset] = v;
                self.cursor[i] = ((offset + 1) % dst.len()) as u16;
            }
            0x4200..=0x42ff => {
                let i = usize::from(a & 255);
                self.regs[i] = v;
                if i < 128 && i & 15 == 2 && v & 128 != 0 {
                    self.voices[i >> 4] = Voice::default();
                }
            }
            _ => {}
        }
    }
    pub fn level(&self) -> f32 {
        self.output
    }

    pub fn tick(&mut self, c: &CartData, rate: u32) {
        self.clock += 44100;
        if self.clock < rate {
            return;
        }
        self.clock -= rate;
        let mut mix = 0;
        for (i, voice) in self.voices.iter_mut().enumerate() {
            let reg = &self.regs[i * 16..];
            let pitch = u32::from(u16::from_le_bytes([reg[0], reg[1]]));
            if pitch == 0 {
                continue;
            }
            let entry = &self.tables[i / 4][usize::from(reg[3]) * 16..];
            let field =
                |j: usize| u32::from_le_bytes(entry[j..j + 4].try_into().unwrap()) & 0xffffff;
            let start = field(0) as usize;
            let len = field(4);
            let repeat = field(8).min(len);
            if voice.position >= len {
                continue;
            }
            let Some(wave) = c.prg.get(start..start + len as usize) else {
                continue;
            };
            let mut sample = 0;
            // The uploaded coefficients describe one symmetric half of
            // the sinc filter, sampled at 256 phases per source sample.
            for k in (1 - TAPS)..=TAPS {
                let distance = (k * 256 - (voice.fraction >> 4) as i32).unsigned_abs() as usize;
                let Some(&weight) = self.kernel.get(distance) else {
                    continue;
                };
                let mut pos = voice.position as i32 + k;
                if repeat != 0
                    && (pos >= len as i32 || (voice.looped && pos < (len - repeat) as i32))
                {
                    let begin = (len - repeat) as i32;
                    pos = begin + (pos - begin).rem_euclid(repeat as i32);
                }
                if let Some(&byte) = wave.get(pos as usize) {
                    sample += i32::from(byte as i8) * i32::from(weight as i8);
                }
            }
            mix += sample * i32::from(reg[2] & 0x7f);
            voice.fraction += pitch;
            voice.position += voice.fraction / FRACTION;
            voice.fraction %= FRACTION;
            if voice.position >= len && repeat != 0 {
                voice.position = len - repeat + (voice.position - len) % repeat;
                voice.looped = true;
            }
        }
        self.output = mix as f32 / (128.0 * 128.0 * 128.0);
    }
    pub fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        w.write_bytes(&self.kernel);
        for data in &self.tables {
            w.write_bytes(data);
        }
        for pos in self.cursor {
            w.write_u16(pos);
        }
        for v in self.voices {
            w.write_u32(v.position);
            w.write_u32(v.fraction);
            w.write_bool(v.looped);
        }
        w.write_u32(self.clock);
        w.write_f32(self.output);
    }
    pub fn load(&mut self, r: &mut StateReader<'_>) -> Result<(), EmuError> {
        r.read_into(&mut self.regs)?;
        r.read_into(&mut self.kernel)?;
        for data in &mut self.tables {
            r.read_into(data)?;
        }
        for pos in &mut self.cursor {
            *pos = r.read_u16()?;
        }
        for v in &mut self.voices {
            v.position = r.read_u32()?;
            v.fraction = r.read_u32()? % FRACTION;
            v.looped = r.read_bool()?;
        }
        self.clock = r.read_u32()? % 2_000_000;
        self.output = r.read_f32()?;
        if !self.output.is_finite() {
            return Err(EmuError::corrupt_state("Invalid MXM audio level."));
        }
        Ok(())
    }
}
