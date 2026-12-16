//! Remote-mode PS/2 adapter on controller port 2. OUT0 drives DATA and
//! OUT2 selects CLOCK or inverted DATA on D0. D1..D4 remain keyboard inputs.
//! The BBK adapter inverts both outputs relative to the Subor adapter.

use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

// Roughly 12.7 kHz on the Dendy clock. Clocking must continue while the
// CPU does other work, including between two reads of the same line.
const HALF_BIT: u8 = 70;
const STOP: u16 = 1 << 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Phase {
    Idle,
    Receive,
    Acknowledge,
    Gap,
    Send,
}

pub(super) enum Event {
    Command(u8),
    Delivered(i32, i32),
}

#[derive(Clone, Debug)]
pub(super) struct Ps2Port {
    phase: Phase,
    ticks: u8,
    clock: bool,
    host_data: bool,
    select_data: bool,
    bit: u8,
    frame: u16,
    reply: [u8; 4],
    pending: u8,
    // A second request may replace a report before any bytes are read.
    // Subtract only the motion in a fully delivered report.
    motion: [i32; 2],
}

fn frame(byte: u8) -> u16 {
    let parity = byte.count_ones() & 1 == 0;
    STOP | (u16::from(parity) << 9) | (u16::from(byte) << 1)
}

impl Ps2Port {
    pub(super) fn new() -> Self {
        Self {
            phase: Phase::Idle,
            ticks: HALF_BIT,
            clock: true,
            host_data: true,
            select_data: false,
            bit: 0,
            frame: 0,
            reply: [0; 4],
            pending: 0,
            motion: [0; 2],
        }
    }

    pub(super) fn write(&mut self, value: u8, bbk: bool) {
        self.host_data = (value & 1 != 0) ^ bbk;
        self.select_data = (value & 4 != 0) ^ bbk;
    }

    pub(super) fn read(&self) -> u8 {
        if !self.select_data {
            return u8::from(self.clock);
        }
        let device_data = match self.phase {
            Phase::Acknowledge => false,
            Phase::Send => self.frame & (1 << self.bit) != 0,
            _ => true,
        };
        u8::from(!(self.host_data && device_data))
    }

    fn receive(&mut self) {
        self.pending = 0;
        self.motion = [0; 2];
        self.bit = 0;
        self.frame = 0;
        self.phase = Phase::Receive;
    }

    pub(super) fn respond(&mut self, data: &[u8]) {
        self.pending = data.len() as u8;
        self.reply[..data.len()].copy_from_slice(data);
    }

    pub(super) fn report(&mut self, data: [u8; 4], dx: i32, dy: i32) {
        self.respond(&data);
        self.motion = [dx, dy];
    }

    /// Latch host bits on rising edges. On the return path the data is
    /// stable across the falling edge. Reads themselves never shift a bit.
    pub(super) fn tick(&mut self) -> Option<Event> {
        if self.phase == Phase::Idle {
            if self.host_data {
                return None;
            }
            self.receive();
        }
        self.ticks -= 1;
        if self.ticks != 0 {
            return None;
        }
        self.ticks = HALF_BIT;
        self.clock = !self.clock;
        if !self.clock {
            return None;
        }

        match self.phase {
            Phase::Receive => {
                self.frame |= u16::from(self.host_data) << self.bit;
                if self.bit == 0 && self.host_data {
                    self.phase = Phase::Idle;
                } else if self.bit < 10 {
                    self.bit += 1;
                } else {
                    self.phase = Phase::Acknowledge;
                    self.bit = 0;
                    let command = (self.frame >> 1) as u8;
                    if self.frame == frame(command) {
                        return Some(Event::Command(command));
                    }
                    self.respond(&[0xfe]);
                }
            }
            Phase::Gap | Phase::Send if !self.host_data => {
                // The host may cut a report short with a new request.
                self.receive();
                self.bit = 1;
            }
            Phase::Gap => {
                self.frame = frame(self.reply[0]);
                self.reply.rotate_left(1);
                self.pending -= 1;
                self.phase = Phase::Send;
            }
            Phase::Send if self.bit < 10 => self.bit += 1,
            Phase::Acknowledge | Phase::Send => {
                self.bit = 0;
                if self.pending == 0 {
                    self.phase = Phase::Idle;
                    let [dx, dy] = std::mem::take(&mut self.motion);
                    return Some(Event::Delivered(dx, dy));
                }
                self.phase = Phase::Gap;
            }
            Phase::Idle => unreachable!(),
        }
        None
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.phase as u8);
        w.write_u8(self.ticks);
        w.write_bool(self.clock);
        w.write_bool(self.host_data);
        w.write_bool(self.select_data);
        w.write_u8(self.bit);
        w.write_u16(self.frame);
        w.write_bytes(&self.reply);
        w.write_u8(self.pending);
        w.write_i32(self.motion[0]);
        w.write_i32(self.motion[1]);
    }

    pub(super) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.phase = match r.read_u8()? {
            0 => Phase::Idle,
            1 => Phase::Receive,
            2 => Phase::Acknowledge,
            3 => Phase::Gap,
            4 => Phase::Send,
            _ => return Err(EmuError::corrupt_state("Unknown PS/2 phase.")),
        };
        self.ticks = r.read_u8()?;
        self.clock = r.read_bool()?;
        self.host_data = r.read_bool()?;
        self.select_data = r.read_bool()?;
        self.bit = r.read_u8()?;
        self.frame = r.read_u16()?;
        r.read_into(&mut self.reply)?;
        self.pending = r.read_u8()?;
        self.motion = [r.read_i32()?, r.read_i32()?];
        if !(1..=HALF_BIT).contains(&self.ticks)
            || self.bit > 10
            || self.frame >= STOP * 2
            || self.pending > 4
            || self.motion.iter().any(|v| !(-255..=255).contains(v))
            || self.phase == Phase::Gap && self.pending == 0
            || self.phase == Phase::Idle && !self.clock
        {
            return Err(EmuError::corrupt_state("Invalid PS/2 transfer."));
        }
        Ok(())
    }
}
