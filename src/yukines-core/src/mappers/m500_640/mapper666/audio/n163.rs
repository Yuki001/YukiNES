//! Banked 1 KiB wave RAM. The parallel mixer runs every active voice
//! every 15 M2 clocks and preserves 14 fractional bits per phase.
use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

pub(super) struct Wavetable {
    ram: [u8; 1024],
    fraction: [u16; 8],
    pages: [u8; 8],
    pub(super) addr: u8,
    pub(super) control: u8,
    pub(super) window: u8,
    divider: u8,
    channel: u8,
    pub(super) output: i16,
}

impl Default for Wavetable {
    fn default() -> Self {
        Self {
            ram: [0; 1024],
            fraction: [0; 8],
            pages: [0; 8],
            addr: 0,
            control: 0x8f,
            window: 0,
            divider: 0,
            channel: 7,
            output: 0,
        }
    }
}

impl Wavetable {
    fn offset(&self) -> usize {
        let page = if self.window & 0x80 != 0 {
            self.window & 7
        } else {
            0
        };
        usize::from(page) * 128 + usize::from(self.addr & 127)
    }

    pub(super) fn set_page(&mut self, value: u8) {
        self.window = value & !8;
        if value & 8 != 0 {
            self.pages[usize::from(value >> 4 & 7)] = value & 7;
        }
    }

    pub(super) fn peek(&self) -> u8 {
        self.ram[self.offset()]
    }

    pub(super) fn advance(&mut self) {
        if self.addr & 0x80 != 0 {
            self.addr = 0x80 | self.addr.wrapping_add(1);
        }
    }

    pub(super) fn write(&mut self, value: u8) {
        let index = self.offset();
        self.ram[index] = value;
        if (64..128).contains(&index) && matches!(index & 7, 1 | 3 | 5) {
            self.fraction[(index >> 3) & 7] = 0;
        }
        self.advance();
    }

    pub(super) fn tick(&mut self) {
        self.divider += 1;
        if self.divider != 15 {
            return;
        }
        self.divider = 0;
        let first = 7 - ((self.ram[127] >> 4) & 7);
        if self.control & 0x40 != 0 {
            let ch = self.channel.max(first);
            self.channel = if ch == 7 { first } else { ch + 1 };
            self.fraction[usize::from(ch)] = 0;
            self.output = (self.step(usize::from(ch), 16384) * 16) as i16;
        } else {
            let reciprocal = (16384 + (8 - i32::from(first)) / 2) / (8 - i32::from(first));
            let mut sum = 0;
            for ch in first..8 {
                sum += self.step(usize::from(ch), reciprocal as u32);
            }
            self.output = ((sum * reciprocal) >> 10) as i16;
        }
    }

    fn step(&mut self, ch: usize, reciprocal: u32) -> i32 {
        let regs = &mut self.ram[64 + ch * 8..];
        let freq = u32::from_le_bytes([regs[0], regs[2], regs[4] & 3, 0]);
        let phase = u32::from_le_bytes([regs[1], regs[3], regs[5], 0]);
        let delta = freq * reciprocal + u32::from(self.fraction[ch]);
        self.fraction[ch] = (delta & 0x3fff) as u16;
        let next = phase + (delta >> 14);
        let len = 256 - u32::from(regs[4] & 0xfc);
        let mut index = next >> 16;
        if index >= len {
            index -= len;
        }
        if index >= len {
            index = 0;
        }
        regs[1] = next as u8;
        regs[3] = (next >> 8) as u8;
        regs[5] = index as u8;
        let sample = regs[6].wrapping_add(regs[5]);
        let volume = regs[7] & 15;
        let page = if self.control & 0x20 != 0 {
            self.pages[ch]
        } else {
            0
        };
        let byte = self.ram[usize::from(page) * 128 + usize::from(sample >> 1)];
        let nibble = (byte >> ((sample & 1) * 4)) & 15;
        (i32::from(nibble) * 2 - 15) * i32::from(volume)
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.ram);
        for f in self.fraction {
            w.write_u16(f);
        }
        w.write_bytes(&self.pages);
        w.write_bytes(&[
            self.addr,
            self.control,
            self.window,
            self.divider,
            self.channel,
        ]);
        w.write_i16(self.output);
    }

    pub(super) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.ram)?;
        for f in &mut self.fraction {
            *f = r.read_u16()?;
        }
        r.read_into(&mut self.pages)?;
        self.addr = r.read_u8()?;
        self.control = r.read_u8()?;
        self.window = r.read_u8()?;
        self.divider = r.read_u8()?;
        self.channel = r.read_u8()?;
        self.output = r.read_i16()?;
        if self.divider >= 15
            || self.channel >= 8
            || self.pages.iter().any(|&p| p > 7)
            || self.fraction.iter().any(|&f| f >= 16384)
        {
            return Err(EmuError::corrupt_state("Invalid banked N163 state"));
        }
        Ok(())
    }
}
