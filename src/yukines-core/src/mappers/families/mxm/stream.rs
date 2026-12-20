//! Mapper 128 streaming interface. Media may be embedded as miscellaneous ROM
//! or supplied as a read-only stream. Save states record the logical offset.
use super::Mxm1;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::EmuError;
use std::io::{Read, Seek, SeekFrom};

const FRAME: usize = 0x8000;
const VIDEO: usize = 4 * FRAME;
// 50 MHz and the NTSC CPU clock expressed in common integer units.
const PERIOD: u32 = 1131 * 196_875;
const WIDTH: u32 = 300 * 196_875;

#[derive(Default)]
pub(super) struct Stream {
    pub input: Option<std::fs::File>,
    header: [u8; 8],
    count: u32,
    reply: u8,
    position: u32,
    status: u8,
    armed: bool,
    slot: u8,
    palette: u8,
    pcm: u8,
    index: u16,
    phase: u32,
}
impl Stream {
    pub fn new() -> Self {
        Self {
            slot: 4,
            pcm: 32,
            phase: WIDTH,
            ..Self::default()
        }
    }

    fn block(&mut self, c: &mut CartData, n: u32) -> bool {
        let pos = self.position as usize;
        if !self.armed || n != 8192 || pos % 8192 != 0 {
            return false;
        }
        self.armed = false;
        let dst = &mut c.wram[pos % VIDEO..pos % VIDEO + 8192];
        if let Some(input) = &mut self.input {
            let mut block = [0; 8192];
            if input
                .seek(SeekFrom::Start(u64::from(self.position)))
                .is_err()
                || input.read_exact(&mut block).is_err()
            {
                return false;
            }
            dst.copy_from_slice(&block);
        } else if let Some(bytes) = c.misc_rom.get(pos..).and_then(|x| x.get(..8192)) {
            dst.copy_from_slice(bytes);
        } else {
            return false;
        }
        self.position = self.position.wrapping_add(n);
        true
    }

    fn push(&mut self, c: &mut CartData, v: u8) {
        if let Some(slot) = self.header.get_mut(self.count as usize) {
            *slot = v;
        }
        self.count += 1;
        match self.count {
            1 if v != 0x2b => self.count = 0,
            2 if v != 0xd4 => self.count = 0,
            4 if v != !self.header[2] => self.count = 0,
            1..=3 => {}
            _ => {
                match self.header[2] {
                    0xc9 => {
                        // Skip the opaque selector bytes. No filenames are
                        // retained or resolved by the cartridge.
                        let n = u16::from_le_bytes([self.header[5], self.header[6]]);
                        if self.count < 7 + u32::from(n) {
                            return;
                        }
                        self.status = u8::from(
                            self.header[4] != 1 || (self.input.is_none() && c.misc_rom.is_empty()),
                        );
                        self.position = 0;
                    }
                    0x10 => self.reply = 2,
                    0xcf | 0xca => {
                        if self.count < 8 {
                            return;
                        }
                        let n = u32::from_le_bytes(self.header[4..8].try_into().unwrap());
                        if self.header[2] == 0xcf {
                            self.position = n;
                        } else {
                            self.status = u8::from(!self.block(c, n));
                        }
                    }
                    _ => {}
                }
                self.count = 0;
            }
        }
    }
    pub fn peek(&self, c: &CartData, a: u16) -> Option<u8> {
        match a {
            0x40f0 => Some(match self.reply {
                2 => 0xa5,
                1 => self.status,
                _ => 0,
            }),
            0x40f1 => Some(if self.reply == 0 { 0xc1 } else { 0x41 }),
            0x5096 => Some(0x11),
            0x5099 => Some(
                c.wram[usize::from(self.palette >> 4) * FRAME
                    + 0x3c00
                    + usize::from(self.palette & 15)],
            ),
            0x50b9 => Some(self.pcm),
            _ => None,
        }
    }
    pub fn consume(&mut self, a: u16) {
        match a {
            0x40f0 => self.reply = self.reply.saturating_sub(1),
            0x5099 => self.palette = (self.palette + 1) & 63,
            _ => {}
        }
    }
    pub fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.header);
        w.write_u32(self.count);
        w.write_u8(self.reply);
        w.write_u32(self.position);
        w.write_u8(self.status);
        w.write_bool(self.armed);
        w.write_bytes(&[self.slot, self.palette, self.pcm]);
        w.write_u16(self.index);
        w.write_u32(self.phase);
    }
    pub fn load(&mut self, r: &mut StateReader<'_>) -> Result<(), EmuError> {
        r.read_into(&mut self.header)?;
        self.count = r.read_u32()?.min(65542);
        self.reply = r.read_u8()?;
        self.position = r.read_u32()?;
        self.status = r.read_u8()?;
        self.armed = r.read_bool()?;
        self.slot = r.read_u8()?;
        self.palette = r.read_u8()? & 63;
        self.pcm = r.read_u8()?;
        self.index = r.read_u16()?;
        self.phase = r.read_u32()? % PERIOD;
        Ok(())
    }
}
impl Mxm1 {
    pub(super) fn stream_write(&mut self, c: &mut CartData, a: u16, v: u8) {
        let m = &mut self.stream;
        match a {
            0x40f0 => m.push(c, v),
            0x5093 => m.armed = self.regs[0x97] & 1 != 0 && self.regs[0x95] & 1 == 0 && v == 0x11,
            0x5098 if m.slot != v => {
                m.slot = v;
                m.index = 0;
            }
            0x50b0 if v & 0x20 == 0 => {
                m.phase = WIDTH;
                self.raster.irq = false;
            }
            _ => {}
        }
    }
    pub(super) fn pcm_tick(&mut self, c: &CartData) {
        if self.regs[0xb0] & 0x20 == 0 {
            return;
        }
        // 50 MHz FPGA, one pulse every 1131 clocks. The ROM services
        // each IRQ by copying $50B9 to the console's $4011 DAC.
        let m = &mut self.stream;
        m.phase += 500_000 * 11;
        if m.phase >= PERIOD {
            m.phase -= PERIOD;
            if m.slot < 4 && m.index < 735 {
                m.pcm = c.wram[usize::from(m.slot) * FRAME + 0x3c10 + usize::from(m.index)];
                m.index += 1;
            }
        }
        self.raster.irq = m.phase < WIDTH;
    }
    pub(super) fn stream_fetch(&mut self, c: &CartData, a: u16, bg: bool) -> u8 {
        if bg && self.regs[0x40] & 128 != 0 {
            let tile = usize::from(self.raster.tile);
            if a < 0x2000 && self.stream.slot < 4 {
                return c.wram[usize::from(self.stream.slot) * FRAME
                    + (tile & 1023) * 16
                    + usize::from(a & 15)];
            }
            if a >= 0x2000 {
                if a & 1023 < 960 {
                    self.raster.tile = a & 4095;
                } else {
                    let b = self.desc.staged[tile >> 10];
                    let i = usize::from(b.number) * 2048 + 2 * (tile & 1023) + 1;
                    if let Some(attr) = c.wram.get(i) {
                        return (attr >> 6) * 0x55;
                    }
                }
            }
        }
        self.vram(c, a)
    }
}
