//! Three independently clocked bitstream readers, two modulated wave
//! channels and their shared delay line feed the mapper's signed PCM mixer.
use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

const RATES: [u16; 16] = [
    428, 380, 340, 320, 286, 254, 226, 214, 190, 160, 142, 128, 106, 84, 72, 54,
];

struct Delta {
    ram: Vec<u8>,
    write_pos: usize,
    page: u8,
    start: u32,
    bit: u32,
    length: u16,
    left: u16,
    timer: u16,
    period: u16,
    fraction: u8,
    level: u8,
    gain: u8,
}

impl Delta {
    fn new(size: usize) -> Self {
        Self {
            ram: vec![0; size],
            write_pos: 0,
            page: 0,
            start: 0,
            bit: 0,
            length: 0,
            left: 0,
            timer: 0,
            period: RATES[0],
            fraction: 0,
            level: 32,
            gain: 0,
        }
    }

    fn stop(&mut self) {
        self.left = 0;
        self.timer = 0;
        self.level = 32;
    }

    fn upload(&mut self, page: u8) {
        self.stop();
        self.write_pos = (usize::from(page) * 64) & (self.ram.len() - 1);
    }

    fn push(&mut self, byte: u8) {
        self.ram[self.write_pos] = byte;
        self.write_pos = (self.write_pos + 1) & (self.ram.len() - 1);
    }

    fn control(&mut self, value: u8) {
        self.period = RATES[usize::from(value & 15)];
        self.gain = value >> 4;
    }

    fn start(&mut self, value: u8, fine: u16) {
        self.start = u32::from(self.page) * 512;
        self.bit = self.start;
        self.length = u16::from(value) * 128 + 8;
        self.left = self.length;
        self.level = 32;
        self.timer = if fine == 0 { self.period } else { fine >> 7 };
        self.fraction = (fine & 127) as u8;
    }

    fn tick(&mut self, fine: u16, repeat: bool) {
        if self.timer == 0 {
            return;
        }
        self.timer -= 1;
        if self.timer != 0 {
            return;
        }
        if self.left == 0 {
            // The DAC slews back to its midpoint when the last bit expires.
            if self.level != 32 {
                self.level = if self.level < 32 {
                    self.level + 1
                } else {
                    self.level - 1
                };
                self.timer = 54;
            }
            return;
        }
        let byte = self.ram[(self.bit as usize >> 3) & (self.ram.len() - 1)];
        self.level = if byte & (1 << (self.bit & 7)) != 0 {
            (self.level + 1).min(63)
        } else {
            self.level.saturating_sub(1)
        };
        self.bit += 1;
        self.left -= 1;
        if self.left == 0 && repeat {
            self.bit = self.start;
            self.left = self.length;
        }
        self.timer = if fine != 0 {
            let next = u32::from(fine) + u32::from(self.fraction);
            self.fraction = (next & 127) as u8;
            (next >> 7) as u16
        } else {
            self.period
        };
    }

    fn output(&self) -> i32 {
        ((i32::from(self.level) - 32) * i32::from(self.gain)) >> 2
    }

    fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.ram);
        w.write_u16(self.write_pos as u16);
        w.write_u8(self.page);
        w.write_u32(self.start);
        w.write_u32(self.bit);
        w.write_u16(self.length);
        w.write_u16(self.left);
        w.write_u16(self.timer);
        w.write_u16(self.period);
        w.write_bytes(&[self.fraction, self.level, self.gain]);
    }

    fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.ram)?;
        self.write_pos = usize::from(r.read_u16()?);
        self.page = r.read_u8()?;
        self.start = r.read_u32()?;
        self.bit = r.read_u32()?;
        self.length = r.read_u16()?;
        self.left = r.read_u16()?;
        self.timer = r.read_u16()?;
        self.period = r.read_u16()?;
        self.fraction = r.read_u8()?;
        self.level = r.read_u8()?;
        self.gain = r.read_u8()?;
        if self.write_pos >= self.ram.len()
            || self.start >= 131072
            || self.bit < self.start
            || self.bit > self.start + u32::from(self.length)
            || self.left > self.length
            || self.level >= 64
            || self.fraction >= 128
            || self.gain > 15
            || !RATES.contains(&self.period)
        {
            return Err(EmuError::corrupt_state("Invalid RC666 PCM reader"));
        }
        Ok(())
    }
}

#[derive(Default)]
struct Wave {
    // Control, attack/decay, sustain/release, write address, modulation depth.
    control: u8,
    ad: u8,
    sr: u8,
    cursor: u8,
    depth: u8,
    phase: u16,
    step: u16,
    mod_phase: u16,
    mod_step: u16,
    envelope: u8,
    stage: u8,
}

impl Wave {
    fn silence(&mut self) {
        self.phase = 0;
        self.mod_phase = 0;
        self.envelope = 0;
        self.stage = 0;
    }

    fn write(&mut self, ram: &mut [u8; 256], reg: u16, v: u8) {
        match reg {
            0 | 1 => set_byte(&mut self.step, reg, v),
            2 => {
                if v & 0x80 == 0 {
                    self.stage = 0;
                } else if v & 0x40 != 0 || self.control & 0x80 == 0 || self.stage == 0 {
                    self.silence();
                    self.stage = 1;
                }
                self.control = v;
            }
            3 => self.ad = v,
            4 => self.sr = v,
            5 => self.cursor = v,
            6 => {
                ram[usize::from(self.cursor)] = v;
                self.cursor = self.cursor.wrapping_add(1);
            }
            7 => self.depth = v,
            8 | 9 => set_byte(&mut self.mod_step, reg, v),
            _ => {}
        }
    }

    fn tick(&mut self, ram: &[u8; 256], slow: bool) -> i32 {
        let level = i32::from(ram[usize::from(self.phase >> 8)] as i8);
        let sample = (level * i32::from(self.control & 15) * i32::from(self.envelope)) >> 12;
        let tri = i32::from(self.mod_phase >> 8);
        let delta = ((2 * tri.min(255 - tri) - 127) * i32::from(self.depth)) >> 3;
        self.phase = self
            .phase
            .wrapping_add(self.step)
            .wrapping_add(delta as u16);
        self.mod_phase = self.mod_phase.wrapping_add(self.mod_step);
        if slow {
            let sustain = (self.sr >> 4) * 17;
            match self.stage {
                1 => {
                    self.envelope = self.envelope.saturating_add((self.ad >> 4) + 1);
                    if self.envelope == 255 {
                        self.stage = 2;
                    }
                }
                2 => {
                    self.envelope = self
                        .envelope
                        .saturating_sub((self.ad & 15) + 1)
                        .max(sustain);
                    if self.envelope == sustain {
                        self.stage = 3;
                    }
                }
                3 => self.envelope = sustain,
                _ => self.envelope = self.envelope.saturating_sub((self.sr & 15) + 1),
            }
        }
        sample
    }

    fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&[
            self.control,
            self.ad,
            self.sr,
            self.cursor,
            self.depth,
            self.envelope,
            self.stage,
        ]);
        w.write_u16(self.phase);
        w.write_u16(self.step);
        w.write_u16(self.mod_phase);
        w.write_u16(self.mod_step);
    }

    fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.control = r.read_u8()?;
        self.ad = r.read_u8()?;
        self.sr = r.read_u8()?;
        self.cursor = r.read_u8()?;
        self.depth = r.read_u8()?;
        self.envelope = r.read_u8()?;
        self.stage = r.read_u8()?;
        self.phase = r.read_u16()?;
        self.step = r.read_u16()?;
        self.mod_phase = r.read_u16()?;
        self.mod_step = r.read_u16()?;
        Ok(())
    }
}

fn set_byte(word: &mut u16, addr: u16, value: u8) {
    let mut bytes = word.to_le_bytes();
    bytes[usize::from(addr & 1)] = value;
    *word = u16::from_le_bytes(bytes);
}

pub(super) struct Pcm {
    pub(super) dac: u8,
    fx: Delta,
    stream: Delta,
    drum: Delta,
    wave: [Wave; 2],
    table: [[u8; 256]; 2],
    enabled: bool,
    repeat: bool,
    fine: u16,
    divider: u16,
    held: i16,
    mix: u8,
    delay: usize,
    pos: usize,
    primed: bool,
    ring: Vec<i16>,
}

impl Default for Pcm {
    fn default() -> Self {
        Self {
            dac: 128,
            fx: Delta::new(4096),
            stream: Delta::new(16384),
            drum: Delta::new(4096),
            wave: Default::default(),
            table: [[0; 256]; 2],
            enabled: false,
            repeat: false,
            fine: 0,
            divider: 0,
            held: 0,
            mix: 0,
            delay: 0,
            pos: 0,
            primed: false,
            ring: vec![0; 8192],
        }
    }
}

impl Pcm {
    fn quiet(&mut self) {
        for ch in &mut self.wave {
            ch.silence();
        }
        self.drum.stop();
        self.divider = 0;
        self.held = 0;
        self.pos = 0;
        self.primed = false;
    }

    fn fine_period(&self) -> u16 {
        if self.enabled && self.fine >= 2048 {
            self.fine
        } else {
            0
        }
    }

    pub(super) fn tick(&mut self) {
        if self.fx.timer != 0 {
            self.fx.tick(0, false);
            self.dac = self.fx.level * 4;
        }
        self.stream
            .tick(self.fine_period(), self.enabled && self.repeat);
        if !self.enabled {
            return;
        }
        self.drum.tick(0, false);
        self.divider += 1;
        if self.divider % 56 != 0 {
            return;
        }
        let slow = self.divider == 56 * 32;
        if slow {
            self.divider = 0;
        }
        let tap = if self.primed {
            i32::from(self.ring[self.pos])
        } else {
            0
        };
        let mut echo = (tap * i32::from(self.mix >> 4)) >> 4;
        let mut output = (tap * i32::from(self.mix & 15)) >> 4;
        for (wave, ram) in self.wave.iter_mut().zip(&self.table) {
            let sample = wave.tick(ram, slow);
            output += sample;
            if wave.control & 32 != 0 {
                echo += sample;
            }
        }
        self.held = output as i16;
        if self.delay != 0 {
            self.ring[self.pos] = echo.clamp(-2048, 2047) as i16;
            self.pos += 1;
            if self.pos == self.delay {
                self.pos = 0;
                self.primed = true;
            }
        }
    }

    pub(super) fn output(&self) -> i32 {
        let mut value = i32::from(self.dac) - 128;
        if self.fx.timer != 0 {
            value = (value * 5) >> 1;
        }
        value += self.stream.output();
        if self.enabled {
            value += i32::from(self.held) + self.drum.output();
        }
        value
    }

    pub(super) fn write(&mut self, addr: u16, v: u8, pcm_enabled: bool) {
        match addr {
            0x41c0 => {
                self.fx.stop();
                self.dac = v;
            }
            0x41c2 if !pcm_enabled => {
                if self.fx.timer != 0 {
                    self.dac = 128;
                }
                self.fx.stop();
                self.stream.stop();
                self.quiet();
            }
            0x41c3 => {
                self.fx.upload(v);
                self.dac = 128;
            }
            0x41c4 => self.fx.push(v),
            0x41c5 => self.fx.period = RATES[usize::from(v & 15)],
            0x41c6 => self.fx.page = v & 63,
            0x41c7 if pcm_enabled => {
                self.fx.start(v, 0);
                self.dac = 128;
            }
            0x41c8 => {
                self.stream.upload(v);
                self.enabled = false;
                self.repeat = false;
                self.fine = 0;
                self.quiet();
            }
            0x41c9 => self.stream.push(v),
            0x41ca => self.stream.control(v),
            0x41cb => self.stream.page = v,
            0x41cc if pcm_enabled => self.stream.start(v, self.fine_period()),
            0x41cd => self.repeat = v & 1 != 0,
            0x41cf => {
                self.enabled = v & 1 != 0;
                if !self.enabled {
                    self.quiet();
                }
            }
            0x41d0..=0x41df => {
                let i = usize::from(addr >> 3 & 1);
                self.wave[i].write(&mut self.table[i], addr & 7, v);
            }
            0x41e0 => {
                self.delay = usize::from(v.min(128)) * 64;
                self.pos = 0;
                self.primed = false;
            }
            0x41e1 => self.mix = v,
            0x41e2 | 0x41e3 => set_byte(&mut self.fine, addr, v),
            0x41e4..=0x41e7 => {
                let i = usize::from(addr >> 1 & 1);
                self.wave[i].write(&mut self.table[i], 8 + (addr & 1), v);
            }
            0x41e8 => self.drum.upload(v),
            0x41e9 => self.drum.push(v),
            0x41ea => self.drum.control(v),
            0x41eb => self.drum.page = v & 63,
            0x41ec if pcm_enabled && self.enabled => self.drum.start(v, 0),
            _ => {}
        }
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.dac);
        self.fx.save(w);
        self.stream.save(w);
        self.drum.save(w);
        for (ch, table) in self.wave.iter().zip(&self.table) {
            ch.save(w);
            w.write_bytes(table);
        }
        w.write_bool(self.enabled);
        w.write_bool(self.repeat);
        w.write_u16(self.fine);
        w.write_u16(self.divider);
        w.write_i16(self.held);
        w.write_u8(self.mix);
        w.write_u16(self.delay as u16);
        w.write_u16(self.pos as u16);
        w.write_bool(self.primed);
        // Changing the delay always invalidates the unread part of the ring.
        for &value in &self.ring[..if self.primed { self.delay } else { self.pos }] {
            w.write_i16(value);
        }
    }

    pub(super) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.dac = r.read_u8()?;
        self.fx.load(r)?;
        self.stream.load(r)?;
        self.drum.load(r)?;
        for (ch, table) in self.wave.iter_mut().zip(&mut self.table) {
            ch.load(r)?;
            r.read_into(table)?;
        }
        self.enabled = r.read_bool()?;
        self.repeat = r.read_bool()?;
        self.fine = r.read_u16()?;
        self.divider = r.read_u16()?;
        self.held = r.read_i16()?;
        self.mix = r.read_u8()?;
        self.delay = usize::from(r.read_u16()?);
        self.pos = usize::from(r.read_u16()?);
        self.primed = r.read_bool()?;
        if self.delay > self.ring.len()
            || self.pos >= self.delay.max(1)
            || (self.primed && self.delay == 0)
            || self.divider >= 56 * 32
        {
            return Err(EmuError::corrupt_state("Invalid RC666 delay state"));
        }
        for value in &mut self.ring[..if self.primed { self.delay } else { self.pos }] {
            *value = r.read_i16()?;
        }
        Ok(())
    }
}
