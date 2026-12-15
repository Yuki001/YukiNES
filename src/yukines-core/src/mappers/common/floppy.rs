//! PC-compatible floppy controller with one populated drive and 512-byte sectors.
//! The CPU services the FIFO through programmed I/O, one byte per request.
use crate::{
    error::EmuResult,
    savestate::{StateReader, StateWriter},
    EmuError,
};

pub const MAX_IMAGE: usize = 2880 * 1024;

#[derive(Clone, Copy)]
struct Geometry {
    cylinders: u8,
    sides: u8,
    sectors: u8,
    rate: u8,
}
fn geometry(size: usize) -> Option<Geometry> {
    if size % 1024 != 0 {
        return None;
    }
    let (cylinders, sides, sectors, rate) = match size / 1024 {
        160 => (40, 1, 8, 2),
        180 => (40, 1, 9, 2),
        320 => (40, 2, 8, 2),
        360 => (40, 2, 9, 2),
        720 => (80, 2, 9, 2),
        1200 => (80, 2, 15, 0),
        1440 => (80, 2, 18, 0),
        2880 => (80, 2, 36, 3),
        _ => return None,
    };
    Some(Geometry {
        cylinders,
        sides,
        sectors,
        rate,
    })
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Phase {
    #[default]
    Command,
    Read,
    Write,
    Format,
    Result,
}

/// The physical connector is fixed by the board, independent of DOR and save states.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum DriveUnit {
    A,
    #[default]
    B,
}

#[derive(Default)]
pub struct FloppyDrive {
    unit: DriveUnit,
    image: Vec<u8>,
    inserted: bool,
    changed: bool,
    protected: bool,
    dirty: bool,
    dor: u8,
    rate: u8,
    config: u8,
    cylinder: u8,
    irq: bool,
    sense: u8,
    poll: u8,
    delay: u16,
    phase: Phase,
    command: [u8; 9],
    len: u8,
    buffer: [u8; 7],
    index: u8,
    count: u8,
    offset: u16,
}

impl FloppyDrive {
    pub(crate) fn new(unit: DriveUnit) -> Self {
        Self {
            unit,
            ..Self::default()
        }
    }
    pub fn unit(&self) -> DriveUnit {
        self.unit
    }
    pub fn write_protected(&self) -> bool {
        self.protected
    }
    pub fn set_write_protected(&mut self, protected: bool) {
        self.protected = protected;
        if protected && matches!(self.phase, Phase::Write | Phase::Format) {
            self.finish(2, 0);
        }
    }
    pub fn mount(&mut self, image: &[u8], protected: bool) -> EmuResult<()> {
        let g = geometry(image.len())
            .ok_or_else(|| EmuError::invalid_rom("Unsupported floppy geometry."))?;
        self.image = image.to_vec();
        self.dirty = false;
        self.protected = protected;
        self.rate = g.rate;
        self.insert(true);
        Ok(())
    }
    pub fn unmount(&mut self) {
        *self = Self::new(self.unit);
        self.changed = true;
    }
    /// Only clear the modified flag if the host exported this exact revision.
    pub fn mark_exported(&mut self, image: &[u8]) {
        if self.image == image {
            self.dirty = false;
        }
    }

    pub fn image(&self) -> &[u8] {
        &self.image
    }
    pub fn inserted(&self) -> bool {
        self.inserted
    }
    pub fn dirty(&self) -> bool {
        self.dirty
    }
    pub fn insert(&mut self, inserted: bool) {
        self.inserted = inserted && !self.image.is_empty();
        self.changed = true;
        self.reset();
    }
    pub(crate) fn reset(&mut self) {
        self.dor = if self.inserted { self.running_dor() } else { 0 };
        self.cylinder = 0;
        self.config = 0;
        self.clear();
    }
    fn clear(&mut self) {
        self.idle();
        self.command = [0; 9];
        self.buffer = [0; 7];
        self.irq = false;
        self.sense = 0x80;
        self.poll = 0;
    }
    pub(crate) fn tick(&mut self) {
        if self.dor & 4 == 0 {
            return;
        }
        if self.delay > 0 {
            self.delay -= 1;
            if self.delay == 0 && self.phase != Phase::Command {
                self.irq = true;
            }
        } else if self.phase == Phase::Command
            && self.len == 0
            && self.poll < 4
            && self.config & 16 == 0
            && !self.irq
        {
            self.sense = 0xc0 | self.poll;
            self.poll += 1;
            self.irq = true;
        }
    }
    pub(crate) fn irq(&self) -> bool {
        self.irq
    }
    fn running_dor(&self) -> u8 {
        let unit = self.unit as u8;
        4 | unit | (0x10 << unit)
    }
    fn ready(&self) -> bool {
        self.inserted
            && self.dor & (self.running_dor() | 3) == self.running_dor()
            && geometry(self.image.len()).is_some_and(|g| self.rate == g.rate)
    }
    fn position(&self) -> Option<usize> {
        let g = geometry(self.image.len())?;
        let [_, _, c, h, r, n, ..] = self.command;
        if c >= g.cylinders || h >= g.sides || !(1..=g.sectors).contains(&r) || n != 2 {
            return None;
        }
        Some(
            ((usize::from(c) * usize::from(g.sides) + usize::from(h)) * usize::from(g.sectors)
                + usize::from(r - 1))
                * 512,
        )
    }
    fn status(&self) -> u8 {
        let flags = match self.phase {
            Phase::Command => {
                if self.len == 0 {
                    0
                } else {
                    0x10
                }
            }
            Phase::Read => 0x70,
            Phase::Write | Phase::Format => 0x30,
            Phase::Result => 0x50,
        };
        flags | if self.delay == 0 { 0x80 } else { 0 }
    }
    pub(crate) fn peek(&self, addr: u16) -> u8 {
        match addr & 7 {
            0 => u8::from(self.irq) << 7,
            2 => self.dor,
            3 => u8::from(self.irq) << 6,
            4 => self.status(),
            5 if self.delay == 0 => match self.phase {
                Phase::Result => self.buffer[usize::from(self.index)],
                Phase::Read => self
                    .position()
                    .map_or(0xff, |pos| self.image[pos + usize::from(self.offset)]),
                _ => 0xff,
            },
            7 => u8::from(self.changed) << 7,
            _ => 0xff,
        }
    }
    pub(crate) fn read(&mut self, addr: u16) -> u8 {
        let value = self.peek(addr);
        match addr & 7 {
            5 if self.delay == 0 && self.status() & 0x40 != 0 => {
                self.irq = false;
                if self.phase == Phase::Read {
                    self.advance();
                } else {
                    self.index += 1;
                    if self.index == self.count {
                        self.idle();
                    }
                }
            }
            7 => self.changed = false,
            _ => {}
        }
        value
    }
    pub(crate) fn write(&mut self, addr: u16, value: u8) {
        match addr & 7 {
            2 => {
                if value & 4 == 0 {
                    self.clear();
                }
                self.dor = value;
            }
            3 => self.irq = false,
            7 => self.rate = value & 3,
            5 if self.dor & 4 != 0 && self.delay == 0 && self.status() & 0x40 == 0 => {
                self.irq = false;
                match self.phase {
                    Phase::Command => {
                        self.command[usize::from(self.len)] = value;
                        self.len += 1;
                        if self.len == self.command_size() {
                            self.execute();
                        }
                    }
                    Phase::Write => {
                        if let Some(pos) = self.position() {
                            self.image[pos + usize::from(self.offset)] = value;
                            self.dirty = true;
                            self.advance();
                        } else {
                            self.finish(4, 0);
                        }
                    }
                    Phase::Format => {
                        self.buffer[usize::from(self.offset)] = value;
                        self.offset += 1;
                        self.delay = 1;
                        if self.offset == 4 {
                            self.offset = 0;
                            let fill = self.command[5];
                            let mut sector = self.command;
                            sector[2..6].copy_from_slice(&self.buffer[..4]);
                            std::mem::swap(&mut sector, &mut self.command);
                            if let Some(pos) =
                                self.position().filter(|_| self.command[2] == self.cylinder)
                            {
                                self.image[pos..pos + 512].fill(fill);
                                self.dirty = true;
                                self.count -= 1;
                                if self.count == 0 {
                                    self.finish(0, 0);
                                } else {
                                    self.command = sector;
                                }
                            } else {
                                self.finish(4, 0);
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    fn idle(&mut self) {
        self.phase = Phase::Command;
        self.len = 0;
        self.offset = 0;
        self.count = 0;
        self.index = 0;
        self.delay = 0;
    }
    fn result(&mut self, bytes: &[u8]) {
        self.idle();
        self.phase = Phase::Result;
        self.count = bytes.len() as u8;
        self.buffer[..bytes.len()].copy_from_slice(bytes);
    }
    fn finish(&mut self, st1: u8, st2: u8) {
        let [_, drive, c, h, r, n, ..] = self.command;
        let st0 = (drive & 7) | if st1 | st2 == 0 { 0 } else { 0x40 };
        self.irq = true;
        self.result(&[st0, st1, st2, c, h, r, n]);
    }
    fn command_size(&self) -> u8 {
        match self.command[0] & 31 {
            3 | 15 => 3,
            4 | 7 | 10 => 2,
            2 | 5 | 6 | 9 | 12 | 17 | 25 | 29 => 9,
            13 => 6,
            19 => 4,
            _ => 1,
        }
    }
    fn execute(&mut self) {
        let [op, unit, c, head, ..] = self.command;
        let selected = unit & 3 == self.unit as u8 && self.dor & 3 == self.unit as u8;
        match op & 31 {
            3 => self.idle(),
            19 => {
                self.config = c;
                self.idle();
            }
            4 => {
                let status = unit & 7
                    | 8
                    | (u8::from(self.cylinder == 0) << 4)
                    | (u8::from(selected && self.inserted) << 5)
                    | (u8::from(self.protected) << 6);
                self.result(&[status]);
            }
            7 | 15 => {
                if selected {
                    self.cylinder = if op & 31 == 7 { 0 } else { c };
                    self.changed = false;
                }
                self.sense = unit & 7 | if selected { 0x20 } else { 0x68 };
                self.irq = true;
                self.idle();
            }
            8 => {
                self.result(&[self.sense, self.cylinder]);
                self.sense = 0x80;
            }
            10 => {
                self.command[2..6].copy_from_slice(&[self.cylinder, unit >> 2 & 1, 1, 2]);
                self.finish(
                    u8::from(!selected || !self.ready() || self.position().is_none()),
                    0,
                );
            }
            5 | 6 | 13 => {
                if !selected || !self.ready() {
                    self.finish(1, 0);
                } else if op & 31 != 6 && self.protected {
                    self.finish(2, 0);
                } else if op & 31 == 13 {
                    if c != 2
                        || head == 0
                        || geometry(self.image.len()).is_none_or(|g| head > g.sectors)
                    {
                        self.finish(4, 0);
                    } else {
                        self.phase = Phase::Format;
                        self.count = head;
                        self.delay = 1;
                    }
                } else if c != self.cylinder {
                    self.finish(4, 16);
                } else if self.position().is_none() {
                    self.finish(4, 0);
                } else {
                    self.phase = if op & 31 == 6 {
                        Phase::Read
                    } else {
                        Phase::Write
                    };
                    self.delay = 1;
                }
            }
            _ => self.result(&[0x80]),
        }
    }
    fn advance(&mut self) {
        self.delay = 1;
        self.offset += 1;
        if self.offset < 512 {
            return;
        }
        self.offset = 0;
        if self.command[4] >= self.command[6] {
            if self.command[0] & 0x80 != 0 && self.command[3] == 0 {
                self.command[3] = 1;
                self.command[1] |= 4;
                self.command[4] = 1;
            } else {
                self.finish(0x80, 0);
                return;
            }
        } else {
            self.command[4] += 1;
        }
        if self.position().is_none() {
            self.finish(4, 0);
        }
    }
    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_sized_bytes(&self.image);
        for b in [
            self.inserted,
            self.changed,
            self.protected,
            self.dirty,
            self.irq,
        ] {
            w.write_bool(b);
        }
        w.write_bytes(&[
            self.dor,
            self.rate,
            self.config,
            self.cylinder,
            self.sense,
            self.poll,
            self.phase as u8,
            self.len,
            self.index,
            self.count,
        ]);
        w.write_bytes(&self.command);
        w.write_bytes(&self.buffer);
        w.write_u16(self.offset);
        w.write_u16(self.delay);
    }
    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        let image = r.read_sized_bytes()?;
        let bad = || EmuError::corrupt_state("Invalid floppy drive state.");
        if !image.is_empty() && geometry(image.len()).is_none() {
            return Err(bad());
        }
        self.image = image.to_vec();
        self.inserted = r.read_bool()?;
        self.changed = r.read_bool()?;
        self.protected = r.read_bool()?;
        self.dirty = r.read_bool()?;
        self.irq = r.read_bool()?;
        self.dor = r.read_u8()?;
        self.rate = r.read_u8()?;
        self.config = r.read_u8()?;
        self.cylinder = r.read_u8()?;
        self.sense = r.read_u8()?;
        self.poll = r.read_u8()?;
        self.phase = match r.read_u8()? {
            0 => Phase::Command,
            1 => Phase::Read,
            2 => Phase::Write,
            3 => Phase::Format,
            4 => Phase::Result,
            _ => return Err(bad()),
        };
        self.len = r.read_u8()?;
        self.index = r.read_u8()?;
        self.count = r.read_u8()?;
        r.read_into(&mut self.command)?;
        r.read_into(&mut self.buffer)?;
        self.offset = r.read_u16()?;
        self.delay = r.read_u16()?;
        let valid = match self.phase {
            Phase::Command => self.len < self.command_size() && self.offset == 0,
            Phase::Read | Phase::Write => {
                self.inserted
                    && self.len == 9
                    && self.command[0] & 31 == if self.phase == Phase::Read { 6 } else { 5 }
                    && (self.phase == Phase::Read || !self.protected)
                    && self.offset < 512
                    && self.position().is_some()
            }
            Phase::Format => {
                self.inserted
                    && !self.protected
                    && self.len == 6
                    && self.command[0] & 31 == 13
                    && self.offset < 4
                    && geometry(self.image.len())
                        .is_some_and(|g| (1..=g.sectors).contains(&self.count))
            }
            Phase::Result => self.index < self.count && self.count <= 7,
        };
        if !valid
            || (self.inserted && self.image.is_empty())
            || self.rate > 3
            || self.poll > 4
            || self.delay > 1
        {
            return Err(bad());
        }
        Ok(())
    }
}
