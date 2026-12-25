//! Three hardware lanes run at 28 internal clocks per M2. Each CPU PLAY
//! request fetches one tick, then register writes appear on M2 edges.
use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};
use std::collections::VecDeque;

const WINDOW: usize = 0x3c_0000;
const CAPACITY: usize = 1024;
const CLOCKS_PER_M2: i32 = 28;
const CLOCK_LIMIT: i32 = 65_535;
const MAX_DURATION: u16 = (CLOCK_LIMIT / CLOCKS_PER_M2 + 1) as u16;

#[derive(Default)]
struct Lane {
    pc: usize,
    link: usize,
    left: u8,
    delay: u8,
}

struct Event {
    due: u16,
    addr: u16,
    value: u8,
}

#[derive(Default)]
pub(super) struct Sequencer {
    lanes: [Lane; 3],
    pending: VecDeque<Event>,
    elapsed: u16,
    duration: u16,
    shadow: [u8; 10],
    written: u16,
    started: bool,
    dirty: bool,
    fault: bool,
}

fn shadow_index(addr: u16) -> Option<usize> {
    match addr {
        0x41a0..=0x41a8 => Some(usize::from(addr - 0x41a0)),
        0x4080 => Some(9),
        _ => None,
    }
}

fn port(addr: u16) -> bool {
    matches!(addr, 0x4040..=0x408a | 0x41a0..=0x41ec)
}

impl Sequencer {
    pub(super) fn status(&self) -> u8 {
        if self.fault {
            0x40
        } else if self.duration != 0 {
            0x80
        } else {
            0
        }
    }

    pub(super) fn cpu_write(&mut self, addr: u16) {
        if self.started && shadow_index(addr).is_some() {
            self.dirty = true;
        }
    }

    pub(super) fn play(&mut self, prg: &[u8], bank: u8) {
        if self.status() != 0 {
            return;
        }
        let Some(rom) = prg.get(0x40_0000..0x40_0000 + WINDOW) else {
            return;
        };
        self.elapsed = 0;
        if self.decode(rom, bank).is_none() {
            self.fault = true;
            self.pending.clear();
        }
    }

    fn decode(&mut self, rom: &[u8], bank: u8) -> Option<()> {
        let mut decoder = Decoder {
            rom,
            unit: self,
            clock: -1,
            pc: 0,
        };
        if decoder.unit.dirty {
            // CPU effects can temporarily borrow the pulse, saw and envelope registers.
            for i in 0..10 {
                if decoder.unit.written & (1 << i) != 0 {
                    let addr = if i == 9 { 0x4080 } else { 0x41a0 + i as u16 };
                    decoder.emit(addr, decoder.unit.shadow[i])?;
                } else {
                    decoder.clock += 1;
                }
            }
            decoder.unit.dirty = false;
        }
        for lane in 0..3 {
            decoder.lane(lane, bank)?;
        }
        if decoder.clock >= CLOCK_LIMIT {
            return None;
        }
        decoder.unit.started = true;
        decoder.unit.duration = ((decoder.clock + 1) / CLOCKS_PER_M2 + 1) as u16;
        Some(())
    }

    pub(super) fn tick(&mut self) -> Option<(u16, u8)> {
        if self.duration == 0 {
            return None;
        }
        self.elapsed += 1;
        if self.elapsed >= self.duration {
            self.duration = 0;
            self.elapsed = 0;
            return None;
        }
        if self.pending.front()?.due == self.elapsed {
            self.pending.pop_front().map(|e| (e.addr, e.value))
        } else {
            None
        }
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        for lane in &self.lanes {
            w.write_u32(lane.pc as u32);
            w.write_u32(lane.link as u32);
            w.write_u8(lane.left);
            w.write_u8(lane.delay);
        }
        w.write_u16(self.elapsed);
        w.write_u16(self.duration);
        w.write_bytes(&self.shadow);
        w.write_u16(self.written);
        w.write_bool(self.started);
        w.write_bool(self.dirty);
        w.write_bool(self.fault);
        w.write_u16(self.pending.len() as u16);
        for e in &self.pending {
            w.write_u16(e.due);
            w.write_u16(e.addr);
            w.write_u8(e.value);
        }
    }

    pub(super) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        for lane in &mut self.lanes {
            lane.pc = r.read_u32()? as usize;
            lane.link = r.read_u32()? as usize;
            lane.left = r.read_u8()?;
            lane.delay = r.read_u8()?;
            if lane.pc >= WINDOW || lane.link >= WINDOW {
                return Err(EmuError::corrupt_state("Invalid sequencer address"));
            }
        }
        self.elapsed = r.read_u16()?;
        self.duration = r.read_u16()?;
        r.read_into(&mut self.shadow)?;
        self.written = r.read_u16()?;
        self.started = r.read_bool()?;
        self.dirty = r.read_bool()?;
        self.fault = r.read_bool()?;
        let count = usize::from(r.read_u16()?);
        if count > CAPACITY || self.elapsed >= self.duration.max(1) || self.duration > MAX_DURATION
        {
            return Err(EmuError::corrupt_state("Invalid sequencer tick"));
        }
        self.pending.clear();
        let mut last = self.elapsed;
        for _ in 0..count {
            let due = r.read_u16()?;
            let addr = r.read_u16()?;
            if due <= last || due >= self.duration || !port(addr) {
                return Err(EmuError::corrupt_state("Invalid sequencer write"));
            }
            self.pending.push_back(Event {
                due,
                addr,
                value: r.read_u8()?,
            });
            last = due;
        }
        Ok(())
    }
}

struct Decoder<'a> {
    rom: &'a [u8],
    unit: &'a mut Sequencer,
    clock: i32,
    pc: usize,
}

impl Decoder<'_> {
    fn fetch(&mut self) -> Option<u8> {
        let value = *self.rom.get(self.pc)?;
        self.clock += 21;
        self.pc = (self.pc & !0x3fff) | ((self.pc + 1) & 0x3fff);
        Some(value)
    }

    fn emit(&mut self, addr: u16, value: u8) -> Option<()> {
        if !port(addr) || self.unit.pending.len() >= CAPACITY {
            return None;
        }
        let due = (self.clock + 2) / CLOCKS_PER_M2 + 1;
        self.clock = due * CLOCKS_PER_M2 - 1;
        self.unit.pending.push_back(Event {
            due: due as u16,
            addr,
            value,
        });
        if let Some(i) = shadow_index(addr) {
            self.unit.shadow[i] = value;
            self.unit.written |= 1 << i;
        }
        Some(())
    }

    fn pointer(&self, base: usize, stride: usize) -> Option<usize> {
        let low = *self.rom.get(base)?;
        let high = *self.rom.get(base + stride)?;
        let bank = *self.rom.get(base + stride * 2)?;
        Some(usize::from(low) | (usize::from(high & 63) << 8) | (usize::from(bank) << 14))
    }

    fn branch(&mut self, lane: usize, op: u8) -> Option<()> {
        let (target, length) = if op == 0x7b {
            let id = usize::from(self.fetch()?);
            let p = (self.pc & !0x3fff) + 0x580 + id;
            self.clock += 85;
            (self.pointer(p, 48)?, *self.rom.get(p + 144)?)
        } else {
            let lo = usize::from(self.fetch()?);
            let hi = usize::from(self.fetch()? & 63);
            let bank = if matches!(op, 0x7d | 0x7f | 0xe0..=0xff) {
                usize::from(self.fetch()?)
            } else {
                self.pc >> 14
            };
            let next = lo | hi << 8 | bank << 14;
            if op == 0x7f {
                self.pc = next;
                self.clock += 1;
                return Some(());
            }
            let length = if op >= 0xc0 { op & 31 } else { self.fetch()? };
            self.clock += 2;
            (next, length)
        };
        let track = &mut self.unit.lanes[lane];
        track.link = self.pc;
        track.left = length.wrapping_add(1);
        self.pc = target;
        Some(())
    }

    fn lane(&mut self, lane: usize, bank: u8) -> Option<()> {
        if !self.unit.started {
            self.pc = self.pointer((usize::from(bank) << 14) + 0x15 - lane, 8)?;
            self.clock += 63;
        } else if self.unit.lanes[lane].delay != 0 {
            self.unit.lanes[lane].delay -= 1;
            self.clock += 2;
            return Some(());
        } else {
            self.pc = self.unit.lanes[lane].pc;
        }
        loop {
            if self.clock >= CLOCK_LIMIT {
                return None;
            }
            self.clock += 1;
            let op = self.fetch()?;
            match op {
                0x40..=0x7a => {
                    self.unit.lanes[lane].delay = op - 0x40;
                    self.clock += 1;
                    break;
                }
                0x7b..=0x7d | 0x7f | 0xc0..=0xff => self.branch(lane, op)?,
                _ => {
                    self.transfer(lane as u16, op & 127)?;
                    if op & 128 != 0 {
                        self.clock += 1;
                        break;
                    }
                }
            }
        }
        let track = &mut self.unit.lanes[lane];
        track.pc = if track.left == 1 { track.link } else { self.pc };
        track.left = track.left.saturating_sub(1);
        self.clock += 2;
        Some(())
    }

    fn transfer(&mut self, lane: u16, cmd: u8) -> Option<()> {
        let mut addr = match cmd {
            0..=7 => 0x41a6 - 3 * lane + u16::from(cmd),
            8 | 0x0a..=0x1a | 0x2f..=0x33 => {
                let reg = match cmd {
                    8 => self.fetch()?,
                    0x1a => self.fetch()? | 128,
                    0x2f..=0x33 => [0x5f, 0x57, 0x4f, 0x47, 0x58][usize::from(cmd - 0x2f)],
                    _ => 0x78 - ((cmd - 10) / 4) * 8 + [0, 2, 4, 7][usize::from((cmd - 10) & 3)],
                };
                self.emit(0x41b0, reg)?;
                0x41b1
            }
            9 | 0x1b => 0x4040 + u16::from(self.fetch()?),
            0x1c => 0x4080,
            0x1d..=0x25 => 0x4065 + u16::from(cmd),
            0x26..=0x29 => {
                self.clock += 1;
                for reg in [0x79, 0x7b, 0x7d] {
                    self.emit(0x41b0, reg - (cmd - 0x26) * 8)?;
                    self.emit(0x41b1, 0)?;
                }
                return Some(());
            }
            0x2a | 0x34..=0x39 => {
                let reg = if cmd == 0x2a {
                    self.fetch()?
                } else {
                    [0, 2, 4, 8, 9, 10][usize::from(cmd - 0x34)]
                };
                self.emit(0x41b3, reg)?;
                0x41b4
            }
            0x2b => 0x41b8 + u16::from(self.fetch()?),
            0x3a..=0x3f => 0x41b8 + [0, 2, 3, 4, 6, 7][usize::from(cmd - 0x3a)],
            _ => return None,
        };
        if cmd == 0x1b {
            self.clock += 1;
        }
        let count = if matches!(cmd, 0x1a | 0x1b) {
            self.fetch()?.max(1)
        } else {
            1
        };
        for _ in 0..count {
            let value = self.fetch()?;
            self.emit(addr, value)?;
            if cmd == 0x1b && addr != 0x4088 {
                addr -= 1;
            }
            self.clock += 1;
        }
        self.clock -= 1;
        Some(())
    }
}
