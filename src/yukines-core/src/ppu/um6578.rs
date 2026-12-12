//! UM6578 word nametables and 16-bit PPU address space.
use super::Ppu;
use crate::savestate::{StateReader, StateWriter};

pub(crate) struct Video {
    pub(crate) control: u8,
    pub(crate) palette: [u8; 64],
    // 8 KiB internal VRAM, a separate 2 KiB table, and 32 KiB external RAM.
    memory: Box<[u8]>,
    fetched: [u8; 4],
    shift: [u16; 4],
}

impl Default for Video {
    fn default() -> Self {
        Self {
            control: 0,
            palette: [0; 64],
            memory: vec![0; 0xa800].into_boxed_slice(),
            fetched: [0; 4],
            shift: [0; 4],
        }
    }
}

impl Video {
    // Swap the live 32 KiB aperture with its backing bank. Inactive
    // banks are carried by the cartridge CHR RAM in the state stream.
    pub(crate) fn switch_bank(&mut self, chr: &mut [u8], old: u8, new: u8) {
        for bank in [old, new] {
            let start = usize::from(bank) * 0x8000;
            self.memory[0x2800..].swap_with_slice(&mut chr[start..start + 0x8000]);
        }
    }
    fn index(addr: u16) -> Option<usize> {
        match addr {
            0..=0x27ff => Some(usize::from(addr)),
            0x8000.. => Some(usize::from(addr) - 0x8000 + 0x2800),
            _ => None,
        }
    }
    pub(crate) fn read(&self, addr: u16) -> u8 {
        Self::index(addr).map_or(0xff, |i| self.memory[i])
    }
    pub(crate) fn write(&mut self, addr: u16, value: u8) {
        if let Some(i) = Self::index(addr) {
            self.memory[i] = value;
        }
    }
    pub(super) fn sprite_base(&self, small: bool) -> u16 {
        u16::from(self.control & if small { 12 } else { 8 }) << 10
    }
    pub(super) fn clock(&mut self, reload: bool) {
        for (shift, byte) in self.shift.iter_mut().zip(self.fetched) {
            *shift <<= 1;
            if reload {
                *shift = (*shift & 0xff00) | u16::from(byte);
            }
        }
    }
    pub(super) fn pixel(&self, bit: u8, low: u8) -> (u8, u8) {
        let plane = |i: usize| ((self.shift[i] >> bit) & 1) as u8;
        let high = plane(0) << 2 | plane(1) << 3;
        let palette = plane(2) << 4 | plane(3) << 5;
        if self.control & 0x80 != 0 {
            (low | high, palette)
        } else {
            (low, high | palette)
        }
    }
    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.control);
        w.write_bytes(&self.palette);
        w.write_bytes(&self.memory);
        w.write_bytes(&self.fetched);
        for value in self.shift {
            w.write_u16(value);
        }
    }
    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> crate::error::EmuResult<()> {
        self.control = r.read_u8()?;
        r.read_into(&mut self.palette)?;
        r.read_into(&mut self.memory)?;
        r.read_into(&mut self.fetched)?;
        for word in &mut self.shift {
            *word = r.read_u16()?;
        }
        Ok(())
    }
}

impl Ppu {
    pub(super) fn fetch_um6578(&mut self) {
        let video = self.um6578.as_mut().unwrap();
        let four = video.control & 0x80 != 0;
        let nt = if video.control & 1 == 0 {
            self.v << 1 & 0x1ffe
        } else {
            0x2000 | (self.v << 1 & 0x7fe)
        };
        let phase = (self.dot - 1) & 7;
        match phase {
            0 => self.addr_bus = nt,
            1 => self.nt_byte = video.read(self.addr_bus),
            2 => self.addr_bus = nt + 1,
            3 => {
                self.at_byte = video.read(self.addr_bus);
                for (i, byte) in video.fetched.iter_mut().enumerate() {
                    *byte = if self.at_byte & (0x10 << i) != 0 {
                        0xff
                    } else {
                        0
                    };
                }
            }
            4 | 6 => {
                let tile = self.nt_byte & if four { 0xfe } else { 0xff };
                self.addr_bus = (u16::from(self.at_byte & 15) << 12)
                    | (u16::from(tile) << 4)
                    | (self.v >> 12 & 7)
                    | if phase == 6 { 8 } else { 0 };
            }
            5 | 7 => {
                let byte = video.read(self.addr_bus);
                if four {
                    video.fetched[usize::from(phase == 7)] = video.read(self.addr_bus | 16);
                }
                if phase == 5 {
                    self.bg_lo = byte;
                } else {
                    self.bg_hi = byte;
                    self.bump_horiz();
                }
            }
            _ => unreachable!(),
        }
    }
}
