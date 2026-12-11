//! NES 2.0 expansion-port peripherals: Oeka Kids tablet, Family Trainer mat and
//! the Bandai Hyper Shot.

use crate::error::EmuResult;
use crate::input::zapper::Zapper;
use crate::savestate::{StateReader, StateWriter};

/// Famicom Oeka Kids drawing tablet (NES 2.0 input device `$17`).
#[derive(Clone, Debug, Default)]
pub struct OekaKidsTablet {
    strobe: bool,
    shift: bool,
    state_buffer: u32,
    /// Aim point / click, fed by the UI (`-1` = not pointing).
    pub aim_x: i32,
    pub aim_y: i32,
    pub click: bool,
}

impl OekaKidsTablet {
    /// Creates a tablet with the pointer parked off-screen.
    pub fn new() -> Self {
        OekaKidsTablet {
            aim_x: -1,
            aim_y: -1,
            ..OekaKidsTablet::default()
        }
    }

    /// `$4016` write.
    pub fn write(&mut self, value: u8) {
        self.strobe = (value & 1) != 0;
        let shift = (value & 2) != 0;
        if self.strobe {
            if !self.shift && shift {
                self.state_buffer <<= 1;
            }
            self.shift = shift;
        } else {
            let x = (self.aim_x.max(0) + 8) as f64 / 256.0 * 240.0;
            let y = (self.aim_y.max(0) - 14) as f64 / 240.0 * 256.0;
            let touch = self.aim_y >= 48;
            self.state_buffer = ((x as i32).clamp(0, 255) as u32) << 10
                | ((y as i32).clamp(0, 255) as u32) << 2
                | if touch { 2 } else { 0 }
                | u32::from(self.click);
        }
    }

    pub(crate) fn snapshot_state(&self) -> (bool, bool, u32) {
        (self.strobe, self.shift, self.state_buffer)
    }

    pub(crate) fn restore_state(&mut self, state: (bool, bool, u32)) {
        self.strobe = state.0;
        self.shift = state.1;
        self.state_buffer = state.2;
    }

    /// `$4017` contribution.
    pub fn read_4017(&self) -> u8 {
        if !self.strobe {
            0
        } else if !self.shift {
            0x04
        } else if (self.state_buffer & 0x40000) != 0 {
            0
        } else {
            0x08
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct MatButtons {
    side_b: bool,
    buttons: u16,
}

impl MatButtons {
    pub(crate) fn new(side_b: bool) -> Self {
        Self { side_b, buttons: 0 }
    }

    pub(crate) fn set(&mut self, buttons: u16) {
        let buttons = buttons & 0x0FFF;
        self.buttons = if self.side_b {
            ((buttons & 0x111) << 3)
                | ((buttons & 0x222) << 1)
                | ((buttons & 0x444) >> 1)
                | ((buttons & 0x888) >> 3)
        } else {
            buttons
        };
    }

    pub(crate) fn pressed(&self, index: u32) -> u8 {
        ((self.buttons >> index) & 1) as u8
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bool(self.side_b);
        w.write_u16(self.buttons);
    }

    pub(crate) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        Ok(Self {
            side_b: r.read_bool()?,
            buttons: r.read_u16()?,
        })
    }
}

/// Family Trainer 3×4 mat on the Famicom expansion port.
#[derive(Clone, Debug, Default)]
pub struct FamilyTrainerMat {
    buttons: MatButtons,
    ignore_rows: u8,
}

impl FamilyTrainerMat {
    /// Creates a mat, optionally using the mirrored Side B layout.
    pub fn new(side_b: bool) -> Self {
        Self {
            buttons: MatButtons::new(side_b),
            ignore_rows: 0,
        }
    }

    /// Installs the raw 12-button matrix in row-major order.
    pub fn set_buttons(&mut self, buttons: u16) {
        self.buttons.set(buttons);
    }

    /// `$4016` write.
    pub fn write(&mut self, value: u8) {
        self.ignore_rows = value & 7;
    }

    /// Inverted columns on `$4017` D4–D1, with the top row masked by D2.
    pub fn read_4017(&self) -> u8 {
        let mut columns = 0;
        for row in 0..3 {
            if self.ignore_rows & (4 >> row) == 0 {
                columns |= ((self.buttons.buttons >> (4 * row)) & 0xF) as u8;
            }
        }
        (!columns.reverse_bits() >> 3) & 0x1E
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        self.buttons.save(w);
        w.write_u8(self.ignore_rows);
    }

    pub(crate) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        Ok(Self {
            buttons: MatButtons::load(r)?,
            ignore_rows: r.read_u8()?,
        })
    }
}

/// Bandai Hyper Shot: pad serial data on `$4016` D1 and gun on `$4017`.
#[derive(Clone, Debug, Default)]
pub struct BandaiHyperShot {
    light_sensor: Zapper,
    buttons: u8,
    shift: u8,
    strobe: bool,
    /// Gun trigger (independent of the pad's A button).
    pub fire: bool,
}

impl BandaiHyperShot {
    /// Aim point in NES pixel coordinates.
    pub fn aim_x(&self) -> i32 {
        self.light_sensor.aim_x
    }

    /// Sets the aim point.
    pub fn set_aim_x(&mut self, x: i32) {
        self.light_sensor.aim_x = x;
    }

    /// Vertical aim point.
    pub fn aim_y(&self) -> i32 {
        self.light_sensor.aim_y
    }

    /// Sets the vertical aim point.
    pub fn set_aim_y(&mut self, y: i32) {
        self.light_sensor.aim_y = y;
    }

    /// Installs the pad button state.
    pub fn set_buttons(&mut self, buttons: u8) {
        self.buttons = buttons;
    }

    pub(crate) fn snapshot_state(&self) -> (u8, bool) {
        (self.shift, self.strobe)
    }

    pub(crate) fn restore_state(&mut self, state: (u8, bool)) {
        self.shift = state.0;
        self.strobe = state.1;
    }

    /// `$4016` write.
    pub fn write(&mut self, value: u8) {
        let strobe = (value & 1) != 0;
        if strobe || self.strobe {
            self.shift = self.buttons;
        }
        self.strobe = strobe;
    }

    /// `$4016` read.
    pub fn read_4016(&mut self, open_bus: u8) -> u8 {
        let value = (open_bus & 0xE0) | ((self.shift & 1) << 1);
        if !self.strobe {
            self.shift = (self.shift >> 1) | 0x80;
        }
        value
    }

    /// `$4017` contribution.
    pub fn read_4017(&self, scanline: i32, framebuffer: &[u32]) -> u8 {
        (if self.light_sensor.light_detected(scanline, framebuffer) {
            0
        } else {
            0x08
        }) | if self.fire || (self.buttons & 0x01) != 0 {
            0x10
        } else {
            0
        }
    }
}
