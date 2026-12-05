//! NES 2.0 expansion-port peripherals: Oeka Kids tablet, Family Trainer mat and
//! the Bandai Hyper Shot.

use crate::input::zapper::Zapper;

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

/// Family Trainer / Power Pad 12-button matrix on the expansion port.
#[derive(Clone, Debug, Default)]
pub struct FamilyTrainerMat {
    side_b: bool,
    buttons: u16,
    low: u8,
    high: u8,
    strobe: bool,
}

impl FamilyTrainerMat {
    /// Creates a mat, optionally using the reversed second side wiring.
    pub fn new(side_b: bool) -> Self {
        FamilyTrainerMat {
            side_b,
            ..FamilyTrainerMat::default()
        }
    }

    /// Installs the raw 12-button matrix.
    pub fn set_buttons(&mut self, buttons: u16) {
        if !self.side_b {
            self.buttons = buttons;
            return;
        }
        let mut reversed = 0u16;
        for row in 0..3 {
            for col in 0..4 {
                if (buttons & (1 << (row * 4 + col))) != 0 {
                    reversed |= 1 << (row * 4 + 3 - col);
                }
            }
        }
        self.buttons = reversed;
    }

    /// `$4016` write.
    pub fn write(&mut self, value: u8) {
        let strobe = (value & 1) != 0;
        if strobe || self.strobe {
            self.latch();
        }
        self.strobe = strobe;
    }

    fn pressed(&self, index: u32) -> u8 {
        ((self.buttons >> index) & 1) as u8
    }

    fn latch(&mut self) {
        self.low = self.pressed(1)
            | self.pressed(0) << 1
            | self.pressed(4) << 2
            | self.pressed(8) << 3
            | self.pressed(5) << 4
            | self.pressed(9) << 5
            | self.pressed(10) << 6
            | self.pressed(6) << 7;
        self.high = self.pressed(3) | self.pressed(2) << 1 | self.pressed(11) << 2 | self.pressed(7) << 3 | 0xF0;
    }

    /// `$4017` contribution.
    pub fn read_4017(&mut self) -> u8 {
        let value = ((self.high & 1) << 4) | ((self.low & 1) << 3);
        if !self.strobe {
            self.low = (self.low >> 1) | 0x80;
            self.high = (self.high >> 1) | 0x80;
        }
        value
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
