//! RC666 multiplier, divider, random byte and signed screen clipping ports.

use crate::{error::EmuResult, StateReader, StateWriter};

pub(super) struct Math {
    operands: [u8; 2],
    signed: bool,
    accumulator: u16,
    numerator: [u8; 2],
    quotient: u16,
    remainder: u8,
    reversed: u8,
    lfsr: u16,
    camera: [u8; 2],
    object: [u8; 2],
}

impl Default for Math {
    fn default() -> Self {
        Self {
            operands: [0; 2],
            signed: false,
            accumulator: 0,
            numerator: [0; 2],
            quotient: 0,
            remainder: 0,
            reversed: 0,
            lfsr: 0xace1,
            camera: [0; 2],
            object: [0; 2],
        }
    }
}

impl Math {
    fn product(&self) -> u16 {
        let [a, b] = self.operands;
        if self.signed {
            (i16::from(a as i8) * i16::from(b as i8)) as u16
        } else {
            u16::from(a) * u16::from(b)
        }
    }

    pub(super) fn advance_random(&mut self) {
        let x = self.lfsr;
        let next = (x >> 8) ^ (x >> 6) ^ (x >> 5) ^ (x >> 3);
        self.lfsr = (x << 8) | (next & 0xff);
    }

    pub(super) fn peek(&self, addr: u16) -> u8 {
        let index = usize::from(addr & 1);
        let delta = u16::from_le_bytes(self.object).wrapping_sub(u16::from_le_bytes(self.camera));
        match addr {
            0x4164..=0x4165 => self.accumulator.to_le_bytes()[index],
            0x4166..=0x4167 => self.product().to_le_bytes()[index],
            0x4168..=0x4169 => self.quotient.to_le_bytes()[index],
            0x416a => self.remainder,
            0x416b => self.reversed,
            0x416c => self.lfsr as u8,
            0x416d => (delta >> 8) as u8,
            0x416e => delta as u8,
            _ => {
                let hi = (delta >> 8) as u8;
                (if hi == 0 { 0x10 } else { 0x80 })
                    | ((hi & 0x80) >> 1)
                    | (u8::from(delta >= 240) << 5)
                    | (hi & 0x0f)
            }
        }
    }

    pub(super) fn write(&mut self, addr: u16, value: u8) {
        let index = usize::from(addr & 1);
        match addr {
            0x4164..=0x4165 => self.operands[index] = value,
            0x4166 => {
                self.signed = value & 1 != 0;
                if value & 4 != 0 {
                    self.accumulator = 0;
                } else if value & 2 != 0 {
                    self.accumulator = self.accumulator.wrapping_add(self.product());
                }
            }
            0x4168..=0x4169 => self.numerator[index] = value,
            0x416a => {
                let n = u16::from_le_bytes(self.numerator);
                let d = u16::from(value);
                self.quotient = n.checked_div(d).unwrap_or(0xffff);
                self.remainder = n.checked_rem(d).unwrap_or(0) as u8;
            }
            0x416b => self.reversed = value.reverse_bits(),
            0x416c..=0x416d => self.camera[index] = value,
            0x416e..=0x416f => self.object[index] = value,
            _ => {}
        }
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.operands);
        w.write_bool(self.signed);
        w.write_u16(self.accumulator);
        w.write_bytes(&self.numerator);
        w.write_u16(self.quotient);
        w.write_u8(self.remainder);
        w.write_u8(self.reversed);
        w.write_u16(self.lfsr);
        w.write_bytes(&self.camera);
        w.write_bytes(&self.object);
    }

    pub(super) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.operands)?;
        self.signed = r.read_bool()?;
        self.accumulator = r.read_u16()?;
        r.read_into(&mut self.numerator)?;
        self.quotient = r.read_u16()?;
        self.remainder = r.read_u8()?;
        self.reversed = r.read_u8()?;
        self.lfsr = r.read_u16()?;
        r.read_into(&mut self.camera)?;
        r.read_into(&mut self.object)
    }
}
