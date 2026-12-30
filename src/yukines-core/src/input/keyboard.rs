//! Expansion keyboard matrices and their CPU-facing scan counters.

use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

/// Logical keys shared by the host and emulated keyboards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Key {
    Unmapped,
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Num0,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    Numpad0,
    Numpad1,
    Numpad2,
    Numpad3,
    Numpad4,
    Numpad5,
    Numpad6,
    Numpad7,
    Numpad8,
    Numpad9,
    NumpadEnter,
    NumpadDot,
    NumpadPlus,
    NumpadMultiply,
    NumpadDivide,
    NumpadMinus,
    NumLock,
    Enter,
    Space,
    Delete,
    Insert,
    Esc,
    Backspace,
    Tab,
    CapsLock,
    Ctrl,
    LeftCtrl,
    RightCtrl,
    Shift,
    RightShift,
    LeftShift,
    Alt,
    LeftAlt,
    RightAlt,
    RightBracket,
    LeftBracket,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Dot,
    Comma,
    Colon,
    Semicolon,
    Underscore,
    Slash,
    Minus,
    Caret,
    Apostrophe,
    Backslash,
    Equal,
    Grave,
    Yen,
    Stop,
    AtSign,
    Graph,
    Kana,
    Pause,
    LeftMeta,
    RightMeta,
    Menu,
    PrintScreen,
    ScrollLock,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyboardState(u128);

impl KeyboardState {
    /// Raw physical keys, before device-specific aliases are resolved.
    pub fn bits(self) -> u128 {
        self.0
    }

    pub fn from_bits(bits: u128) -> Self {
        Self(bits)
    }

    pub fn set(&mut self, key: Key, pressed: bool) {
        let mask = 1u128 << key as u8;
        if pressed {
            self.0 |= mask;
        } else {
            self.0 &= !mask;
        }
    }

    pub fn contains(self, key: Key) -> bool {
        let down = |key: Key| self.0 & (1u128 << key as u8) != 0;
        match key {
            Key::Unmapped => false,
            Key::Ctrl => down(key) || down(Key::LeftCtrl) || down(Key::RightCtrl),
            Key::Shift => down(key) || down(Key::LeftShift) || down(Key::RightShift),
            Key::Alt => down(key) || down(Key::LeftAlt) || down(Key::RightAlt),
            Key::AtSign => down(key) || down(Key::Grave),
            Key::Caret => down(key) || down(Key::Equal),
            Key::Colon => down(key) || down(Key::Apostrophe),
            Key::Yen => down(key) || down(Key::Backslash),
            Key::Graph => down(key) || down(Key::RightAlt) || down(Key::Menu),
            Key::Stop => down(key) || down(Key::Pause),
            _ => down(key),
        }
    }
}

use Key::*;

#[rustfmt::skip]
const FAMILY_BASIC: [[Key; 8]; 10] = [
    [F8, Enter, LeftBracket, RightBracket, Kana, RightShift, Yen, Stop],
    [F7, AtSign, Colon, Semicolon, Underscore, Slash, Minus, Caret],
    [F6, O, L, K, Dot, Comma, P, Num0],
    [F5, I, U, J, M, N, Num9, Num8],
    [F4, Y, G, H, B, V, Num7, Num6],
    [F3, T, R, D, F, C, Num5, Num4],
    [F2, W, S, A, X, Z, E, Num3],
    [F1, Esc, Q, Ctrl, LeftShift, Graph, Num1, Num2],
    [Home, Up, Right, Left, Down, Space, Delete, Insert],
    [Unmapped; 8],
];

#[rustfmt::skip]
const SUBOR: [[Key; 8]; 13] = [
    [Num4, G, F, C, F2, E, Num5, V],
    [Num2, D, S, End, F1, W, Num3, X],
    [Insert, Backspace, PageDown, Right, F8, PageUp, Delete, Home],
    [Num9, I, L, Comma, F5, O, Num0, Dot],
    [RightBracket, Enter, Up, Left, F7, LeftBracket, Backslash, Down],
    [Q, CapsLock, Z, Tab, Esc, A, Num1, Ctrl],
    [Num7, Y, K, M, F4, U, Num8, J],
    [Minus, Semicolon, Apostrophe, Slash, F6, P, Equal, Shift],
    [T, H, N, Space, F3, R, Num6, B],
    [Numpad6, NumpadEnter, Numpad4, Numpad8, Unmapped, Unmapped, Unmapped, Unmapped],
    [Alt, Numpad4, Numpad7, F11, F12, Numpad1, Numpad2, Numpad8],
    [NumpadMinus, NumpadPlus, NumpadMultiply, Numpad9, F10, Numpad5, NumpadDivide, NumLock],
    [Grave, Numpad6, Pause, Space, F9, Numpad3, NumpadDot, Numpad0],
];

// PC-95-KO01 has its own function and keypad rows. The first nine
// rows follow the Subor matrix, with separate left/right modifiers.
#[rustfmt::skip]
const LITTLECOM: [[Key; 8]; 13] = {
    let mut keys = SUBOR;
    keys[5][7] = LeftCtrl;
    keys[7][7] = LeftShift;
    keys[9] = [Grave, F10, F11, F12, NumpadPlus, NumpadMinus, NumpadMultiply, NumpadDivide];
    keys[10] = [Unmapped, Pause, Grave, Tab, Numpad6, Numpad7, Numpad8, Numpad9];
    keys[11] = [CapsLock, Slash, RightShift, LeftAlt, F9, NumpadPlus, NumpadMinus, NumpadMultiply];
    keys[12] = [RightAlt, Unmapped, RightCtrl, Numpad1, NumpadDivide, NumpadDot, NumLock, NumpadEnter];
    keys
};

#[rustfmt::skip]
const PEC_586: [[Key; 8]; 13] = [
    [Esc, Space, LeftAlt, CapsLock, LeftCtrl, Grave, Tab, LeftShift],
    [F6, F7, F5, F4, F8, F2, F1, F3],
    [Equal, Numpad0, Dot, A, Enter, Num1, Q, Z],
    [Unmapped, Numpad3, Numpad6, S, Numpad9, Num2, W, X],
    [Slash, Numpad2, Numpad5, D, Numpad8, Num3, E, C],
    [Pause, Numpad1, Numpad4, F, Numpad7, Num4, R, V],
    [Backspace, Backslash, NumpadEnter, G, RightBracket, Num5, T, B],
    [Num9, Dot, L, K, O, Num8, I, Comma],
    [Num0, Slash, Semicolon, J, P, Num7, U, M],
    [Minus, Minus, Apostrophe, H, LeftBracket, Num6, Y, N],
    [F11, F12, F10, Unmapped, Minus, F9, Unmapped, Unmapped],
    [Up, Right, Down, PageDown, Left, NumpadMultiply, NumpadMinus, NumpadPlus],
    [Insert, Numpad1, PageUp, Home, Delete, End, NumpadDivide, NumLock],
];

#[rustfmt::skip]
const BIT_79: [[Key; 8]; 10] = [
    [Unmapped, Space, Unmapped, Up, Left, Unmapped, Unmapped, Unmapped],
    [Comma, Dot, Unmapped, Unmapped, Unmapped, Slash, Unmapped, RightShift],
    [M, N, X, Z, LeftShift, B, V, C],
    [K, L, Unmapped, Unmapped, Unmapped, Semicolon, Apostrophe, Enter],
    [J, H, S, A, LeftCtrl, G, F, D],
    [U, Y, W, Q, Tab, T, R, E],
    [I, O, Unmapped, Unmapped, Unmapped, P, LeftBracket, RightBracket],
    [Num7, Num6, Num2, Num1, Grave, Num5, Num4, Num3],
    [Num8, Num9, Unmapped, Unmapped, Unmapped, Num0, Minus, Equal],
    [Backspace, Backslash, Unmapped, Unmapped, Unmapped, Down, Unmapped, Right],
];

#[rustfmt::skip]
const GOLDEN: [[Key; 8]; 11] = [
    [Grave, Tab, CapsLock, Shift, Num1, Q, A, Z],
    [Num2, W, S, X, Num3, E, D, C],
    [Num4, R, F, V, Num5, T, G, B],
    [Num6, Y, H, N, Num7, U, J, M],
    [Num8, I, K, Comma, Num9, O, L, Dot],
    [Num0, P, Semicolon, Slash, Minus, LeftBracket, Apostrophe, Backslash],
    [Equal, RightBracket, Enter, Backspace, NumLock, Home, Left, End],
    [Pause, Up, Numpad5, Down, Esc, PageUp, Right, PageDown],
    [Ctrl, Alt, Space, Insert, NumpadEnter, Unmapped, Unmapped, Delete],
    [F1, F2, F3, F4, F5, F6, F7, F8],
    [F9, F10, F11, F12, NumpadDivide, NumpadMultiply, NumpadMinus, NumpadPlus],
];

// Kingwon uses the same alphanumeric rows as Golden. Three empty rows
// follow the function keys before the scan counter wraps to Z.
#[rustfmt::skip]
const KINGWON: [[Key; 8]; 13] = [
    GOLDEN[0], GOLDEN[1], GOLDEN[2], GOLDEN[3], GOLDEN[4], GOLDEN[5],
    [Equal, RightBracket, Enter, Backspace, Unmapped, Home, Left, End],
    [Unmapped, Up, Unmapped, Down, Esc, PageUp, Right, PageDown],
    [Ctrl, Alt, Space, Insert, NumpadEnter, NumpadMultiply, NumpadPlus, Delete],
    GOLDEN[9],
    [Unmapped; 8], [Unmapped; 8], [Unmapped; 8],
];

// A high row-select bit connects all eight columns, active high on $4207.
#[rustfmt::skip]
const YUXING: [[Key; 8]; 14] = [
    [Esc, F9, Num7, R, A, Unmapped, Unmapped, Shift],
    [Unmapped, NumpadEnter, Unmapped, NumpadMultiply, NumpadDivide, Up, Backspace, F12],
    [Unmapped, Unmapped, Unmapped, NumpadPlus, NumLock, Left, Down, Right],
    [Unmapped, Numpad7, Numpad8, NumpadMinus, Numpad9, F11, End, PageDown],
    [F8, Num6, E, RightBracket, L, Z, N, Space],
    [F7, Num5, W, LeftBracket, K, Delete, B, Slash],
    [F6, Num4, Q, P, J, Backslash, V, Dot],
    [F5, Num3, Equal, O, H, Apostrophe, C, Comma],
    [F4, Num2, Minus, I, G, Semicolon, X, M],
    [F3, Num1, Num0, U, F, CapsLock, LeftMeta, Unmapped],
    [F2, Grave, Num9, Y, D, Ctrl, Alt, ScrollLock],
    [F1, Enter, Num8, T, S, Unmapped, RightMeta, Menu],
    [NumpadDot, F10, Numpad4, Numpad6, Numpad5, Insert, Home, PageUp],
    [Unmapped, Numpad0, Numpad1, Numpad3, Numpad2, PrintScreen, Tab, Pause],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum KeyboardKind {
    FamilyBasic = 0x23,
    Pec586 = 0x24,
    Bit79 = 0x25,
    Subor = 0x26,
    Golden = 0x35,
    Kingwon = 0x3e,
    // Internal state tags for keyboards connected directly to the board.
    Yuxing = 0xfd,
    Asder = 0xfe,
    LittleCom = 0xff,
}

impl KeyboardKind {
    pub(super) fn from_id(id: u8) -> Option<Self> {
        match id {
            0x23 => Some(Self::FamilyBasic),
            0x24 => Some(Self::Pec586),
            0x25 => Some(Self::Bit79),
            // Both PS/2 adapters use the extended Subor keyboard matrix.
            0x26..=0x28 | 0x36 | 0x40 | 0x44 | 0x46 => Some(Self::Subor),
            0x35 => Some(Self::Golden),
            0x3e => Some(Self::Kingwon),
            _ => None,
        }
    }

    fn matrix(self) -> &'static [[Key; 8]] {
        match self {
            Self::FamilyBasic => &FAMILY_BASIC,
            Self::Asder | Self::Subor => &SUBOR,
            Self::LittleCom => &LITTLECOM,
            Self::Pec586 => &PEC_586,
            Self::Bit79 => &BIT_79,
            Self::Golden => &GOLDEN,
            Self::Kingwon => &KINGWON,
            Self::Yuxing => &YUXING,
        }
    }

    pub(super) fn has_tape(self) -> bool {
        !matches!(self, Self::Yuxing | Self::Kingwon)
    }

    fn parallel(self) -> bool {
        matches!(self, Self::FamilyBasic | Self::Subor)
    }
}

#[derive(Clone, Debug)]
pub(super) struct Keyboard {
    pub(super) kind: KeyboardKind,
    row: u8,
    column: u8,
    lines: u8,
    pressed: [u8; 14],
    row_mask: u16,
}

impl Keyboard {
    pub(super) fn new(kind: KeyboardKind) -> Self {
        Self {
            kind,
            row: 0,
            column: 0,
            lines: 0,
            pressed: [0; 14],
            row_mask: 0,
        }
    }

    pub(super) fn update(&mut self, keys: KeyboardState) {
        for (bits, row) in self.pressed.iter_mut().zip(self.kind.matrix()) {
            *bits = row.iter().enumerate().fold(0, |bits, (i, &key)| {
                bits | (u8::from(keys.contains(key)) << i)
            });
        }
        match self.kind {
            KeyboardKind::Subor => {
                // G BASIC and Message Board read a constant row 9 D4 as a
                // held plus key. Request the extra rows only for keys unique
                // to them. Keypad 4/8, keypad 6 and Space have base aliases.
                let extra = (self.pressed[10] & !0x82)
                    | self.pressed[11]
                    | (self.pressed[12] & !0x0a);
                self.pressed[9] |= u8::from(extra != 0) << 4;
            }
            KeyboardKind::Asder => {
                // Row 9 is an extension indicator, not a permanently held key.
                self.pressed[9] = u8::from(self.pressed[10..].iter().any(|&v| v != 0)) << 4;
            }
            KeyboardKind::Pec586 => {
                self.pressed[7] |= u8::from(keys.contains(RightShift)) << 7;
                self.pressed[5] |= u8::from(keys.contains(RightCtrl)) << 7;
            }
            _ => {}
        }
    }

    pub(super) fn pc95(&self) -> bool {
        matches!(self.kind, KeyboardKind::Asder | KeyboardKind::LittleCom)
    }

    pub(super) fn select_yuxing_rows(&mut self, high: bool, value: u8) {
        if self.kind == KeyboardKind::Yuxing {
            let mut mask = self.row_mask.to_le_bytes();
            mask[usize::from(high)] = value;
            self.row_mask = u16::from_le_bytes(mask) & 0x3fff;
        }
    }

    pub(super) fn yuxing_data(&self, extended: bool) -> u8 {
        let mut mask = self.row_mask;
        let mut data = 0;
        while mask != 0 {
            let row = mask.trailing_zeros() as usize;
            // The earlier 101-key layout lacks the two logo keys and Menu.
            let columns = match row {
                9 if !extended => 0xbf,
                11 if !extended => 0x3f,
                _ => 0xff,
            };
            data |= self.pressed[row] & columns;
            mask &= mask - 1;
        }
        data
    }

    pub(super) fn select_pc95_row(&mut self, value: u8) {
        if self.pc95() {
            self.row = value;
        }
    }

    pub(super) fn pc95_data(&self) -> u8 {
        if self.pc95() {
            !self.pressed.get(usize::from(self.row)).copied().unwrap_or(0)
        } else {
            0xff
        }
    }

    pub(super) fn write(&mut self, value: u8) {
        if self.pc95() || self.kind == KeyboardKind::Yuxing {
            return;
        }
        let falling = self.lines & !value;
        if self.kind == KeyboardKind::Kingwon {
            // D2 gates the entire latch. D1 reset takes precedence over
            // the D0 row clock when both lines fall together.
            if value & 4 == 0 {
                return;
            }
            if falling & 2 != 0 {
                self.row = 0;
                self.column = 0;
            } else if falling & 1 != 0 {
                self.advance_row();
                self.column = 0;
            }
        } else if self.kind.parallel() {
            if value & 4 != 0 || self.kind == KeyboardKind::FamilyBasic {
                if value & 1 != 0 {
                    self.row = 0;
                } else if falling & 2 != 0 {
                    self.advance_row();
                }
                self.column = (value & 2) >> 1;
            }
        } else {
            // The serial PEC keyboard resets the row counter even when the
            // same write clocks D2 low (G2002 scans with $05 -> $02).
            let reset = !self.lines & value & 2 != 0;
            if reset {
                self.row = 0;
            }
            if falling & 1 != 0 {
                self.column = 0;
            }
            if falling & 4 != 0 && !(reset && self.kind == KeyboardKind::Pec586) {
                self.advance_row();
            }
        }
        // Subor's column latch only updates while the keyboard is selected.
        self.lines = if self.kind == KeyboardKind::Subor {
            (value & 5) | (self.column << 1)
        } else {
            value & 7
        };
    }

    fn advance_row(&mut self) {
        self.row = (self.row + 1) % self.kind.matrix().len() as u8;
    }

    pub(super) fn read(&mut self, port: usize) -> u8 {
        if self.pc95() || self.kind == KeyboardKind::Yuxing {
            return 0;
        }
        let bits = self.pressed[self.row as usize];
        if self.kind.parallel() {
            if port == 1 && self.lines & 4 != 0 {
                ((!bits >> (4 * self.column)) & 0x0f) << 1
            } else {
                0
            }
        } else if port == usize::from(self.kind != KeyboardKind::Bit79) {
            let result = ((bits >> (7 - self.column)) & 1) << 1;
            self.column = (self.column + 1) & 7;
            // The Kingwon keyboard pulls $4017.D1 low for a pressed key.
            if self.kind == KeyboardKind::Kingwon { result ^ 2 } else { result }
        } else {
            0
        }
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.kind as u8);
        w.write_u8(self.row);
        w.write_u8(self.column);
        w.write_u8(self.lines);
        // Earlier devices always stored exactly thirteen rows.
        w.write_bytes(&self.pressed[..13]);
        if self.kind == KeyboardKind::Yuxing {
            w.write_u8(self.pressed[13]);
            w.write_u16(self.row_mask);
        }
    }

    pub(super) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let kind = match r.read_u8()? {
            0xfd => KeyboardKind::Yuxing,
            0xfe => KeyboardKind::Asder,
            0xff => KeyboardKind::LittleCom,
            id => KeyboardKind::from_id(id)
                .ok_or_else(|| EmuError::corrupt_state("Unknown keyboard."))?,
        };
        let mut keyboard = Self::new(kind);
        keyboard.row = r.read_u8()?;
        keyboard.column = r.read_u8()?;
        keyboard.lines = r.read_u8()?;
        r.read_into(&mut keyboard.pressed[..13])?;
        if kind == KeyboardKind::Yuxing {
            keyboard.pressed[13] = r.read_u8()?;
            keyboard.row_mask = r.read_u16()?;
        }
        if (!keyboard.pc95() && usize::from(keyboard.row) >= kind.matrix().len())
            || keyboard.row_mask > 0x3fff
            || keyboard.column >= if kind.parallel() { 2 } else { 8 }
            || keyboard.lines > 7
        {
            return Err(EmuError::corrupt_state("Invalid keyboard scan position."));
        }
        Ok(keyboard)
    }
}
