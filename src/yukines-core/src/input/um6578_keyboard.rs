//! UM6578 AT keyboard port. The keyboard buffers scan codes, but the CPU
//! sees just one receive latch. The next completed byte replaces its value.
use super::{Key, KeyboardState};
use crate::error::{EmuError, EmuResult};
use crate::machine::Machine;
use crate::savestate::{StateReader, StateWriter};
use std::collections::VecDeque;

use Key::*;

// Scan code set 2. Bit 8 denotes the E0 prefix. Modifiers precede the
// character keys so a chord sampled in one host frame arrives in order.
#[rustfmt::skip]
const CODES: &[(Key, u16)] = &[
    (LeftCtrl, 0x14), (RightCtrl, 0x114), (LeftShift, 0x12), (RightShift, 0x59),
    (LeftAlt, 0x11), (RightAlt, 0x111), (CapsLock, 0x58), (NumLock, 0x77), (Pause, 0),
    (A, 0x1c), (B, 0x32), (C, 0x21), (D, 0x23), (E, 0x24), (F, 0x2b), (G, 0x34),
    (H, 0x33), (I, 0x43), (J, 0x3b), (K, 0x42), (L, 0x4b), (M, 0x3a), (N, 0x31),
    (O, 0x44), (P, 0x4d), (Q, 0x15), (R, 0x2d), (S, 0x1b), (T, 0x2c), (U, 0x3c),
    (V, 0x2a), (W, 0x1d), (X, 0x22), (Y, 0x35), (Z, 0x1a),
    (Num0, 0x45), (Num1, 0x16), (Num2, 0x1e), (Num3, 0x26), (Num4, 0x25),
    (Num5, 0x2e), (Num6, 0x36), (Num7, 0x3d), (Num8, 0x3e), (Num9, 0x46),
    (F1, 0x05), (F2, 0x06), (F3, 0x04), (F4, 0x0c), (F5, 0x03), (F6, 0x0b),
    (F7, 0x83), (F8, 0x0a), (F9, 0x01), (F10, 0x09), (F11, 0x78), (F12, 0x07),
    (Numpad0, 0x70), (Numpad1, 0x69), (Numpad2, 0x72), (Numpad3, 0x7a), (Numpad4, 0x6b),
    (Numpad5, 0x73), (Numpad6, 0x74), (Numpad7, 0x6c), (Numpad8, 0x75), (Numpad9, 0x7d),
    (NumpadEnter, 0x15a), (NumpadDot, 0x71), (NumpadPlus, 0x79), (NumpadMultiply, 0x7c),
    (NumpadDivide, 0x14a), (NumpadMinus, 0x7b), (Enter, 0x5a), (Space, 0x29),
    (Delete, 0x171), (Insert, 0x170), (Esc, 0x76), (Backspace, 0x66), (Tab, 0x0d),
    (RightBracket, 0x5b), (LeftBracket, 0x54), (Up, 0x175), (Down, 0x172),
    (Left, 0x16b), (Right, 0x174), (Home, 0x16c), (End, 0x169), (PageUp, 0x17d), (PageDown, 0x17a),
    (Dot, 0x49), (Comma, 0x41), (Semicolon, 0x4c), (Underscore, 0x61), (Slash, 0x4a),
    (Minus, 0x4e), (Apostrophe, 0x52), (Backslash, 0x5d), (Equal, 0x55), (Grave, 0x0e), (Kana, 0x13),
];
const CLOCK: u8 = 0x80;
const TX_IRQ: u8 = 4;
const TX: u8 = 1;
const LIMIT: usize = 32;
const NO_KEY: u8 = 0xff;
const PAUSE: &[u8] = &[0xe1, 0x14, 0x77, 0xe1, 0xf0, 0x14, 0xf0, 0x77];

#[derive(Debug, Clone)]
pub(crate) struct AtKeyboard {
    held: u128,
    queue: VecDeque<u8>,
    pub(crate) control: u8,
    pub(crate) output: u8,
    pub(crate) input: u8,
    pub(crate) irq: bool,
    last: u8,
    argument: u8,
    scanning: bool,
    typematic: u8,
    repeat: u8,
    repeat_ticks: u32,
    ticks: u16,
    sending: bool,
}

impl Default for AtKeyboard {
    fn default() -> Self {
        Self {
            held: 0,
            queue: VecDeque::new(),
            control: CLOCK,
            output: 0,
            input: 0xff,
            irq: false,
            last: 0xfe,
            argument: 0,
            scanning: true,
            typematic: 0x2b,
            repeat: NO_KEY,
            repeat_ticks: 0,
            ticks: 0,
            sending: false,
        }
    }
}

impl AtKeyboard {
    fn enqueue(&mut self, i: usize, down: bool) {
        let (key, code) = CODES[i];
        // Reserve space for command replies. Never split a prefix sequence.
        let required = if key == Pause {
            PAUSE.len()
        } else {
            1 + usize::from(code > 255) + usize::from(!down)
        };
        if self.queue.len() + required + 3 > LIMIT {
            return;
        }
        if key == Pause {
            if down {
                self.queue.extend(PAUSE);
            }
            return;
        }
        if code > 255 {
            self.queue.push_back(0xe0);
        }
        if !down {
            self.queue.push_back(0xf0);
        }
        self.queue.push_back(code as u8);
    }

    pub(super) fn update(&mut self, keys: KeyboardState) {
        if !self.scanning {
            return;
        }
        let mut held = 0;
        for (i, &(key, _)) in CODES.iter().enumerate() {
            let pressed = match key {
                LeftCtrl => {
                    keys.contains(key) || (keys.contains(Ctrl) && !keys.contains(RightCtrl))
                }
                LeftAlt => keys.contains(key) || (keys.contains(Alt) && !keys.contains(RightAlt)),
                LeftShift => {
                    keys.contains(key) || (keys.contains(Shift) && !keys.contains(RightShift))
                }
                _ => keys.contains(key),
            };
            if pressed {
                held |= 1u128 << i;
            }
        }
        let mut released = self.held & !held;
        while released != 0 {
            let i = 127 - released.leading_zeros() as usize;
            released &= !(1 << i);
            self.enqueue(i, false);
            if self.repeat == i as u8 {
                self.repeat = NO_KEY;
            }
        }
        let mut pressed = held & !self.held;
        while pressed != 0 {
            let i = pressed.trailing_zeros() as usize;
            pressed &= pressed - 1;
            self.enqueue(i, true);
            if !matches!(
                CODES[i].0,
                LeftCtrl
                    | RightCtrl
                    | LeftShift
                    | RightShift
                    | LeftAlt
                    | RightAlt
                    | CapsLock
                    | NumLock
                    | Pause
            ) {
                self.repeat = i as u8;
                self.repeat_ticks = 0;
            }
        }
        self.held = held;
    }

    pub(crate) fn set_control(&mut self, v: u8) {
        let was = self.control;
        self.control = v & (CLOCK | TX_IRQ | TX);
        if self.control & (CLOCK | TX) != was & (CLOCK | TX) {
            self.ticks = 0;
            self.sending = (self.control & (CLOCK | TX)) == (CLOCK | TX) && was & CLOCK == 0;
        }
    }

    fn reply(&mut self, bytes: &[u8]) {
        if self.queue.len() + bytes.len() <= LIMIT {
            for &byte in bytes.iter().rev() {
                self.queue.push_front(byte);
            }
        }
    }

    fn command(&mut self) {
        let v = self.output;
        match std::mem::take(&mut self.argument) {
            0xed => self.reply(&[0xfa]), // LEDs are local to the keyboard.
            0xf3 => {
                self.typematic = v & 127;
                self.reply(&[0xfa]);
            }
            0xf0 => match v {
                0 => self.reply(&[0xfa, 2]),
                2 => self.reply(&[0xfa]),
                _ => self.reply(&[0xfe]),
            },
            _ => match v {
                0xee => self.reply(&[0xee]),
                0xf2 => self.reply(&[0xfa, 0xab, 0x83]),
                0xfe => self.reply(&[self.last]),
                0xed | 0xf0 | 0xf3 => {
                    self.argument = v;
                    self.reply(&[0xfa]);
                }
                0xf4 => {
                    self.scanning = true;
                    self.reply(&[0xfa]);
                }
                0xf5 | 0xf6 | 0xff => {
                    self.queue.clear();
                    self.held = 0;
                    self.repeat = NO_KEY;
                    self.typematic = 0x2b;
                    self.scanning = v != 0xf5;
                    self.reply(if v == 0xff { &[0xfa, 0xaa] } else { &[0xfa] });
                }
                _ => self.reply(&[0xfe]),
            },
        }
    }

    /// One CPU M2. A byte takes 11 bits at a nominal 12.5 kHz.
    /// Return a single interrupt event on receive or enabled TX completion.
    pub(crate) fn tick(&mut self, machine: Machine) -> bool {
        if self.repeat != NO_KEY {
            if self.repeat_ticks == 0 {
                self.repeat_ticks =
                    (machine.cpu_rate() * f64::from(1 + (self.typematic >> 5)) / 4.0) as u32;
            }
            self.repeat_ticks -= 1;
            if self.repeat_ticks == 0 {
                self.enqueue(self.repeat as usize, true);
                let units = (8 + (self.typematic & 7)) << (self.typematic >> 3 & 3);
                self.repeat_ticks = (machine.cpu_rate() * f64::from(units) / 240.0) as u32;
            }
        }
        if self.control & CLOCK == 0
            || !self.sending && (self.control & TX != 0 || self.queue.is_empty())
        {
            return false;
        }
        if self.ticks == 0 {
            self.ticks = (machine.cpu_rate() * 11.0 / 12500.0).round() as u16;
        }
        self.ticks -= 1;
        if self.ticks != 0 {
            return false;
        }
        if self.sending {
            self.sending = false;
            self.command();
            return self.control & TX_IRQ != 0;
        }
        self.input = self.queue.pop_front().unwrap();
        self.last = self.input;
        true
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(b"ATKB");
        w.write_bytes(&self.held.to_le_bytes());
        w.write_bytes(&[
            self.control,
            self.output,
            self.input,
            self.last,
            self.argument,
            self.typematic,
            self.repeat,
        ]);
        w.write_bool(self.irq);
        w.write_bool(self.scanning);
        w.write_bool(self.sending);
        w.write_u16(self.ticks);
        w.write_u32(self.repeat_ticks);
        w.write_u8(self.queue.len() as u8);
        for &v in &self.queue {
            w.write_u8(v);
        }
    }

    pub(crate) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let mut k = Self {
            held: u128::from_le_bytes(r.read_bytes(16)?.try_into().unwrap()),
            control: r.read_u8()?,
            output: r.read_u8()?,
            input: r.read_u8()?,
            last: r.read_u8()?,
            argument: r.read_u8()?,
            typematic: r.read_u8()?,
            repeat: r.read_u8()?,
            irq: r.read_bool()?,
            scanning: r.read_bool()?,
            sending: r.read_bool()?,
            ticks: r.read_u16()?,
            repeat_ticks: r.read_u32()?,
            queue: VecDeque::new(),
        };
        let n = usize::from(r.read_u8()?);
        if n > LIMIT
            || k.held >> CODES.len() != 0
            || k.control & !(CLOCK | TX | TX_IRQ) != 0
            || k.typematic > 127
            || !matches!(k.argument, 0 | 0xed | 0xf0 | 0xf3)
            || k.repeat != NO_KEY
                && (k.repeat as usize >= CODES.len() || k.held & (1 << k.repeat) == 0)
            || k.sending && (k.control & (CLOCK | TX)) != (CLOCK | TX)
        {
            return Err(EmuError::corrupt_state("Invalid UM6578 keyboard state."));
        }
        k.queue.extend(r.read_bytes(n)?);
        Ok(k)
    }
}
