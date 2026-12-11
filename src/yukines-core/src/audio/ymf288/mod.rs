//! Yamaha YMF288 (OPN3L), medium fidelity.
//!
//! Pure Rust port of the YMF288 subset of Aaron Giles's ymfm.
//! Copyright (c) 2021, Aaron Giles. See LICENSE for the BSD-3-Clause terms.
//! The divider is fixed at six, with no CSM, ADPCM-B or SSG I/O ports.

mod adpcm_a;
mod fm;
mod ssg;

use std::io::{self, Read};
use std::path::Path;

use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};
use adpcm_a::AdpcmA;
use fm::Fm;
use ssg::Ssg;

pub const CLOCK_RATE: u32 = 8_000_000;
const PRESCALE: u32 = 6;
pub const CLOCKS_PER_SAMPLE: u32 = PRESCALE * 24;
pub const ADPCM_ROM_SIZE: usize = 0x2000;
pub const ADPCM_ROM_NAMES: [&str; 2] = ["ymf288_adpcm_rom.bin", "ym2608_adpcm_rom.bin"];

/// Reads an exact-size rhythm ROM without allocating for oversized files.
pub fn read_adpcm_rom(path: &Path) -> io::Result<Vec<u8>> {
    let mut data = Vec::with_capacity(ADPCM_ROM_SIZE + 1);
    std::fs::File::open(path)?
        .take((ADPCM_ROM_SIZE + 1) as u64)
        .read_to_end(&mut data)?;
    if data.len() != ADPCM_ROM_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Expected an 8 KiB rhythm ROM.",
        ));
    }
    Ok(data)
}

pub struct Ymf288 {
    fm: Fm,
    ssg: Ssg,
    rhythm: AdpcmA,
    address: u16,
    irq_enable: u8,
    flag_control: u8,
    status: u8,
    timers: [u32; 2],
    busy: u32,
}

impl Default for Ymf288 {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Ymf288 {
    /// Creates a chip with an optional 8 KiB rhythm ROM.
    pub fn new(rom: Option<&[u8]>) -> Self {
        Self {
            fm: Fm::default(),
            ssg: Ssg::default(),
            rhythm: AdpcmA::new(rom),
            address: 0,
            irq_enable: 3,
            flag_control: 0,
            status: 0,
            timers: [0; 2],
            busy: 0,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.fm = Fm::default();
        self.ssg = Ssg::default();
        self.rhythm.reset();
        self.address = 0;
        self.irq_enable = 3;
        self.flag_control = 0;
        self.status = 0;
        self.timers = [0; 2];
        self.busy = 0;
    }

    fn native_mode(&self) -> bool {
        self.fm.regs[0x20] & 2 != 0
    }

    pub fn irq_pending(&self) -> bool {
        self.status & self.irq_enable & !self.flag_control != 0
    }

    pub fn read(&mut self, offset: u8) -> u8 {
        let busy = u8::from(self.busy != 0) << 7;
        match offset & 3 {
            0 => self.status | busy,
            1 => match self.address {
                0..=0x0d => self.ssg.read(self.address as usize),
                0x0e..=0x0f => 0xff,
                0xff => 2,
                addr if self.native_mode() => self.fm.regs[usize::from(addr)],
                _ => 0,
            },
            2 => {
                self.status &= !self.flag_control;
                self.status | busy
            }
            _ => 0,
        }
    }

    pub fn write(&mut self, offset: u8, data: u8) {
        let port = offset & 3;
        let bank = u16::from(port & 2) << 7;
        if port & 1 == 0 {
            self.address = bank | u16::from(data);
            if self.native_mode() {
                self.busy = 16;
            }
            return;
        }
        if self.address & 0x100 != bank {
            return;
        }

        self.busy = if self.native_mode() {
            16
        } else {
            32 * PRESCALE
        };
        match self.address {
            0..=0x0d => self.ssg.write(self.address as usize, data),
            0x0e..=0x0f => {}
            0x10..=0x1f => {
                self.rhythm.write(usize::from(self.address & 0x0f), data);
                self.busy = 32 * PRESCALE;
            }
            0x27 => self.write_mode(data & 0x7f),
            0x29 => self.irq_enable = data,
            0x110 if data & 0x80 != 0 => self.status = 0,
            0x110 => self.flag_control = data,
            addr => self.fm.write(usize::from(addr), data),
        }
    }

    fn timer_period(&self, timer: usize) -> u32 {
        if timer == 0 {
            let value = (u32::from(self.fm.regs[0x24]) << 2) | u32::from(self.fm.regs[0x25] & 3);
            1024 - value
        } else {
            (256 - u32::from(self.fm.regs[0x26])) * 16
        }
    }

    fn write_mode(&mut self, data: u8) {
        self.fm.write(0x27, data);
        self.status &= !(data >> 4);
        for timer in 0..2 {
            if data & (1 << timer) == 0 {
                self.timers[timer] = 0;
            } else if self.timers[timer] == 0 {
                // Timer B shares a free-running divide-by-16 counter.
                let elapsed = if timer == 1 {
                    u32::from(self.fm.clocks & 15)
                } else {
                    0
                };
                self.timers[timer] = (self.timer_period(timer) - elapsed) * CLOCKS_PER_SAMPLE;
            }
        }
    }

    /// Advances timers and the busy signal by master clocks.
    pub fn clock(&mut self, clocks: u32) {
        self.busy = self.busy.saturating_sub(clocks);
        for timer in 0..2 {
            let remaining = self.timers[timer];
            if remaining == 0 {
                continue;
            }
            if clocks < remaining {
                self.timers[timer] -= clocks;
            } else {
                if self.fm.regs[0x27] & (4 << timer) != 0 {
                    self.status |= 1 << timer;
                }
                let period = self.timer_period(timer) * CLOCKS_PER_SAMPLE;
                self.timers[timer] = period - (clocks - remaining) % period;
            }
        }
    }

    /// Generates one sample at clock/144 as [FM + rhythm left, right, SSG].
    /// The combined FM and rhythm outputs can exceed the signed 16-bit range.
    /// Call at each sample boundary while advancing master clocks with clock().
    pub fn generate(&mut self) -> [i32; 3] {
        let mut stereo = self.fm.generate(self.irq_enable & 0x80 != 0);
        self.rhythm
            .clock_and_mix(self.fm.envelope_clock, &mut stereo);
        [stereo[0], stereo[1], self.ssg.generate()]
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.address);
        w.write_u8(self.irq_enable);
        w.write_u8(self.flag_control);
        w.write_u8(self.status);
        for timer in self.timers {
            w.write_u32(timer);
        }
        w.write_u32(self.busy);
        self.fm.save(w);
        self.ssg.save(w);
        self.rhythm.save(w);
    }

    pub fn load_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.address = r.read_u16()?;
        self.irq_enable = r.read_u8()?;
        self.flag_control = r.read_u8()?;
        self.status = r.read_u8()?;
        for timer in &mut self.timers {
            *timer = r.read_u32()?;
        }
        self.busy = r.read_u32()?;
        if self.address >= 0x200 || self.status > 3 {
            return Err(EmuError::corrupt_state(
                "Invalid YMF288 register interface.",
            ));
        }
        self.fm.load(r)?;
        self.ssg.load(r)?;
        self.rhythm.load(r)
    }
}
