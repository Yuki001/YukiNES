use super::ps2_mouse::{Event, Ps2Port};
use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum MouseKind {
    Subor = 1,
    Subor24 = 2,
    Snes = 3,
    Yuxing = 4,
    SuborPs2 = 5,
    BbkPs2 = 6,
}

impl MouseKind {
    pub(super) fn selected(name: &str) -> Option<Self> {
        match name {
            "SuborMouse" => Some(Self::Subor),
            "SuborMouse24" => Some(Self::Subor24),
            "SnesMouse" => Some(Self::Snes),
            "YuxingMouse" => Some(Self::Yuxing),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Mouse {
    pub(super) kind: MouseKind,
    dx: i32,
    dy: i32,
    left: bool,
    right: bool,
    packet: u32,
    remaining: u8,
    subor_pending: [u8; 2],
    subor_next: u8,
    sensitivity: u8,
    negative_x: bool,
    negative_y: bool,
    ps2: Option<Box<Ps2Port>>,
}

impl Mouse {
    pub(super) fn new(kind: MouseKind) -> Self {
        Self {
            kind,
            dx: 0,
            dy: 0,
            left: false,
            right: false,
            packet: 0,
            remaining: 0,
            subor_pending: [0; 2],
            subor_next: 0,
            sensitivity: 0,
            negative_x: false,
            negative_y: false,
            ps2: matches!(kind, MouseKind::SuborPs2 | MouseKind::BbkPs2)
                .then(|| Box::new(Ps2Port::new())),
        }
    }

    pub(super) fn update(&mut self, dx: i32, dy: i32, left: bool, right: bool) {
        self.dx = self.dx.saturating_add(dx);
        self.dy = self.dy.saturating_add(dy);
        self.left = left;
        self.right = right;
    }

    fn take_motion(&mut self, limit: i32) -> (i32, i32) {
        let dx = self.dx.clamp(-limit, limit);
        let dy = self.dy.clamp(-limit, limit);
        self.dx -= dx;
        self.dy -= dy;
        (dx, dy)
    }

    pub(super) fn write(&mut self, value: u8, was_high: bool) {
        let falling = was_high && value & 1 == 0;
        let buttons = (u8::from(self.left) << 7) | (u8::from(self.right) << 6);
        match self.kind {
            MouseKind::Yuxing if !was_high && value & 5 == 1 => {
                // Clock bits on OUT0 rising edges, never on CPU reads.
                // OUT2 selects the independent activity line.
                if self.remaining == 0 {
                    let (dx, dy) = self.take_motion(127);
                    let x = dx as u8;
                    let y = dy as u8;
                    let header = 0x40 | (buttons >> 2) | ((x >> 4) & 12) | (y >> 6);
                    // Inverted start, seven data bits (MSB first), inverted stop.
                    let frame = |data: u8| 0x100 | (u32::from(!data & 0x7f) << 1);
                    // One idle clock separates reports. A new reader may start
                    // mid-byte after the computer switches to game mode.
                    self.packet = (frame(header) << 19) | (frame(y & 63) << 10) | (frame(x & 63) << 1);
                    self.remaining = 28;
                }
                self.remaining -= 1;
            }
            MouseKind::SuborPs2 | MouseKind::BbkPs2 => {
                if let Some(port) = &mut self.ps2 {
                    port.write(value, self.kind == MouseKind::BbkPs2);
                }
            }
            MouseKind::Subor if falling => {
                self.packet = u32::from(self.subor_byte(buttons));
                self.remaining = 8;
            }
            MouseKind::Subor24 if value & 7 == 1 => {
                let (dx, dy) = self.take_motion(127);
                let flags = (u8::from(dx > 0))
                    | (u8::from(dx < 0) << 1)
                    | (u8::from(dy > 0) << 2)
                    | (u8::from(dy < 0) << 3)
                    | (u8::from(dx.abs() > 1 || dy.abs() > 1) << 5);
                self.packet = u32::from_be_bytes([
                    0,
                    buttons | flags,
                    dx.unsigned_abs() as u8,
                    dy.unsigned_abs() as u8,
                ]);
                self.remaining = 24;
            }
            MouseKind::Snes if falling => {
                let (dx, dy) = self.take_motion(127);
                if dx != 0 {
                    self.negative_x = dx < 0;
                }
                if dy != 0 {
                    self.negative_y = dy < 0;
                }
                let buttons = (u8::from(self.left) << 6) | (u8::from(self.right) << 7);
                let header = buttons | (self.sensitivity << 4) | 1;
                self.packet = u32::from_be_bytes([
                    0,
                    header,
                    self.snes_axis(dy, self.negative_y),
                    self.snes_axis(dx, self.negative_x),
                ]);
                self.remaining = 32;
            }
            _ => {}
        }
    }

    pub(super) fn tick_ps2(&mut self) {
        let Some(port) = &mut self.ps2 else { return };
        let command = match port.tick() {
            Some(Event::Command(byte)) => byte,
            Some(Event::Delivered(x, y)) => {
                self.dx = self.dx.saturating_sub(x);
                self.dy = self.dy.saturating_sub(y);
                return;
            }
            None => return,
        };
        match command {
            0xff => {
                self.dx = 0;
                self.dy = 0;
                port.respond(&[0xfa, 0xaa, 0x00]);
            }
            0xf0 => port.respond(&[0xfa]), // Remote mode
            0xf2 => port.respond(&[0xfa, 0x00]), // Standard mouse
            0xeb => {
                // The two adapters rotate the axes in opposite directions
                // and wire the primary button to different bits.
                let dx = self.dx.clamp(-255, 255);
                let dy = self.dy.clamp(-255, 255);
                let (x, y, left) = if self.kind == MouseKind::BbkPs2 {
                    (dy, -dx, 4)
                } else {
                    (-dy, dx, 2)
                };
                let status = 8 | (u8::from(self.left) * left) | u8::from(self.right)
                    | (u8::from(x < 0) << 4) | (u8::from(y < 0) << 5);
                port.report([0xfa, status, x as u8, y as u8], dx, dy);
            }
            _ => port.respond(&[0xfe]),
        }
    }

    fn subor_byte(&mut self, buttons: u8) -> u8 {
        if self.subor_next != 0 {
            let byte = self.subor_pending[usize::from(self.subor_next - 1)];
            self.subor_next = (self.subor_next + 1) % 3;
            return byte;
        }
        let (dx, dy) = self.take_motion(31);
        let x = dx.unsigned_abs() as u8;
        let y = dy.unsigned_abs() as u8;
        let signs = (u8::from(dx < 0) << 5) | (u8::from(dy < 0) << 3);
        if x <= 1 && y <= 1 {
            return buttons | signs | (x << 4) | (y << 2);
        }
        self.subor_pending = [((x & 15) << 2) | 2, ((y & 15) << 2) | 3];
        self.subor_next = 1;
        buttons | signs | (x & 16) | ((y & 16) >> 2) | 1
    }

    fn snes_axis(&self, delta: i32, negative: bool) -> u8 {
        const CURVES: [[u8; 8]; 2] = [[0, 1, 2, 3, 8, 10, 12, 21], [0, 1, 4, 9, 12, 20, 24, 28]];
        let magnitude = delta.unsigned_abs() as usize;
        let amount = if self.sensitivity == 0 {
            magnitude as u8
        } else {
            CURVES[usize::from(self.sensitivity - 1)][magnitude.min(7)]
        };
        amount | (u8::from(negative) << 7)
    }

    /// The VCD adapter shifts buttons, byte number and motion in that
    /// order on D2. D1 is clocked simultaneously by the serial keyboard.
    pub(super) fn read_zoson(&mut self) -> u8 {
        if self.remaining == 0 {
            return 0;
        }
        self.remaining -= 1;
        let bit = [2, 3, 4, 5, 0, 1, 6, 7][self.remaining as usize];
        ((self.packet >> bit) as u8 & 1) << 2
    }

    pub(super) fn read(&mut self, strobe: bool, lines: u8) -> u8 {
        if let Some(port) = &self.ps2 {
            return port.read();
        }
        if self.kind == MouseKind::Yuxing {
            if lines & 4 != 0 {
                return u8::from(self.dx != 0 || self.dy != 0 || self.left || self.right);
            }
            return u8::from(strobe) & (self.packet >> self.remaining) as u8;
        }
        if strobe && self.kind == MouseKind::Snes {
            self.sensitivity = (self.sensitivity + 1) % 3;
            return 0;
        }
        if self.remaining == 0 {
            return u8::from(self.kind == MouseKind::Snes);
        }
        self.remaining -= 1;
        ((self.packet >> self.remaining) & 1) as u8
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.kind as u8);
        w.write_i32(self.dx);
        w.write_i32(self.dy);
        w.write_bool(self.left);
        w.write_bool(self.right);
        w.write_u32(self.packet);
        w.write_u8(self.remaining);
        w.write_bytes(&self.subor_pending);
        w.write_u8(self.subor_next);
        w.write_u8(self.sensitivity);
        w.write_bool(self.negative_x);
        w.write_bool(self.negative_y);
        if let Some(port) = &self.ps2 {
            port.save(w);
        }
    }

    pub(super) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let kind = match r.read_u8()? {
            1 => MouseKind::Subor,
            2 => MouseKind::Subor24,
            3 => MouseKind::Snes,
            4 => MouseKind::Yuxing,
            5 => MouseKind::SuborPs2,
            6 => MouseKind::BbkPs2,
            _ => return Err(EmuError::corrupt_state("Unknown mouse.")),
        };
        let mut mouse = Self::new(kind);
        mouse.dx = r.read_i32()?;
        mouse.dy = r.read_i32()?;
        mouse.left = r.read_bool()?;
        mouse.right = r.read_bool()?;
        mouse.packet = r.read_u32()?;
        mouse.remaining = r.read_u8()?;
        r.read_into(&mut mouse.subor_pending)?;
        mouse.subor_next = r.read_u8()?;
        mouse.sensitivity = r.read_u8()?;
        mouse.negative_x = r.read_bool()?;
        mouse.negative_y = r.read_bool()?;
        let max_bits = match kind {
            MouseKind::Subor => 8,
            MouseKind::Subor24 => 24,
            MouseKind::Snes => 32,
            MouseKind::Yuxing => 27,
            MouseKind::SuborPs2 | MouseKind::BbkPs2 => {
                if let Some(port) = &mut mouse.ps2 {
                    port.load(r)?;
                }
                0
            }
        };
        if mouse.remaining > max_bits || mouse.subor_next > 2 || mouse.sensitivity > 2 {
            return Err(EmuError::corrupt_state("Invalid mouse report state."));
        }
        Ok(mouse)
    }
}
