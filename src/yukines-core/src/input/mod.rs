//! Input subsystem: standard pads, Four Score, Zapper, Arkanoid, expansion-port
//! peripherals and the `$4016`/`$4017` routing that used to live in `Bus`.
//!
//! `InputPorts` owns every device for both ports. The PPU never appears here as
//! a stored reference: light-gun reads receive the current scanline plus the
//! framebuffer from the caller.

pub mod arkanoid;
pub mod controller;
pub mod expansion;
pub mod zapper;

pub use arkanoid::Arkanoid;
pub use controller::Controller;
pub use expansion::{BandaiHyperShot, FamilyTrainerMat, OekaKidsTablet};
pub use zapper::Zapper;

use crate::rom::CartData;

/// Controller mode: 0 = NES, 1 = Famicom, 2 = Four Score (4 players).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ControllerMode {
    #[default]
    Nes,
    Famicom,
    FourScore,
}

/// All input devices of one machine.
#[derive(Clone, Debug)]
pub struct InputPorts {
    pub controller1: Controller,
    pub controller2: Controller,
    pub controller3: Controller,
    pub controller4: Controller,
    pub zapper: Option<Zapper>,
    /// Which controller port the Zapper is plugged into (0/1).
    pub zapper_port: usize,
    pub arkanoid: [Option<Arkanoid>; 2],
    pub oeka_tablet: Option<OekaKidsTablet>,
    pub family_trainer: Option<FamilyTrainerMat>,
    pub bandai_hyper_shot: Option<BandaiHyperShot>,
    /// VS System coin pulse state.
    pub vs_coin: bool,
    /// Famicom microphone noise detected (`$4017` bit 2 reads 0).
    pub mic_active: bool,
    pub controller_mode: ControllerMode,
    /// Strobe line state (bit 0 of the last `$4016` write).
    pub controller_strobing: bool,
    /// Set once the strobe has latched the shift registers; cleared by reads so
    /// A held strobe keeps streaming the A button.
    pub controller_strobed: bool,
    fs_index1: usize,
    fs_index2: usize,
}

impl Default for InputPorts {
    fn default() -> Self {
        InputPorts {
            controller1: Controller::default(),
            controller2: Controller::default(),
            controller3: Controller::default(),
            controller4: Controller::default(),
            zapper: None,
            // Default Zapper port is port 2 (index 1).
            zapper_port: 1,
            arkanoid: [None, None],
            oeka_tablet: None,
            family_trainer: None,
            bandai_hyper_shot: None,
            vs_coin: false,
            mic_active: false,
            controller_mode: ControllerMode::Nes,
            controller_strobing: false,
            controller_strobed: false,
            fs_index1: 0,
            fs_index2: 0,
        }
    }
}

impl InputPorts {
    /// Creates an empty input set (NES pads only).
    pub fn new() -> Self {
        InputPorts::default()
    }

    /// Installs button state on a standard pad (bit 0 = A ... bit 7 = Right).
    pub fn set_buttons(&mut self, port: usize, buttons: u8) {
        match port {
            0 => self.controller1.set_buttons(buttons),
            1 => self.controller2.set_buttons(buttons),
            2 => self.controller3.set_buttons(buttons),
            _ => self.controller4.set_buttons(buttons),
        }
    }

    /// True when the cartridge is configured as a VS System cabinet.
    fn vs_system(cart: &CartData) -> bool {
        cart.console_type == 1 || matches!(cart.input_device, 4..=7)
    }

    /// `$4016` read.
    pub fn read_4016(&mut self, open_bus: u8, cart: &CartData, scanline: i32, framebuffer: &[u32]) -> u8 {
        let mut v;
        if self.controller_mode == ControllerMode::FourScore {
            v = self.read_four_score(0, open_bus);
        } else if let Some(hyper) = self.bandai_hyper_shot.as_mut() {
            v = hyper.read_4016(open_bus);
        } else if let Some(paddle) = self.arkanoid[0].as_mut() {
            v = paddle.read(open_bus);
        } else if let Some(zapper) = self.zapper.as_ref().filter(|_| self.zapper_port == 0) {
            v = zapper.read(open_bus, scanline, framebuffer);
        } else {
            v = self.controller1.read(open_bus);
            let vs = Self::vs_system(cart);
            if vs {
                v &= 0x01;
            }
            // VS coin switch: Select is a practical keyboard mapping.
            if vs && self.vs_coin {
                v |= 0x20;
            }
            self.controller_strobed = false;
        }
        v
    }

    /// `$4017` read.
    pub fn read_4017(&mut self, open_bus: u8, cart: &CartData, scanline: i32, framebuffer: &[u32]) -> u8 {
        let mut v;
        if self.controller_mode == ControllerMode::FourScore {
            v = self.read_four_score(1, open_bus);
        } else if let Some(paddle) = self.arkanoid[1].as_mut() {
            v = paddle.read(open_bus);
        } else if let Some(zapper) = self.zapper.as_ref().filter(|_| self.zapper_port == 1) {
            v = zapper.read(open_bus, scanline, framebuffer);
            if self.mic_active {
                v &= 0xFB; // microphone signal pulls bit 2 low
            }
        } else {
            v = self.controller2.read(open_bus);
            if Self::vs_system(cart) {
                v &= 0x01;
            }
            self.controller_strobed = false;
            if self.mic_active {
                v &= 0xFB;
            }
        }
        if let Some(tablet) = self.oeka_tablet.as_ref() {
            v |= tablet.read_4017();
        }
        if let Some(trainer) = self.family_trainer.as_mut() {
            v |= trainer.read_4017();
        }
        if let Some(hyper) = self.bandai_hyper_shot.as_ref() {
            v |= hyper.read_4017(scanline, framebuffer);
        }
        v
    }

    /// `$4016` write: strobe latch plus all expansion-port side effects.
    pub fn write_strobe(&mut self, value: u8) {
        self.controller_strobing = (value & 1) != 0;
        if !self.controller_strobing {
            self.controller_strobed = false;
        }
        if let Some(paddle) = self.arkanoid[0].as_mut() {
            paddle.write_strobe(value);
        }
        if let Some(paddle) = self.arkanoid[1].as_mut() {
            paddle.write_strobe(value);
        }
        if let Some(tablet) = self.oeka_tablet.as_mut() {
            tablet.write(value);
        }
        if let Some(trainer) = self.family_trainer.as_mut() {
            trainer.write(value);
        }
        if let Some(hyper) = self.bandai_hyper_shot.as_mut() {
            hyper.write(value);
        }
        if self.controller_strobing {
            self.fs_index1 = 0;
            self.fs_index2 = 0;
        }
    }

    /// Controller shift processing — runs every APU (CPU) cycle while the
    /// strobe line is low; two reads on consecutive cycles do not shift.
    pub fn process_controller_shift(&mut self) {
        if self.controller_strobing {
            self.controller1.shift_counter = 0;
            self.controller2.shift_counter = 0;
            return;
        }
        self.controller1.shift_tick();
        self.controller2.shift_tick();
    }

    /// Controller strobe latch — runs on APU GET cycles.
    pub fn process_controller_strobe(&mut self) {
        if self.controller_strobing {
            if !self.controller_strobed {
                self.controller_strobed = true;
                self.controller1.latch_shift();
                self.controller2.latch_shift();
            }
        } else {
            self.controller_strobed = false;
        }
    }

    /// DMA read of `$4016`/`$4017`.
    pub fn dma_read_pad(&mut self, port: usize, external_bus: u8) -> u8 {
        let pad = if port == 0 {
            &mut self.controller1
        } else {
            &mut self.controller2
        };
        let ctrl = ((pad.shift_register & 0x80) != 0) as u8 | (external_bus & 0xE0);
        pad.shift_counter = 2;
        self.controller_strobed = false;
        ctrl
    }

    /// Four Score read protocol: reads 0-7 = this
    /// port's pad, 8-15 = pads 3/4, 16-23 = signature (`$10` on port 1, `$20`
    /// on port 2), then `$01`.
    fn read_four_score(&mut self, port: usize, open_bus: u8) -> u8 {
        let index = if port == 0 {
            self.fs_index1
        } else {
            self.fs_index2
        };
        let i = index & 0x07;
        let value;
        if index < 8 {
            value = if port == 0 {
                self.controller1.peek_bit(i)
            } else {
                self.controller2.peek_bit(i)
            };
        } else if index < 16 {
            value = if port == 0 {
                self.controller3.peek_bit(i)
            } else {
                self.controller4.peek_bit(i)
            };
        } else if index < 24 {
            let signature: u16 = if port == 0 { 0x10 } else { 0x20 };
            value = ((signature >> (23 - index)) & 1) as u8;
        } else {
            value = 0x01;
        }
        if index < 24 {
            if port == 0 {
                self.fs_index1 += 1;
            } else {
                self.fs_index2 += 1;
            }
        }
        (open_bus & 0xE0) | value
    }
}
