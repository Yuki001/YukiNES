//! Tape transport and PCM/packed-bit tape images.

use crate::error::{EmuError, EmuResult};
use crate::machine::Machine;
use crate::savestate::{StateReader, StateWriter};

/// A Mesen-compatible TAP sample spans 88 NTSC master clocks (12 per CPU cycle).
const TAP_RATE: u32 = 244_060;
const MAX_SAMPLES: u32 = 1 << 28;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapeFormat {
    Tap,
    Wav,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum TapeStatus {
    #[default]
    Stopped,
    Playing,
    Recording,
}

#[derive(Clone, Debug)]
pub struct TapeImage {
    rate: u32,
    len: u32,
    data: Vec<u8>,
}

impl TapeImage {
    pub fn decode(format: TapeFormat, data: &[u8]) -> EmuResult<Self> {
        match format {
            TapeFormat::Tap if data.len() <= MAX_SAMPLES as usize / 8 => Ok(Self {
                rate: TAP_RATE,
                len: data.len() as u32 * 8,
                data: data.to_vec(),
            }),
            TapeFormat::Tap => Err(EmuError::invalid_rom("Tape image is too large.")),
            TapeFormat::Wav => Self::decode_wav(data),
        }
    }

    pub fn encode(&self, format: TapeFormat) -> Vec<u8> {
        match format {
            TapeFormat::Tap if self.rate == TAP_RATE => self.data.clone(),
            TapeFormat::Tap => {
                let mut tape = Self::empty(TAP_RATE);
                let count = (u64::from(self.len) * u64::from(TAP_RATE))
                    .div_ceil(u64::from(self.rate))
                    .min(u64::from(MAX_SAMPLES));
                for i in 0..count {
                    let source = i * u64::from(self.rate) / u64::from(TAP_RATE);
                    tape.push(self.level(source as u32));
                }
                tape.data
            }
            TapeFormat::Wav => {
                let mut wav = Vec::with_capacity(44 + self.len as usize + 1);
                wav.extend_from_slice(b"RIFF");
                wav.extend_from_slice(&(36 + self.len + (self.len & 1)).to_le_bytes());
                wav.extend_from_slice(b"WAVEfmt ");
                wav.extend_from_slice(&16u32.to_le_bytes());
                wav.extend_from_slice(&[1, 0, 1, 0]); // PCM, mono
                wav.extend_from_slice(&self.rate.to_le_bytes());
                wav.extend_from_slice(&self.rate.to_le_bytes()); // one byte per sample
                wav.extend_from_slice(&[1, 0, 8, 0]);
                wav.extend_from_slice(b"data");
                wav.extend_from_slice(&self.len.to_le_bytes());
                wav.extend((0..self.len).map(|i| if self.level(i) { 224 } else { 32 }));
                if self.len & 1 != 0 {
                    wav.push(0);
                }
                wav
            }
        }
    }

    fn decode_wav(bytes: &[u8]) -> EmuResult<Self> {
        let invalid = || EmuError::invalid_rom("Invalid PCM WAV tape.");
        if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
            return Err(invalid());
        }
        let riff_len = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        let mut chunks = bytes
            .get(12..riff_len.checked_add(8).ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        let mut fmt = None;
        let mut pcm = None;
        while chunks.len() >= 8 {
            let size = u32::from_le_bytes(chunks[4..8].try_into().unwrap()) as usize;
            let payload = chunks[8..].get(..size).ok_or_else(invalid)?;
            match &chunks[..4] {
                b"fmt " => fmt = Some(payload),
                b"data" => pcm = Some(payload),
                _ => {}
            }
            let tail = &chunks[8 + size..];
            // Some writers omit the padding after the final odd chunk.
            chunks = &tail[(size & 1).min(tail.len())..];
        }
        let fmt = fmt.filter(|v| v.len() >= 16).ok_or_else(invalid)?;
        let pcm = pcm.ok_or_else(invalid)?;
        let word = |i| u16::from_le_bytes([fmt[i], fmt[i + 1]]);
        let rate = u32::from_le_bytes(fmt[4..8].try_into().unwrap());
        let channels = usize::from(word(2));
        let depth = word(14);
        if word(0) != 1
            || !matches!(depth, 8 | 16 | 24 | 32)
            || channels == 0
            || !(1..=1_000_000).contains(&rate)
        {
            return Err(invalid());
        }
        let width = usize::from(depth / 8);
        let stride = channels * width;
        if usize::from(word(12)) != stride
            || pcm.len() % stride != 0
            || pcm.len() / stride > MAX_SAMPLES as usize
        {
            return Err(invalid());
        }
        let mut tape = Self::empty(rate);
        for frame in pcm.chunks_exact(stride) {
            let level: i64 = frame
                .chunks_exact(width)
                .map(|sample| match depth {
                    8 => i64::from(sample[0]) - 128,
                    16 => i64::from(i16::from_le_bytes(sample.try_into().unwrap())),
                    24 => i64::from(i32::from_le_bytes([0, sample[0], sample[1], sample[2]]) >> 8),
                    _ => i64::from(i32::from_le_bytes(sample.try_into().unwrap())),
                })
                .sum();
            tape.push(level > 0);
        }
        Ok(tape)
    }

    fn empty(rate: u32) -> Self {
        Self {
            rate,
            len: 0,
            data: Vec::new(),
        }
    }

    fn push(&mut self, level: bool) {
        if self.len == MAX_SAMPLES {
            return;
        }
        if self.len % 8 == 0 {
            self.data.push(0);
        }
        if level {
            self.data[(self.len / 8) as usize] |= 1 << (self.len % 8);
        }
        self.len += 1;
    }

    fn level(&self, index: u32) -> bool {
        index < self.len && self.data[(index / 8) as usize] & (1 << (index % 8)) != 0
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct TapeDeck {
    pub(super) status: TapeStatus,
    image: Option<TapeImage>,
    index: u32,
    phase: u32,
}

impl TapeDeck {
    pub(super) fn play(&mut self, image: TapeImage) {
        *self = Self::default();
        if image.len != 0 {
            self.status = TapeStatus::Playing;
            self.image = Some(image);
        }
    }

    pub(super) fn record(&mut self) {
        *self = Self {
            status: TapeStatus::Recording,
            image: Some(TapeImage::empty(TAP_RATE)),
            ..Self::default()
        };
    }

    pub(super) fn recording(&self) -> Option<&TapeImage> {
        self.image
            .as_ref()
            .filter(|_| self.status == TapeStatus::Recording)
    }

    pub(super) fn stop(&mut self) -> Option<TapeImage> {
        let deck = std::mem::take(self);
        deck.image.filter(|_| deck.status == TapeStatus::Recording)
    }

    pub(super) fn signal(&self) -> bool {
        self.status == TapeStatus::Playing
            && self
                .image
                .as_ref()
                .is_some_and(|image| image.level(self.index))
    }

    pub(super) fn tick(&mut self, machine: Machine, output: bool) {
        let Some(image) = &mut self.image else {
            return;
        };
        // Store the phase in half-Hz units to retain the .5 Hz CPU clocks.
        let cpu_rate = (machine.cpu_rate() * 2.0) as u32;
        self.phase += image.rate * 2;
        if self.phase < cpu_rate {
            return;
        }
        self.phase -= cpu_rate;
        if self.status == TapeStatus::Recording {
            image.push(output);
        } else {
            self.index += 1;
            if self.index == image.len {
                *self = Self::default();
            }
        }
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.status as u8);
        if let Some(image) = &self.image {
            w.write_u32(self.index);
            w.write_u32(self.phase);
            w.write_u32(image.rate);
            w.write_u32(image.len);
            w.write_sized_bytes(&image.data);
        }
    }

    pub(super) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let status = match r.read_u8()? {
            0 => return Ok(Self::default()),
            1 => TapeStatus::Playing,
            2 => TapeStatus::Recording,
            _ => return Err(EmuError::corrupt_state("Unknown tape status.")),
        };
        let index = r.read_u32()?;
        let phase = r.read_u32()?;
        let rate = r.read_u32()?;
        let len = r.read_u32()?;
        let data = r.read_sized_bytes()?;
        if !(1..=1_000_000).contains(&rate)
            || len > MAX_SAMPLES
            || data.len() != len.div_ceil(8) as usize
            || phase >= 3_579_545
            || (status == TapeStatus::Playing && index >= len)
            || (status == TapeStatus::Recording && index != 0)
        {
            return Err(EmuError::corrupt_state("Invalid tape position or samples."));
        }
        Ok(Self {
            status,
            image: Some(TapeImage {
                rate,
                len,
                data: data.to_vec(),
            }),
            index,
            phase,
        })
    }
}
