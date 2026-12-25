//! VT369 parallel controller. D2 clocks two input nibbles on D4..7.
//! Replies use D1 as the handshake and D3 as the serial data line.
use crate::error::{EmuError, EmuResult};
use crate::mappers::CpuBusCtx;
use crate::savestate::{StateReader, StateWriter};

#[derive(Default)]
pub(super) struct Parallel {
    clock: bool,
    ack: bool,
    high: u8,
    command: u8,
    address: u8,
    reply: [u8; 4],
    remaining: u8,
    delay: u8,
    bits: u8,
    input_reply: bool,
}

impl Parallel {
    pub fn input(&self) -> u8 {
        let data = self.bits != 0 && self.reply[0] & 0x80 != 0;
        0xf5 | (u8::from(self.ack) << 1) | (u8::from(data) << 3)
    }

    pub fn is_input_poll(&self) -> bool {
        self.input_reply && self.bits != 0
    }

    pub fn tick(&mut self) {
        if self.delay != 0 {
            self.delay -= 1;
            if self.delay == 0 {
                self.bits = 8;
                self.ack = true;
            }
        }
    }

    pub fn drive(&mut self, pins: u8, storage: &mut [u8], ctx: &CpuBusCtx) {
        let clock = pins & 4 != 0;
        if clock == self.clock {
            return;
        }
        self.clock = clock;
        if self.bits != 0 {
            self.ack = !self.ack;
            self.reply[0] <<= 1;
            self.bits -= 1;
            if self.bits == 0 {
                self.remaining -= 1;
                if self.remaining != 0 {
                    self.reply.rotate_left(1);
                    self.delay = 10;
                } else {
                    self.input_reply = false;
                }
            }
            return;
        }

        self.ack = clock;
        if clock {
            self.high = pins & 0xf0;
            return;
        }
        let byte = self.high | (pins >> 4);
        match std::mem::take(&mut self.command) {
            0 => match byte {
                0 => {
                    let [x, y, button] = ctx.vt_mouse;
                    self.input_reply = true;
                    self.respond(&[ctx.pad1.reverse_bits(), button, !y, x]);
                }
                2 | 0x0a | 0x0b | 0x0d | 0x55 => self.command = byte,
                _ => {}
            },
            0x55 if byte == 0xaa => *self = Self::default(),
            2 => {
                self.input_reply = false;
                self.respond(&[(!byte).wrapping_add(0xb0)]);
            }
            0x0a => {
                self.address = byte;
                self.command = 0x80 | 0x0a;
            }
            0x8a => storage[usize::from(self.address)] = byte,
            0x0b => {
                self.input_reply = false;
                self.respond(&[storage[usize::from(byte)]]);
            }
            // $0D consumes a parameter without replying.
            _ => {}
        }
    }

    fn respond(&mut self, bytes: &[u8]) {
        self.reply[..bytes.len()].copy_from_slice(bytes);
        self.remaining = bytes.len() as u8;
        self.delay = 50;
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.write_bool(self.clock);
        w.write_bool(self.ack);
        w.write_bytes(&[self.high, self.command, self.address]);
        w.write_bytes(&self.reply);
        w.write_bytes(&[self.remaining, self.delay, self.bits]);
        w.write_bool(self.input_reply);
    }

    pub fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.clock = r.read_bool()?;
        self.ack = r.read_bool()?;
        self.high = r.read_u8()?;
        self.command = r.read_u8()?;
        self.address = r.read_u8()?;
        r.read_into(&mut self.reply)?;
        self.remaining = r.read_u8()?;
        self.delay = r.read_u8()?;
        self.bits = r.read_u8()?;
        self.input_reply = r.read_bool()?;
        if self.bits > 8
            || self.remaining > 4
            || (self.delay != 0 || self.bits != 0) && self.remaining == 0
        {
            return Err(EmuError::corrupt_state("Invalid VT369 parallel transfer."));
        }
        Ok(())
    }
}
