//! BIOS overlays, loader RAM and game banking for plug-through cartridges.
use super::sha256::Sha256;
use crate::error::{EmuError, EmuResult};
use crate::ppu::Mirroring;
use crate::savestate::{StateReader, StateWriter};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Model {
    Replay,
    Bung,
    Turbo4,
    Turbo6,
    Magic,
    Doctor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Phase {
    Pass,
    Load,
    Game,
}

#[derive(Clone, Debug)]
pub struct PlugThrough {
    model: Model,
    bios: Vec<u8>,
    digest: [u8; 32],
    prg: Vec<u8>,
    chr: Vec<u8>,
    ram: Vec<u8>,
    phase: Phase,
    regs: [u8; 32],
    mode: u8,
    latch: u8,
    page: u8,
    mirror: u8,
    protected: bool,
    banking: u8,
    counter: u16,
    target: u16,
    counting: bool,
    irq: bool,
    a12: bool,
}

enum Window {
    Bios(usize),
    Prg(usize),
    Ram(usize),
    Fds(usize),
    Value(u8),
}

impl PlugThrough {
    /// Known raw BIOS filenames select the copier model; cartridge and disk
    /// firmware remain independent of the attached game image.
    pub(crate) fn load(path: &Path, fds: bool) -> EmuResult<Option<Box<Self>>> {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_uppercase();
        let (model, size) = match name.as_str() {
            "PAR12B.BIN" => (Model::Replay, 40),
            "BGD1M.BIN" | "VGC1M.BIN" => (Model::Bung, 8),
            "VTGD4.BIN" => (Model::Turbo4, 8),
            "VTGD6.BIN" => (Model::Turbo6, 8),
            "FFESMC.BIN" => (Model::Magic, 16),
            "DRPCJR.BIN" => (Model::Doctor, 32),
            _ => return Ok(None),
        };
        if fds && model == Model::Replay {
            return Ok(None);
        }
        let bios = std::fs::read(path)?;
        if bios.len() != size * 1024 {
            return Err(EmuError::invalid_rom(format!(
                "{name} requires {size} KiB."
            )));
        }
        let mut hash = Sha256::new();
        hash.update(&bios);
        let (prg, chr, ram) = match model {
            Model::Replay => (0, 0, 4),
            Model::Bung => (128, 32, 0),
            Model::Doctor => (512, 512, 8),
            Model::Magic => (512, 256, 36),
            _ => (512, 256, 0),
        };
        let mut device = Box::new(Self {
            model,
            bios,
            digest: hash.finish(),
            prg: vec![0; prg * 1024],
            chr: vec![0; chr * 1024],
            ram: vec![0; ram * 1024],
            phase: Phase::Load,
            regs: [0; 32],
            mode: 0,
            latch: 0,
            page: 0,
            mirror: 2,
            protected: true,
            banking: 0,
            counter: 0,
            target: 0,
            counting: false,
            irq: false,
            a12: false,
        });
        device.reset(true);
        Ok(Some(device))
    }

    pub(crate) fn reset(&mut self, hard: bool) {
        if hard {
            self.prg.fill(0);
            self.chr.fill(0);
            self.ram.fill(0);
            self.regs.fill(0);
            self.latch = 0;
            self.mode = 0;
            self.banking = 0;
            self.counter = 0;
            self.target = 0;
            self.counting = false;
            self.irq = false;
            self.a12 = false;
            self.page = 0;
            self.mirror = 2;
            self.protected = true;
            self.phase = if self.model == Model::Bung {
                Phase::Pass
            } else {
                Phase::Load
            };
            if self.turbo() {
                self.mode = 4;
                self.protected = false;
                self.mirror = 0;
                self.regs[1] = 3;
                self.regs[4..8].copy_from_slice(&[12, 13, 14, 15]);
            }
        }
        if matches!(self.model, Model::Replay | Model::Doctor) {
            self.phase = Phase::Load;
            self.regs[14] = 3;
        }
    }

    fn turbo(&self) -> bool {
        matches!(self.model, Model::Turbo4 | Model::Turbo6)
    }

    pub(crate) fn mirroring(&self) -> Option<Mirroring> {
        if self.phase == Phase::Pass
            || self.model == Model::Replay && self.phase == Phase::Game
            || self.model == Model::Bung && self.phase == Phase::Load
        {
            return None;
        }
        Some(match self.mirror {
            0 => Mirroring::SingleLow,
            1 => Mirroring::SingleHigh,
            2 => Mirroring::Vertical,
            _ => Mirroring::Horizontal,
        })
    }

    pub(crate) fn irq_line(&self) -> bool {
        self.irq
    }

    fn magic_tick(&mut self) {
        if self.counter == u16::MAX {
            self.counting = false;
            self.irq = true;
        } else {
            self.counter += 1;
        }
    }

    pub(crate) fn cpu_tick(&mut self) {
        if !self.counting {
            return;
        }
        if self.turbo() {
            if self.counter == self.target && self.target != u16::MAX {
                self.irq = true;
            } else {
                self.counter = self.counter.wrapping_add(1);
            }
        } else if self.model == Model::Magic && self.regs[0] & 8 == 0 {
            self.magic_tick();
        }
    }

    pub(crate) fn ppu_tick(&mut self, addr: u16) {
        if self.model == Model::Magic {
            let high = addr & 0x1000 != 0;
            if self.counting && high && !self.a12 && self.regs[0] & 8 != 0 {
                self.magic_tick();
            }
            self.a12 = high;
        }
    }

    pub(crate) fn nmi_vector(&mut self) {
        if self.model == Model::Replay {
            self.phase = if self.phase == Phase::Load {
                Phase::Game
            } else {
                Phase::Load
            };
        }
    }

    // The latch selects two 16 KiB windows and one 8 KiB pattern bank.
    fn banks(&self) -> (u8, u8, u8) {
        let v = self.latch;
        match self.mode {
            2 if self.model == Model::Bung => (0, 1, 0),
            0..=3 if self.model == Model::Bung => (v & 7, 7, 0),
            0 => (v & 7, 7, 0),
            1 => (v >> 2 & 15, 7, v & 3),
            2 => (v & 15, 15, 0),
            3 => (15, v & 15, v >> 4 & 3),
            4 => (v >> 3 & 6, (v >> 3 & 6) | 1, v & 3),
            5 => (6, 7, v & 3),
            6 => (6, 7, v & 1),
            _ => (6, 7, 0),
        }
    }

    fn prg_bank(&self, slot: usize) -> usize {
        let selected = self.regs[4 + slot];
        let bank = if self.model == Model::Magic && (self.phase == Phase::Load || self.banking != 0)
        {
            selected
                & if self.banking == 1 && self.phase == Phase::Game {
                    31
                } else {
                    63
                }
        } else if self.turbo() && self.regs[1] & 128 != 0 {
            selected
        } else if self.turbo() && self.banking != 0 {
            (selected & 15) | if slot < 2 { self.regs[0] >> 2 & 16 } else { 0 }
        } else if self.turbo() && self.mode >= 6 {
            let v = self.latch;
            [
                if self.mode == 6 { v & 15 } else { v & 14 },
                (v >> 4) | (self.mode & 1),
                14,
                15,
            ][slot]
        } else {
            let (a, b, _) = self.banks();
            [a * 2, a * 2 + 1, b * 2, b * 2 + 1][slot]
        };
        usize::from(bank & if self.model == Model::Turbo6 { 31 } else { 63 })
    }

    fn window(&self, addr: u16, write: bool) -> Option<Window> {
        use Window::*;
        let a = usize::from(addr);
        if self.model == Model::Replay {
            return match addr {
                0x5000..=0x5fff => Some(Ram(a & 4095)),
                0x8000.. if !write && self.phase == Phase::Load => Some(Bios(a & 32767)),
                _ => None,
            };
        }
        if self.model == Model::Magic && (0x5000..0x6000).contains(&addr) {
            return (!write || self.phase != Phase::Pass).then_some(Ram(a & 4095));
        }
        if self.phase == Phase::Pass {
            return None;
        }
        if self.turbo() && matches!(addr, 0x440c | 0x440d) {
            return Some(Value(self.counter.to_be_bytes()[a & 1]));
        }
        let load = self.phase == Phase::Load;
        if self.model == Model::Magic {
            match addr {
                0x4500 => {
                    return Some(Value(
                        0x40 | self.mode << 3
                            | (self.mirror & 1) << 2
                            | u8::from(self.protected) << 1
                            | self.mirror >> 1,
                    ))
                }
                0x4501 => {
                    return Some(Value(
                        self.latch << 2 | [3, 2, 0][usize::from(self.banking)],
                    ))
                }
                0x6000..=0x7fff if !load || self.protected => {
                    return Some(Ram(4096
                        + usize::from(self.regs[0] >> 4 & 3) * 8192
                        + (a & 8191)))
                }
                0xc000.. if load => return Some(Bios(a & 16383)),
                0x6000.. => {}
                _ => return None,
            }
        } else if self.model == Model::Doctor {
            return match addr {
                0x418e => Some(Value(3)),
                0x6000..=0x7fff if !load || self.regs[0] & 128 != 0 => Some(Ram(a & 8191)),
                0xe000.. if load => Some(Bios(
                    4096 * if addr >= 0xf000 {
                        7
                    } else {
                        usize::from(self.regs[0] & 7)
                    } + (a & 4095),
                )),
                0x6000.. if load => Some(Prg(usize::from(self.regs[16 + usize::from(write)] & 15)
                    * 32768
                    + (a & 32767))),
                0x8000.. if self.regs[1] & 0x30 == 0x10 => {
                    let shift = (self.regs[1] >> 2 & 3).min(2);
                    let slot = (a >> 13 & 3) >> shift << shift;
                    let mask = ((self.regs[3] >> 4) << 2 | 3) >> shift;
                    let size = 8192 << shift;
                    Some(Prg(
                        usize::from(self.regs[16 + slot] & mask) * size + (a & (size - 1))
                    ))
                }
                _ => None,
            };
        } else if load {
            return match addr {
                0x4412..=0x4413 if self.turbo() => Some(Value(self.regs[2 + (a & 1)])),
                0x5000..=0x5fff if self.turbo() => Some(Fds(0x1000 + (a & 4095))),
                0x6000..=0xdfff if self.turbo() && self.regs[1] & 4 != 0 => Some(Fds(
                    ((usize::from(self.regs[1] & 3) + 1) & 3) * 8192 + (a & 8191),
                )),
                0x6000..=0xdfff => Some(Prg(usize::from(self.page) * 32768 + (a & 32767))),
                0xe000.. => Some(Bios(a & 8191)),
                _ => None,
            };
        } else if addr < 0x8000 {
            return None;
        }
        Some(Prg(self.prg_bank(a >> 13 & 3) * 8192 + (a & 8191)))
    }

    pub(crate) fn read(&self, addr: u16, wram: &[u8]) -> Option<u8> {
        Some(match self.window(addr, false)? {
            Window::Bios(i) => self.bios[i],
            Window::Prg(i) => self.prg[i % self.prg.len()],
            Window::Ram(i) => self.ram[i],
            Window::Fds(i) => *wram.get(i)?,
            Window::Value(v) => v,
        })
    }

    pub(crate) fn write(&mut self, addr: u16, v: u8, wram: &mut [u8]) -> bool {
        if (0x4000..0x5000).contains(&addr) {
            self.register(addr, v);
            return false;
        }
        match self.window(addr, true) {
            Some(Window::Prg(_))
                if self.protected
                    && self.model != Model::Doctor
                    && (self.phase == Phase::Game || self.model == Model::Magic) =>
            {
                self.latch = v;
                if self.banking != 2 {
                    self.regs[4 + usize::from(addr >> 13 & 3)] = v >> 2;
                }
            }
            Some(Window::Prg(i)) => {
                let index = i % self.prg.len();
                self.prg[index] = v;
            }
            Some(Window::Ram(i)) => self.ram[i] = v,
            Some(Window::Fds(i)) => {
                if let Some(byte) = wram.get_mut(i) {
                    *byte = v;
                } else {
                    return false;
                }
            }
            _ => return false,
        }
        true
    }

    fn register(&mut self, addr: u16, v: u8) {
        if self.model == Model::Replay {
            return;
        }
        if self.model == Model::Bung && self.phase == Phase::Pass {
            if matches!(addr, 0x43ff | 0x4fff) {
                self.phase = Phase::Load;
            }
            return;
        }
        match addr {
            0x4180..=0x419f if self.model == Model::Doctor => self.regs[usize::from(addr & 31)] = v,
            0x42fc..=0x42ff if self.model != Model::Bung || addr == 0x42ff => {
                self.mode = v >> 5;
                self.protected = addr & 2 != 0;
                self.mirror = ((addr & 1) as u8) << 1 | (v >> 4 & 1);
                if self.model != Model::Magic {
                    self.phase = Phase::Game;
                }
            }
            0x43ff if self.model == Model::Bung => {
                self.page = v >> 4 & 3;
                self.latch = v & 3;
            }
            0x43fe..=0x43ff if self.turbo() => {
                self.regs[0] = v;
                self.latch = v;
                self.banking = u8::from(addr & 1 == 0);
                self.page = (self.page & 8) | (v >> 4 & 3) | (v >> 1 & 4);
                if self.phase == Phase::Pass {
                    self.phase = Phase::Load;
                }
            }
            0x4400..=0x4407 if self.turbo() => self.regs[8 + usize::from(addr & 7)] = v,
            0x440c | 0x440d if self.turbo() => {
                if addr == 0x440c && v & 128 == 0 {
                    self.counter = 0x8000;
                }
                let mut target = self.target.to_be_bytes();
                target[usize::from(addr & 1)] = v;
                self.target = u16::from_be_bytes(target);
                self.counting = self.target & 0x8000 != 0;
                self.irq = false;
            }
            0x4410 if self.turbo() => {
                self.phase = match v & 3 {
                    3 => Phase::Game,
                    2 => Phase::Load,
                    _ => Phase::Pass,
                }
            }
            0x4411 if self.turbo() => {
                self.regs[1] = v;
                self.page = (self.page & 7) | (v >> 2 & 8);
            }
            0x4412..=0x4413 if self.turbo() => self.regs[2 + usize::from(addr & 1)] = v,
            0x4fff if self.turbo() => self.phase = Phase::Load,
            0x43fc..=0x43ff if self.model == Model::Magic => {
                self.banking = match addr & 3 {
                    0 => 2,
                    2 => 1,
                    _ => 0,
                };
                self.latch = v;
                if self.phase == Phase::Pass {
                    self.phase = Phase::Load;
                }
            }
            0x4500 if self.model == Model::Magic => {
                self.regs[0] = v;
                self.phase = match v >> 6 {
                    0 => Phase::Load,
                    1 => Phase::Game,
                    _ => Phase::Pass,
                };
            }
            0x4501..=0x4503 if self.model == Model::Magic => {
                self.irq = false;
                match addr {
                    0x4501 => self.counting = false,
                    0x4502 => self.counter = (self.counter & 0xff00) | u16::from(v),
                    _ => {
                        self.counter = (self.counter & 255) | (u16::from(v) << 8);
                        self.counting = true;
                    }
                }
            }
            0x4504..=0x4507 if self.model == Model::Magic => {
                self.regs[4 + usize::from(addr & 3)] = if self.banking == 2 { v } else { v >> 2 }
            }
            0x4510..=0x451b if self.model == Model::Magic => {
                self.regs[8 + usize::from(addr & 15)] = v
            }
            _ => {}
        }
    }

    fn chr_index(&self, addr: u16) -> usize {
        let a = usize::from(addr & 8191);
        let slot = a >> 10;
        if self.model == Model::Doctor {
            let shift = if self.phase == Phase::Load {
                3
            } else {
                self.regs[1] & 3
            };
            let mask = if self.phase == Phase::Load {
                63
            } else {
                ((usize::from(self.regs[3] & 15) << 5) | 31) >> shift
            };
            let size = 1024 << shift;
            return (usize::from(self.regs[24 + (slot >> shift << shift)]) & mask) * size
                + (a & (size - 1));
        }
        if self.model == Model::Magic && self.regs[0] & 1 != 0
            || self.turbo() && self.regs[1] & 64 != 0
        {
            return usize::from(self.regs[8 + slot]) * 1024 + (a & 1023);
        }
        let mut bank =
            if self.banking != 0 || self.phase == Phase::Load && self.model != Model::Magic {
                self.latch & 3
            } else {
                self.banks().2
            };
        if self.turbo() {
            bank |= (self.regs[8 + slot] & 0xe0) >> 3;
        }
        usize::from(bank) * 8192 + a
    }

    pub(crate) fn read_chr(&self, addr: u16) -> Option<u8> {
        if self.model == Model::Replay {
            return (self.phase == Phase::Load)
                .then(|| self.bios[32768 + usize::from(addr & 8191)]);
        }
        if self.turbo() && self.phase == Phase::Load && self.regs[1] & 64 != 0 {
            return Some(self.bios[usize::from(addr & 8191)]);
        }
        (self.phase != Phase::Pass).then(|| self.chr[self.chr_index(addr)])
    }

    pub(crate) fn write_chr(&mut self, addr: u16, v: u8) -> bool {
        if self.phase == Phase::Pass {
            return false;
        }
        if self.model == Model::Replay {
            return self.phase == Phase::Load;
        }
        if self.model == Model::Doctor
            || self.phase != Phase::Game
            || !self.protected
            || self.mode < 4
        {
            let i = self.chr_index(addr);
            self.chr[i] = v;
        }
        true
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(b"PLUG");
        w.write_u8(self.model as u8);
        w.write_bytes(&self.digest);
        w.write_bytes(&[
            self.phase as u8,
            self.mode,
            self.latch,
            self.page,
            self.mirror,
            self.banking,
        ]);
        w.write_bool(self.protected);
        w.write_u16(self.counter);
        w.write_u16(self.target);
        w.write_bool(self.counting);
        w.write_bool(self.irq);
        w.write_bool(self.a12);
        for block in [&self.regs[..], &self.prg, &self.chr, &self.ram] {
            w.write_bytes(block);
        }
    }
    pub(crate) fn load_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        if r.read_u8()? != self.model as u8 || r.read_bytes(32)? != self.digest {
            return Err(EmuError::corrupt_state("Plug-through BIOS mismatch."));
        }
        self.phase = match r.read_u8()? {
            0 => Phase::Pass,
            1 => Phase::Load,
            2 => Phase::Game,
            _ => return Err(EmuError::corrupt_state("Invalid plug-through phase.")),
        };
        self.mode = r.read_u8()?;
        self.latch = r.read_u8()?;
        self.page = r.read_u8()?;
        self.mirror = r.read_u8()?;
        let banking = r.read_u8()?;
        if banking > 2 || self.mode > 7 || self.page > 15 || self.mirror > 3 {
            return Err(EmuError::corrupt_state("Invalid plug-through bank."));
        }
        self.banking = banking;
        self.protected = r.read_bool()?;
        self.counter = r.read_u16()?;
        self.target = r.read_u16()?;
        self.counting = r.read_bool()?;
        self.irq = r.read_bool()?;
        self.a12 = r.read_bool()?;
        for block in [
            &mut self.regs[..],
            &mut self.prg,
            &mut self.chr,
            &mut self.ram,
        ] {
            r.read_into(block)?;
        }
        Ok(())
    }
}
