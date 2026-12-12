//! Standard-port serial reports on D0.

use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

#[derive(Clone, Debug, Default)]
pub(super) struct SnesController {
    pub(super) kind: PadKind,
    extra: u8,
    shift: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum PadKind {
    #[default]
    Snes,
    VirtualBoy,
    Sudoku1,
    Sudoku2,
    Casino,
    Disconnected,
}

impl SnesController {
    pub(super) fn set_extra(&mut self, buttons: u8) {
        self.extra = buttons
            & match self.kind {
                PadKind::VirtualBoy => 63,
                PadKind::Snes => 15,
                _ => 0,
            };
    }

    pub(super) fn latch(&mut self, pad: u8) {
        let extra = u16::from(self.extra);
        let pad = u16::from(pad);
        self.shift = match self.kind {
            PadKind::Snes => pad | (extra << 8),
            // Right D-pad Down/Left, Select, Start, left D-pad, right
            // Right/Up, L, R, B, A, signature and normal battery voltage.
            PadKind::VirtualBoy => {
                (extra >> 4)
                    | (pad & 0xfc)
                    | ((extra & 15) << 8)
                    | ((pad & 2) << 11)
                    | ((pad & 1) << 13)
                    | 0x4000
            }
            // The keypad is split between two parallel eight-bit shift registers.
            PadKind::Sudoku1 => {
                0xff00
                    | ((pad & 16) >> 4)
                    | ((pad & 64) >> 5)
                    | ((pad & 128) >> 5)
                    | ((pad & 32) >> 2)
                    | ((pad & 2) << 3)
                    | ((pad & 1) << 5)
                    | ((pad & 4) << 4)
                    | ((pad & 8) << 4)
            }
            PadKind::Sudoku2 => {
                0xff00
                    | (pad & 3)
                    | ((pad & 4) << 1)
                    | ((pad & 8) << 4)
                    | ((pad & 16) << 1)
                    | ((pad & 32) >> 3)
                    | (pad & 64)
                    | ((pad & 128) >> 3)
            }
            PadKind::Casino => pad & 0xfb,
            PadKind::Disconnected => 0,
        };
    }

    pub(super) fn read(&mut self, strobe: bool, pad: u8) -> u8 {
        let zero_fill = matches!(self.kind, PadKind::Casino | PadKind::Disconnected);
        if strobe && !zero_fill {
            self.latch(pad);
            return self.shift as u8 & 1;
        }
        let bit = self.shift as u8 & 1;
        self.shift = (self.shift >> 1) | if zero_fill { 0 } else { 0x8000 };
        bit
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        // Preserve the original SNES payload byte for legacy states.
        let tag = match self.kind {
            PadKind::VirtualBoy => 0x80,
            kind => (kind as u8) << 4,
        };
        w.write_u8(tag | self.extra);
        w.write_u16(self.shift);
    }

    pub(super) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let (kind, extra) = match r.read_u8()? {
            byte @ 0..=15 => (PadKind::Snes, byte),
            byte @ 0x80..=0xbf => (PadKind::VirtualBoy, byte & 63),
            0x20 => (PadKind::Sudoku1, 0),
            0x30 => (PadKind::Sudoku2, 0),
            0x40 => (PadKind::Casino, 0),
            0x50 => (PadKind::Disconnected, 0),
            _ => {
                return Err(EmuError::corrupt_state(
                    "Invalid serial controller buttons.",
                ))
            }
        };
        Ok(Self {
            kind,
            extra,
            shift: r.read_u16()?,
        })
    }
}
