//! LPC10 speech synthesizer. The serial stream is LSB first,
//! with each frame field assembled most significant bit first.
mod coefficients;
use crate::{
    error::EmuResult,
    savestate::{StateReader, StateWriter},
    EmuError,
};
use coefficients::{CHIRP, D6, PE};

type Frame = [i16; 12];

/// The speech port determines the command framing and oscillator.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Protocol {
    #[default]
    Subor,
    Abm,
    Bbk,
    RawPe,
}

#[derive(Clone, Copy, Default)]
struct Fifo {
    bits: u128,
    used: u8,
}
impl Fifo {
    fn take(&mut self, width: u8) -> Option<usize> {
        if self.used < width {
            return None;
        }
        self.used -= width;
        let v = (self.bits as u8).reverse_bits() >> (8 - width);
        self.bits >>= width;
        Some(usize::from(v))
    }
    fn field(&mut self, t: &[i16]) -> Option<i16> {
        let index = self.take(t.len().ilog2() as u8)?;
        Some(t[index])
    }
}

#[derive(Default)]
pub(crate) struct Speech {
    fifo: Fifo,
    protocol: Protocol,
    prefix: u8,
    codec: u8,
    stopped: bool,
    warmup: u32,
    prev: Frame,
    next: Frame,
    current: Frame,
    frames: u8,
    sample: u16,
    phase: u32,
    pitch: i32,
    noise: u16,
    delay: [i16; 10],
    output: i16,
}

impl Speech {
    /// ABM boards use a 640 kHz oscillator and a three-byte PE command.
    pub(crate) fn abm() -> Self {
        Self::new(Protocol::Abm)
    }

    pub(crate) fn bbk() -> Self {
        Self::new(Protocol::Bbk)
    }

    pub(crate) fn raw_pe() -> Self {
        Self::new(Protocol::RawPe)
    }

    fn new(protocol: Protocol) -> Self {
        let mut chip = Self {
            protocol,
            ..Default::default()
        };
        chip.reset();
        chip
    }

    pub(crate) fn reset(&mut self) {
        *self = Self {
            protocol: self.protocol,
            codec: if self.protocol == Protocol::RawPe {
                2
            } else {
                0
            },
            warmup: 16000,
            noise: 0xffff,
            ..Default::default()
        };
    }
    pub(crate) fn status(&self) -> u8 {
        if self.stopped {
            0x8f
        } else if (self.warmup == 0 || self.frames != 0) && self.fifo.used < 64 {
            0x80
        } else {
            0
        }
    }
    pub(crate) fn write(&mut self, byte: u8) {
        self.write_bits(byte, 8);
    }

    pub(crate) fn write_nibble(&mut self, value: u8) {
        self.write_bits(value & 15, 4);
    }

    fn write_bits(&mut self, value: u8, width: u8) {
        if self.fifo.used <= 128 - width {
            self.fifo.bits |= u128::from(value) << self.fifo.used;
            self.fifo.used += width;
        }
    }
    // Parse transactionally: an incomplete frame may straddle two writes.
    fn decode(&mut self) -> Option<()> {
        if self.stopped {
            let end = match self.protocol {
                Protocol::Abm => 0xff,
                Protocol::Subor => 0xf0,
                // The host pulses the reset line between utterances.
                Protocol::Bbk | Protocol::RawPe => return None,
            };
            if self.fifo.take(8)? == end {
                self.stopped = false;
                self.codec = 0;
            }
            return None;
        }
        if self.codec == 0 {
            let byte = self.fifo.take(8)?;
            if self.protocol == Protocol::Abm {
                const COMMAND: [usize; 3] = [0x52, 0x0C, 0x3F];
                if byte == COMMAND[usize::from(self.prefix)] {
                    self.prefix += 1;
                    if self.prefix == 3 {
                        self.prefix = 0;
                        self.codec = 2;
                    }
                } else {
                    self.prefix = 0;
                }
            } else if self.protocol == Protocol::Bbk {
                // $D6 on the parallel bus arrives as $6B on the serial pin.
                self.codec = u8::from(byte == 0x6b);
            } else {
                self.codec = match byte {
                    0x50 => 1,
                    0xd0 => 2,
                    _ => 0,
                };
            }
            return None;
        }
        let tables = if self.codec == 1 { &D6 } else { &PE };
        let mut stream = self.fifo;
        let mut frame = [0; 12];
        match stream.take(4)? {
            0 => {}
            15 => {
                if stream.used & 7 != 0 {
                    stream.take(stream.used & 7)?;
                }
                self.fifo = stream;
                self.stopped = true;
                self.frames = 0;
                self.output = 0;
                self.prev = [0; 12];
                return None;
            }
            energy => {
                frame[0] = tables[0][energy];
                let repeat = stream.take(1)? != 0;
                frame[1] = stream.field(tables[1])?;
                if repeat {
                    frame[2..].copy_from_slice(&self.prev[2..]);
                } else {
                    let end = if frame[1] == 0 { 6 } else { 12 };
                    for i in 2..end {
                        frame[i] = stream.field(tables[i])?;
                    }
                }
            }
        }
        self.fifo = stream;
        if self.frames == 0 {
            self.prev = frame;
        } else {
            self.next = frame;
        }
        self.frames += 1;
        Some(())
    }
    pub(crate) fn tick(&mut self, rate: u32) {
        self.phase += if self.protocol == Protocol::Abm {
            640_000
        } else {
            800_000
        };
        if self.phase < rate {
            return;
        }
        self.phase -= rate;
        if self.warmup != 0 {
            self.warmup -= 1;
            return;
        }
        if self.frames < 2 && self.decode().is_none() {
            return;
        }
        if self.frames < 2 {
            return;
        }
        if self.sample == 0 {
            self.current = self.prev;
        }
        self.pitch -= 16;
        if self.pitch < 0 {
            if (self.prev[1] == 0) == (self.next[1] == 0)
                && self.prev[0] != 0
                && (self.prev[1] != 0 || self.next[0] != 0)
            {
                let ratio = (i32::from(self.sample) << 15) / 200;
                for (i, v) in self.current.iter_mut().enumerate() {
                    let from = i32::from(self.prev[i]);
                    *v = (from + (((i32::from(self.next[i]) - from) * ratio) >> 15)) as i16;
                }
            }
            self.pitch = if self.current[1] == 0 {
                128
            } else {
                self.pitch + i32::from(self.current[1])
            };
        }
        let excitation = if self.current[1] != 0 {
            CHIRP.get(self.pitch as usize).copied().unwrap_or(0)
        } else if self.current[0] != 0 {
            self.noise <<= 1;
            self.noise |= ((self.noise >> 12) ^ (self.noise >> 13)) & 1;
            if self.noise & 1 != 0 {
                1408
            } else {
                -1408
            }
        } else {
            0
        };
        let gain = if self.codec == 1 { 12 } else { 8 };
        let mut y = gain * ((i32::from(excitation) * i32::from(self.current[0])) >> 15);
        for i in (0..10).rev() {
            let k = i32::from(self.current[i + 2]);
            let x = i32::from(self.delay[i]);
            y = (y - ((x * k) >> 15)).clamp(-27500, 27500);
            if i < 9 {
                self.delay[i + 1] = (x + ((y * k) >> 15)) as i16;
            }
        }
        self.delay[0] = y as i16;
        self.output = y as i16;
        self.sample += 1;
        self.warmup = 79;
        if self.sample == 200 {
            self.prev = self.next;
            self.sample = 0;
            self.frames = 1;
        }
    }
    pub(crate) fn level(&self) -> f32 {
        f32::from(self.output) / 16384.0
    }
    pub(crate) fn save(&self, w: &mut StateWriter) {
        if self.protocol == Protocol::Abm {
            w.write_u8(self.prefix);
        }
        w.write_bytes(&self.fifo.bits.to_le_bytes());
        w.write_bytes(&[self.fifo.used, self.codec, self.frames]);
        w.write_bool(self.stopped);
        w.write_u32(self.warmup);
        w.write_u32(self.phase);
        w.write_u16(self.sample);
        w.write_i32(self.pitch);
        w.write_u16(self.noise);
        w.write_i16(self.output);
        for v in self
            .prev
            .iter()
            .chain(&self.next)
            .chain(&self.current)
            .chain(&self.delay)
        {
            w.write_i16(*v);
        }
    }
    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        if self.protocol == Protocol::Abm {
            self.prefix = r.read_u8()?;
        }
        self.fifo.bits = u128::from_le_bytes(r.read_bytes(16)?.try_into().unwrap());
        self.fifo.used = r.read_u8()?;
        self.codec = r.read_u8()?;
        self.frames = r.read_u8()?;
        self.stopped = r.read_bool()?;
        self.warmup = r.read_u32()?;
        self.phase = r.read_u32()?;
        self.sample = r.read_u16()?;
        self.pitch = r.read_i32()?;
        self.noise = r.read_u16()?;
        self.output = r.read_i16()?;
        for v in self
            .prev
            .iter_mut()
            .chain(&mut self.next)
            .chain(&mut self.current)
            .chain(&mut self.delay)
        {
            *v = r.read_i16()?;
        }
        if self.prefix > 2
            || self.fifo.used > 128
            || self.frames > 2
            || self.codec > 2
            || self.sample >= 200
            || self.phase > 2000000
            || self.warmup > 16000
            || !(0..=32767).contains(&self.pitch)
            || [self.prev, self.next, self.current]
                .iter()
                .any(|f| f[1] != 0 && f[1] < 16)
        {
            return Err(EmuError::corrupt_state("Invalid LPC speech state."));
        }
        Ok(())
    }
}
