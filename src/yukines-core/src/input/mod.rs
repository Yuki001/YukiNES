//! Input subsystem: standard pads, Four Score, Zapper, Arkanoid, expansion-port
//! peripherals and the `$4016`/`$4017` routing that used to live in `Bus`.
//!
//! `InputPorts` owns every device for both ports. The PPU never appears here as
//! a stored reference: light-gun reads receive the current scanline plus the
//! framebuffer from the caller.

pub mod arkanoid;
mod classic;
pub mod controller;
pub mod expansion;
mod keyboard;
mod mouse;
mod peripheral_state;
mod ps2_mouse;
pub mod power_pad;
mod snes_controller;
mod storage;
mod tape;
pub(crate) mod um6578_keyboard;
pub(crate) mod um6578_mouse;
pub mod zapper;

pub use arkanoid::Arkanoid;
pub use controller::Controller;
pub use expansion::{BandaiHyperShot, FamilyTrainerMat, OekaKidsTablet};
pub use keyboard::{Key, KeyboardState};
pub use mouse::MouseKind;
pub use power_pad::PowerPad;
pub use tape::{TapeFormat, TapeImage, TapeStatus};
pub use zapper::Zapper;

use arkanoid::FamicomArkanoid;
use classic::{BarcodeBattler, CityPatrolmanLightgun, ClassicController};
use keyboard::{Keyboard, KeyboardKind};
use mouse::Mouse;
use snes_controller::{PadKind, SnesController};
use storage::StoragePort;
use tape::TapeDeck;
use zapper::VsZapper;

use crate::rom::CartData;

/// Explicit expansion wiring, independent of the two standard controller ports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum ExpansionDevice {
    #[default]
    Auto = 0xff,
    None = 0,
    KonamiHyperShot = 0x12,
    Pachinko = 0x13,
    ExcitingBoxing = 0x14,
    JissenMahjong = 0x15,
    PartyTap = 0x16,
    BarcodeBattler = 0x18,
    PokkunMoguraa = 0x1a,
    TopRider = 0x1b,
    DataRecorder = 0x20,
    AsciiTurboFile = 0x21,
    BattleBox = 0x22,
    FamilyBasicKeyboard = 0x23,
    Pec586Keyboard = 0x24,
    Bit79Keyboard = 0x25,
    SuborKeyboard = 0x26,
    CityPatrolmanLightgun = 0x2f,
    SharpC1Cassette = 0x30,
    GoldenKeyboard = 0x35,
    FcnsController = 0x3b,
    KingwonKeyboard = 0x3e,
    Um6578Keyboard = 0x41,
    Um6578Mouse = 0x42,
    HoriTrack = 0x50,
    /// Board-mounted matrix, independent of the serial mouse on port 1.
    YuxingKeyboard = 0xfd,
}

#[derive(Clone, Debug, Default)]
struct ExpansionPort {
    keyboard: Option<Keyboard>,
    tape: TapeDeck,
    tape_available: bool,
    sharp_c1: bool,
    lines: u8,
    classic: Option<ClassicController>,
    barcode: Option<BarcodeBattler>,
    city_patrolman: Option<CityPatrolmanLightgun>,
    storage: StoragePort,
    pinball: Option<AblPinball>,
}

/// NES 2.0 device $33. The VT console polls a pulse-width plunger and
/// sends nibbles to the cabinet on a separate request/acknowledge line.
#[derive(Clone, Debug, Default)]
struct AblPinball {
    phase: u8,
    queued_cycles: u16,
}

impl AblPinball {
    // Approximate the external audio receiver. Each falling edge clocks
    // the second nibble. D4 must be stable throughout a burst, and drop
    // when there is no longer room for another eight-byte packet.
    const BYTE_CYCLES: u16 = 512;
    const CAPACITY: u16 = 64 * Self::BYTE_CYCLES;

    fn push_byte(&mut self) {
        self.queued_cycles = (self.queued_cycles + Self::BYTE_CYCLES).min(Self::CAPACITY);
    }

    fn read_plunger(&mut self, pad: u8) -> u8 {
        // A digital Down substitutes for pulling the plunger. The program
        // counts low samples between rising edges, up to 128 reads.
        let low = if pad & 0x20 != 0 { 128 } else { 1 };
        self.phase = if self.phase >= 4 + low { 0 } else { self.phase + 1 };
        u8::from(self.phase < 5) | ((pad & 4) >> 1)
    }

    fn read_switches(&self, lines: u8, pad: u8) -> u8 {
        // D3 acknowledges OUT2 with inverted polarity.
        let ready = self.queued_cycles <= Self::CAPACITY - 8 * Self::BYTE_CYCLES;
        let start = (pad & 8) >> 3;
        let left = u8::from(pad & 0x42 != 0) << 1; // Left or B
        let right = u8::from(pad & 0x81 != 0) << 2; // Right or A
        start | left | right | ((!lines & 4) << 1) | (u8::from(ready) << 4)
    }
}

impl ExpansionPort {
    fn tape_read(&self, port: usize) -> (u8, u8) {
        let signal = self.tape.signal();
        let active = self.tape.status != TapeStatus::Stopped;
        let keyboard = self.keyboard.as_ref().map(|keyboard| keyboard.kind);
        match (port, self.sharp_c1, keyboard) {
            (1, true, _) => (4, u8::from(!signal) << 2),
            (0, false, Some(KeyboardKind::Bit79)) if active => (4, u8::from(signal) << 2),
            (0, false, Some(KeyboardKind::Subor)) if active => (
                6, (u8::from(signal) << 2) | (u8::from(signal && self.lines & 4 != 0) << 1),
            ),
            (0, false, _) if active => (2, u8::from(signal && self.lines & 4 != 0) << 1),
            _ => (0, 0),
        }
    }

    fn tape_tick(&mut self, machine: crate::machine::Machine) {
        if self.tape.status != TapeStatus::Stopped {
            let output = match self.keyboard.as_ref().map(|keyboard| keyboard.kind) {
                _ if self.sharp_c1 => 4,
                Some(KeyboardKind::Subor | KeyboardKind::Bit79) => 2,
                _ => 1,
            };
            self.tape.tick(machine, self.lines & output != 0);
        }
    }
}

/// Controller wiring for the standard pads and multitaps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ControllerMode {
    #[default]
    Nes,
    Famicom,
    FourScore,
    FamicomFourPlayer,
}

impl ControllerMode {
    pub fn has_four_players(self) -> bool {
        matches!(self, Self::FourScore | Self::FamicomFourPlayer)
    }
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
    pub power_pad: Option<PowerPad>,
    pub bandai_hyper_shot: Option<BandaiHyperShot>,
    /// VS System coin slot 1 pulse state (`$4016` bit 5).
    pub vs_coin: bool,
    /// VS System coin slot 2 pulse state (`$4016` bit 6).
    pub vs_coin2: bool,
    /// VS System service button pulse state (`$4016` bit 2).
    pub vs_service: bool,
    /// Famicom microphone noise detected (`$4017` bit 2 reads 0).
    pub mic_active: bool,
    pub controller_mode: ControllerMode,
    /// Strobe line state (bit 0 of the last `$4016` write).
    pub controller_strobing: bool,
    /// Set once the strobe has latched the shift registers; cleared by reads so
    /// A held strobe keeps streaming the A button.
    pub controller_strobed: bool,
    header_famicom_four_player: bool,
    vs_zapper: Option<VsZapper>,
    header_zappers: [Option<Zapper>; 2],
    famicom_arkanoid: [Option<FamicomArkanoid>; 2],
    board_keyboard: Option<KeyboardKind>,
    pub(crate) vt_mouse: Option<[u8; 3]>,
    has_at_port: bool,
    pub(crate) um_mouse: Option<Box<um6578_mouse::UmMouse>>,
    pub(crate) at_keyboard: Option<Box<um6578_keyboard::AtKeyboard>>,
    expansion: ExpansionPort,
    expansion_auto: bool,
    mice: [Option<Mouse>; 2],
    zoson_mouse: bool,
    snes_pads: [Option<SnesController>; 2],
    fs_index1: usize,
    fs_index2: usize,
    lag_count: u64,
    last_frame_lagged: bool,
    input_polled: bool,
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
            power_pad: None,
            bandai_hyper_shot: None,
            vs_coin: false,
            vs_coin2: false,
            vs_service: false,
            mic_active: false,
            controller_mode: ControllerMode::Nes,
            controller_strobing: false,
            controller_strobed: false,
            header_famicom_four_player: false,
            vs_zapper: None,
            header_zappers: [None, None],
            famicom_arkanoid: [None, None],
            board_keyboard: None,
            vt_mouse: None,
            has_at_port: false,
            um_mouse: None,
            at_keyboard: None,
            expansion: ExpansionPort::default(),
            expansion_auto: true,
            mice: [None, None],
            zoson_mouse: false,
            snes_pads: [None, None],
            fs_index1: 0,
            fs_index2: 0,
            lag_count: 0,
            last_frame_lagged: false,
            input_polled: false,
        }
    }
}

/// Transient shift/latch state of unserialized expansion peripherals,
/// preserved across Run-Ahead rollbacks.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ExpansionTransientSnapshot {
    oeka: Option<(bool, bool, u32)>,
    hyper: Option<(u8, bool)>,
}

impl InputPorts {
    /// Creates an empty input set (NES pads only).
    pub fn new() -> Self {
        InputPorts::default()
    }

    pub(crate) fn connect_devices(
        &mut self, cart: &CartData, port1: &str, port2: &str, expansion: ExpansionDevice,
        load_storage: bool,
    ) {
        let device = cart.input_device;
        self.expansion_auto = expansion == ExpansionDevice::Auto;
        let exp_id = if self.expansion_auto {
            device
        } else {
            expansion as u8
        };
        let manual1 = matches!(
            port1,
            "NesController" | "SnesController" | "VirtualBoyController"
        );
        let manual2 = matches!(
            port2,
            "NesController" | "SnesController" | "VirtualBoyController"
        );
        self.header_famicom_four_player = exp_id == 0x03;
        self.vs_zapper = (device == 0x07 && !manual1).then(VsZapper::default);
        self.header_zappers = [
            (device == 0x09 && !manual1).then(|| Zapper::new(-1, -1, false)),
            (matches!(device, 0x08..=0x09) && !manual2).then(|| Zapper::new(-1, -1, false)),
        ];
        self.power_pad = (matches!(device, 0x0B..=0x0C) && !manual2)
            .then(|| PowerPad::new(device == 0x0C));
        self.family_trainer =
            matches!(exp_id, 0x0D..=0x0E).then(|| FamilyTrainerMat::new(exp_id == 0x0E));
        self.famicom_arkanoid = [
            matches!(exp_id, 0x10..=0x11).then(FamicomArkanoid::default),
            (exp_id == 0x11).then(FamicomArkanoid::default),
        ];
        self.oeka_tablet = (exp_id == 0x17).then(OekaKidsTablet::new);
        self.bandai_hyper_shot = (exp_id == 0x0A).then(BandaiHyperShot::default);
        self.has_at_port = cart.console_kind == crate::rom::ConsoleKind::Um6578;
        connect(
            &mut self.at_keyboard,
            self.has_at_port && exp_id == ExpansionDevice::Um6578Keyboard as u8,
        );
        let mouse = (self.has_at_port && matches!(exp_id, 0x41 | 0x42)).then_some(exp_id == 0x42);
        if self.um_mouse.as_ref().map(|m| m.ps2) != mouse {
            self.um_mouse = mouse.map(|ps2| Box::new(um6578_mouse::UmMouse::new(ps2)));
        }
        if cart.mapper_number == 496 && cart.console_kind == crate::rom::ConsoleKind::Vt369 {
            self.vt_mouse.get_or_insert([64, 64, 0]);
        } else {
            self.vt_mouse = None;
        }
        self.board_keyboard = match cart.mapper_number {
            _ if cart.is_yuxing() => Some(KeyboardKind::Yuxing),
            442 => Some(KeyboardKind::Golden),
            365 => Some(KeyboardKind::Asder),
            531 => Some(KeyboardKind::LittleCom),
            _ => None,
        };
        let keyboard = self.keyboard_kind(exp_id, self.expansion_auto);
        if keyboard != self.expansion.keyboard.as_ref().map(|keyboard| keyboard.kind) {
            self.expansion.keyboard = keyboard.map(Keyboard::new);
            if let Some(keyboard) = &mut self.expansion.keyboard {
                keyboard.update(KeyboardState::default());
            }
        }
        self.expansion.sharp_c1 = exp_id == 0x30;
        self.expansion.tape_available = Self::tape_available(keyboard, exp_id);
        if !self.expansion.tape_available {
            self.expansion.tape.stop();
        }
        if self.expansion.classic.as_ref().map(ClassicController::device).map(|device| device as u8) != Some(exp_id) {
            self.expansion.classic = ClassicController::from_id(exp_id);
        }
        connect(&mut self.expansion.pinball, exp_id == 0x33);
        connect(&mut self.expansion.barcode, exp_id == 0x18);
        connect(&mut self.expansion.city_patrolman, exp_id == 0x2f);
        self.expansion.storage.connect(exp_id, cart, load_storage);

        // An explicit NES or SNES pad replaces the header's standard-port device.
        let port1_free = manual1 || !matches!(device, 0x07 | 0x09)
            && !matches!(exp_id, 0x03 | 0x10..=0x11);
        let port2_free = manual2 || !matches!(device, 0x08..=0x09 | 0x0B..=0x0C | 0x0F)
            && !matches!(exp_id, 0x03 | 0x0D..=0x0E | 0x10..=0x11);
        self.zoson_mouse = cart.quirk == crate::rom::RomQuirk::Zoson;
        let header_mice = match device {
            0x24 if self.zoson_mouse => [None, Some(MouseKind::Subor)],
            0x27 => [None, Some(MouseKind::Subor)],
            0x28 => [Some(MouseKind::Subor24), None],
            0x29 => [Some(MouseKind::Snes), None],
            0x36 => [None, Some(MouseKind::Subor24)],
            0x40 => [None, Some(MouseKind::SuborPs2)],
            0x43 | 0x44 => [Some(MouseKind::Yuxing), None],
            0x46 => [None, Some(MouseKind::BbkPs2)],
            0x48 => [None, Some(MouseKind::Snes)],
            0 if cart.is_yuxing() => [Some(MouseKind::Yuxing), None],
            _ => [None, None],
        };
        let ports = [port1, port2];
        let mut free = [port1_free, port2_free];
        for (index, mouse) in self.mice.iter_mut().enumerate() {
            let selected = if ports[index] == "StandardPad" {
                header_mice[index]
            } else {
                MouseKind::selected(ports[index]).filter(|_| free[index])
            };
            if mouse.as_ref().map(|mouse| mouse.kind) != selected {
                *mouse = selected.map(Mouse::new);
            }
            free[index] &= mouse.is_none();
            let serial = match (ports[index], device, index) {
                ("VirtualBoyController", _, _) => Some(PadKind::VirtualBoy),
                ("SnesController", _, _) | ("StandardPad", 0x2b, _) => Some(PadKind::Snes),
                ("StandardPad", 0x32, 0) => Some(PadKind::Sudoku1),
                ("StandardPad", 0x32, _) => Some(PadKind::Sudoku2),
                ("StandardPad", 0x34, 0) => Some(PadKind::Casino),
                ("StandardPad", 0x34, _) => Some(PadKind::Disconnected),
                _ => None,
            }
            .filter(|_| free[index]);
            let slot = &mut self.snes_pads[index];
            if slot.as_ref().map(|pad| pad.kind) != serial {
                *slot = serial.map(|kind| {
                    let mut pad = SnesController::default();
                    pad.kind = kind;
                    pad
                });
            }
            free[index] &= self.snes_pads[index].is_none();
        }
        let [port1_free, port2_free] = free;
        self.arkanoid = [
            (port1_free && port1 == "Arkanoid").then(Arkanoid::default),
            (device == 0x0F && !manual2 || port2_free && port2 == "Arkanoid")
                .then(Arkanoid::default),
        ];
        if port1_free && port1 == "Zapper" {
            self.zapper = Some(Zapper::default());
            self.zapper_port = 0;
        } else if port2_free && port2 == "Zapper" {
            self.zapper = Some(Zapper::default());
            self.zapper_port = 1;
        } else {
            self.zapper = None;
        }
    }

    fn tape_available(keyboard: Option<KeyboardKind>, id: u8) -> bool {
        keyboard.is_some_and(KeyboardKind::has_tape) || matches!(id, 0x11 | 0x20 | 0x30)
    }

    fn keyboard_kind(&self, id: u8, auto: bool) -> Option<KeyboardKind> {
        let kind = KeyboardKind::from_id(id);
        match self.board_keyboard {
            Some(KeyboardKind::Yuxing) if auto || id == ExpansionDevice::YuxingKeyboard as u8 => {
                self.board_keyboard
            }
            // Older Golden Key headers use the PEC-586 device number,
            // but its firmware scans the eleven-row keyboard.
            Some(KeyboardKind::Golden) if auto && matches!(id, 0 | 1 | 0x24) => self.board_keyboard,
            Some(KeyboardKind::Asder | KeyboardKind::LittleCom)
                if (auto && id <= 1) || kind == Some(KeyboardKind::Subor) => self.board_keyboard,
            _ => kind,
        }
    }

    pub(crate) fn select_pc95_row(&mut self, value: u8) {
        if let Some(keyboard) = &mut self.expansion.keyboard {
            keyboard.select_pc95_row(value);
        }
    }

    pub(crate) fn pc95_data(&self) -> u8 {
        self.expansion.keyboard.as_ref().map_or(0xff, Keyboard::pc95_data)
    }

    pub(crate) fn select_yuxing_rows(&mut self, high: bool, value: u8) {
        if let Some(keyboard) = &mut self.expansion.keyboard {
            keyboard.select_yuxing_rows(high, value);
        }
    }

    pub(crate) fn yuxing_data(&self, extended: bool) -> u8 {
        self.expansion.keyboard.as_ref().map_or(0, |keyboard| keyboard.yuxing_data(extended))
    }

    pub(crate) fn has_pc95_keyboard(&self) -> bool {
        self.expansion.keyboard.as_ref().is_some_and(Keyboard::pc95)
    }

    pub(crate) fn has_yuxing_keyboard(&self) -> bool {
        self.expansion.keyboard.as_ref().is_some_and(|k| k.kind == KeyboardKind::Yuxing)
    }

    pub fn has_keyboard(&self) -> bool {
        self.at_keyboard.is_some() || self.expansion.keyboard.is_some()
    }

    pub fn keyboard_device(&self) -> Option<ExpansionDevice> {
        if self.at_keyboard.is_some() {
            return Some(ExpansionDevice::Um6578Keyboard);
        }
        Some(match self.expansion.keyboard.as_ref()?.kind {
            KeyboardKind::FamilyBasic => ExpansionDevice::FamilyBasicKeyboard,
            KeyboardKind::Asder | KeyboardKind::LittleCom | KeyboardKind::Subor => {
                ExpansionDevice::SuborKeyboard
            }
            KeyboardKind::Pec586 => ExpansionDevice::Pec586Keyboard,
            KeyboardKind::Bit79 => ExpansionDevice::Bit79Keyboard,
            KeyboardKind::Golden => ExpansionDevice::GoldenKeyboard,
            KeyboardKind::Kingwon => ExpansionDevice::KingwonKeyboard,
            KeyboardKind::Yuxing => ExpansionDevice::YuxingKeyboard,
        })
    }

    /// Whether the primary pointer drives a connected light sensor.
    pub fn has_light_gun(&self) -> bool {
        self.zapper.is_some()
            || self.vs_zapper.is_some()
            || self.header_zappers.iter().any(Option::is_some)
            || self.bandai_hyper_shot.is_some()
            || self.expansion.city_patrolman.is_some()
    }

    /// Resolved serial mice after applying header defaults and manual overrides.
    pub fn mouse_ports(&self) -> [Option<MouseKind>; 2] {
        self.mice.each_ref().map(|mouse| mouse.as_ref().map(|m| m.kind))
    }

    pub fn has_mouse(&self) -> bool {
        self.vt_mouse.is_some()
            || self.um_mouse.is_some()
            || self.mice.iter().any(Option::is_some)
            || self.expansion_device() == Some(ExpansionDevice::HoriTrack)
    }

    pub fn expansion_device(&self) -> Option<ExpansionDevice> {
        if self.um_mouse.as_ref().is_some_and(|m| m.ps2) {
            Some(ExpansionDevice::Um6578Mouse)
        } else if self.expansion.barcode.is_some() {
            Some(ExpansionDevice::BarcodeBattler)
        } else if self.expansion.city_patrolman.is_some() {
            Some(ExpansionDevice::CityPatrolmanLightgun)
        } else {
            self.expansion.classic.as_ref().map(ClassicController::device)
                .or_else(|| self.expansion.storage.device()).or_else(|| self.keyboard_device())
        }
    }

    /// True when the active expansion-port wiring matches `expansion` resolved
    /// against `cart_input_device`.
    pub fn matches_expansion_config(
        &self,
        cart_input_device: u8,
        expansion: ExpansionDevice,
    ) -> bool {
        let expansion_auto = expansion == ExpansionDevice::Auto;
        let exp_id = if expansion_auto {
            cart_input_device
        } else {
            expansion as u8
        };
        let keyboard = self.keyboard_kind(exp_id, expansion_auto);
        let expected_storage = match exp_id {
            0x21 => Some(ExpansionDevice::AsciiTurboFile),
            0x22 => Some(ExpansionDevice::BattleBox),
            _ => None,
        };
        self.expansion_auto == expansion_auto
            && self.um_mouse.as_ref().map(|m| m.ps2)
                == (self.has_at_port && matches!(exp_id, 0x41 | 0x42)).then_some(exp_id == 0x42)
            && self.at_keyboard.is_some()
                == (self.has_at_port && exp_id == ExpansionDevice::Um6578Keyboard as u8)
            && self.header_famicom_four_player == (exp_id == 0x03)
            && self.expansion.pinball.is_some() == (exp_id == 0x33)
            && self.family_trainer.is_some() == matches!(exp_id, 0x0D..=0x0E)
            && self.famicom_arkanoid[0].is_some() == matches!(exp_id, 0x10..=0x11)
            && self.famicom_arkanoid[1].is_some() == (exp_id == 0x11)
            && self.oeka_tablet.is_some() == (exp_id == 0x17)
            && self.bandai_hyper_shot.is_some() == (exp_id == 0x0A)
            && self.expansion.keyboard.as_ref().map(|k| k.kind) == keyboard
            && self.expansion.sharp_c1 == (exp_id == 0x30)
            && self.expansion.tape_available == Self::tape_available(keyboard, exp_id)
            && self.expansion.classic.as_ref().map(|c| c.device() as u8)
                == ClassicController::from_id(exp_id).map(|c| c.device() as u8)
            && self.expansion.barcode.is_some() == (exp_id == 0x18)
            && self.expansion.city_patrolman.is_some() == (exp_id == 0x2f)
            && self.expansion.storage.device() == expected_storage
    }

    pub fn snes_ports(&self) -> [bool; 2] {
        self.snes_pads.each_ref().map(|slot| {
            slot.as_ref()
                .is_some_and(|pad| matches!(pad.kind, PadKind::Snes | PadKind::VirtualBoy))
        })
    }

    pub(crate) fn casino_iop3(&self) -> Option<u8> {
        if self.snes_pads[0].as_ref()?.kind != PadKind::Casino
            || self.snes_pads[1].as_ref()?.kind != PadKind::Disconnected
        {
            return None;
        }
        // Buttons 3, 6, 5 and 4 drive IOP3, active low.
        let buttons = self.controller2.live_state();
        let lines = (buttons & 5) | ((buttons & 2) << 2) | ((buttons & 8) >> 2);
        Some(!lines << 4)
    }

    /// Extra SNES buttons (A, X, L, R in bits 0–3); the low byte comes from the pad.
    /// Virtual Boy uses bits 0–5 for right-pad Right/Up, L, R and right-pad Down/Left.
    pub fn set_snes_buttons(&mut self, extra: [u8; 2]) {
        for (controller, buttons) in self.snes_pads.iter_mut().zip(extra) {
            if let Some(controller) = controller {
                controller.set_extra(buttons);
            }
        }
    }

    pub(crate) fn has_barcode_reader(&self) -> bool {
        self.expansion.barcode.is_some()
    }

    pub(crate) fn set_barcode(&mut self, code: &str) -> bool {
        self.expansion.barcode.as_mut().is_some_and(|reader| reader.set_barcode(code))
    }

    pub(crate) fn has_peripheral_storage(&self) -> bool {
        self.expansion.storage.has_memory()
    }

    pub(crate) fn save_peripheral_storage(&self, cart: &CartData) -> crate::error::EmuResult<()> {
        self.expansion.storage.flush(cart)
    }

    pub fn set_keyboard(&mut self, keys: KeyboardState) {
        if let Some(keyboard) = &mut self.at_keyboard {
            keyboard.update(keys);
        }
        if let Some(keyboard) = &mut self.expansion.keyboard {
            keyboard.update(keys);
        }
        if let Some(controller) = &mut self.expansion.classic {
            controller.set_keys(keys);
        }
    }

    pub fn set_mouse(&mut self, dx: i32, dy: i32, left: bool, right: bool) {
        if let Some([x, y, button]) = &mut self.vt_mouse {
            *x = dx.saturating_add(i32::from(*x)).clamp(0, 255) as u8;
            *y = dy.saturating_add(i32::from(*y)).clamp(0, 255) as u8;
            *button = u8::from(left) << 7;
        }
        if let Some(mouse) = &mut self.um_mouse {
            mouse.update(dx, dy, left, right);
        }
        for (port, mouse) in self.mice.iter_mut().enumerate() {
            let Some(mouse) = mouse else { continue };
            if self.zoson_mouse && port == 1 && mouse.kind == MouseKind::Subor {
                // G2002 reports up and left as positive, vertical axis first.
                mouse.update(dy.saturating_neg(), dx.saturating_neg(), left, right);
            } else {
                mouse.update(dx, dy, left, right);
            }
        }
        if let Some(controller) = &mut self.expansion.classic {
            controller.set_mouse(dx, dy, left, right);
        }
        if let Some(gun) = &mut self.expansion.city_patrolman {
            gun.set_reload(right);
        }
    }

    pub fn has_tape(&self) -> bool {
        self.expansion.tape_available
    }

    pub(crate) fn tape_in(&self) -> bool {
        self.expansion.tape.signal()
    }

    pub fn tape_status(&self) -> TapeStatus {
        self.expansion.tape.status
    }

    pub(crate) fn recording_tape(&self) -> Option<&TapeImage> {
        self.expansion.tape.recording()
    }

    pub(crate) fn play_tape(&mut self, image: TapeImage) {
        self.expansion.tape.play(image);
    }

    pub(crate) fn record_tape(&mut self) {
        self.expansion.tape.record();
    }

    pub(crate) fn stop_tape(&mut self) -> Option<TapeImage> {
        self.expansion.tape.stop()
    }

    pub(crate) fn preserve_media(&mut self, old: Self) {
        self.expansion.tape = old.expansion.tape;
        self.expansion.storage = old.expansion.storage;
        self.expansion.storage.reset();
    }

    pub(crate) fn tick_peripherals(&mut self, machine: crate::machine::Machine) {
        if let Some(mouse) = &mut self.mice[1] {
            mouse.tick_ps2();
        }
        if self.has_tape() {
            self.expansion.tape_tick(machine);
        }
        if let Some(barcode) = &mut self.expansion.barcode {
            barcode.tick(machine);
        }
        if let Some(device) = &mut self.expansion.pinball {
            device.queued_cycles = device.queued_cycles.saturating_sub(1);
        }
        if let Some(gun) = &mut self.expansion.city_patrolman {
            gun.tick();
        }
    }

    fn read_expansion(&mut self, port: usize, mut value: u8) -> u8 {
        if let Some(keyboard) = &mut self.expansion.keyboard {
            value |= keyboard.read(port);
            if port == 1 && matches!(keyboard.kind, KeyboardKind::Pec586 | KeyboardKind::Golden) {
                // Both variants of the serial keyboard input circuit exist.
                // D1 and D6 carry the same sample on the combined connector.
                value = (value & !0x40) | ((value & 2) << 5);
            }
        }
        let lines = self.expansion.lines;
        if let Some(controller) = &mut self.expansion.classic {
            value |= controller.read(port, lines, [self.controller1.live_state(), self.controller2.live_state()]);
        }
        if port == 1 {
            value |= self.expansion.storage.read(lines);
            if let Some(barcode) = &self.expansion.barcode {
                value |= barcode.read();
            }
        } else if lines & 2 != 0 {
            if let Some(gun) = &mut self.expansion.city_patrolman {
                value = (value & !3) | gun.read();
            }
        }
        let (mask, tape) = self.expansion.tape_read(port);
        (value & !mask) | tape
    }

    /// Controller mode after applying the cartridge's adapter selection.
    pub fn effective_controller_mode(&self) -> ControllerMode {
        if self.header_famicom_four_player {
            ControllerMode::FamicomFourPlayer
        } else if !self.expansion_auto && self.controller_mode == ControllerMode::FamicomFourPlayer {
            ControllerMode::Famicom
        } else {
            self.controller_mode
        }
    }

    /// Whether the cartridge has two independently aimed peripherals.
    pub fn has_dual_pointers(&self) -> bool {
        self.header_zappers[0].is_some() || self.famicom_arkanoid[1].is_some()
    }

    /// Updates the first or second pointer-controlled device.
    pub fn set_pointer(&mut self, player: usize, x: i32, y: i32, trigger: bool) {
        let pointer = Zapper::new(x, y, trigger);
        if player == 0 {
            if let Some(gun) = &mut self.expansion.city_patrolman {
                gun.aim(x, y, trigger);
            }
            if let Some(vs) = &mut self.vs_zapper {
                vs.gun = pointer.clone();
            }
            if let Some(zapper) = &mut self.zapper {
                *zapper = pointer.clone();
            }
            for paddle in self.arkanoid.iter_mut().flatten() {
                paddle.aim_x = x;
                paddle.button = trigger;
            }
            if let Some(tablet) = &mut self.oeka_tablet {
                tablet.aim_x = x;
                tablet.aim_y = y;
                tablet.click = trigger;
            }
            if let Some(hyper) = &mut self.bandai_hyper_shot {
                hyper.set_aim_x(x);
                hyper.set_aim_y(y);
                hyper.fire = trigger;
            }
        }
        let gun = match (player, self.header_zappers[0].is_some()) {
            (0, true) => self.header_zappers[0].as_mut(),
            (0, false) | (1, true) => self.header_zappers[1].as_mut(),
            _ => None,
        };
        if let Some(zapper) = gun {
            *zapper = pointer;
        }
        if let Some(paddle) = self.famicom_arkanoid.get_mut(player).and_then(Option::as_mut) {
            if x >= 0 {
                paddle.aim_x = x;
            }
            paddle.button = trigger;
        }
    }

    /// Updates either twelve-button mat connected to the console.
    pub fn set_mat_buttons(&mut self, buttons: u16) {
        if let Some(pad) = &mut self.power_pad {
            pad.set_buttons(buttons);
        }
        if let Some(trainer) = &mut self.family_trainer {
            trainer.set_buttons(buttons);
        }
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

    /// VS System `$4016` status lines: service button (D2), DIP 0..1 (D3..D4),
    /// coin slot 1 (D5), and coin slot 2 (D6).
    fn vs_4016_flags(&self, cart: &CartData) -> u8 {
        let mut flags = 0u8;
        if self.vs_service {
            flags |= 0x04;
        }
        flags |= (cart.dip_switch & 0x03) << 3;
        if self.vs_coin {
            flags |= 0x20;
        }
        if self.vs_coin2 {
            flags |= 0x40;
        }
        flags
    }

    pub(crate) fn save_replay(&self, w: &mut crate::savestate::StateWriter) {
        let (a, b) = self.four_score_indices();
        w.write_u8(a as u8);
        w.write_u8(b as u8);
        let state = self.snapshot_expansion_transient();
        let (x, y, data) = state.oeka.unwrap_or_default();
        w.write_bool(x);
        w.write_bool(y);
        w.write_u32(data);
        let (shift, strobe) = state.hyper.unwrap_or_default();
        w.write_u8(shift);
        w.write_bool(strobe);
    }

    pub(crate) fn load_replay(&mut self, r: &mut crate::savestate::StateReader<'_>) -> crate::error::EmuResult<()> {
        self.set_four_score_indices((usize::from(r.read_u8()?), usize::from(r.read_u8()?)));
        self.restore_expansion_transient(ExpansionTransientSnapshot {
            oeka: Some((r.read_bool()?, r.read_bool()?, r.read_u32()?)),
            hyper: Some((r.read_u8()?, r.read_bool()?)),
        });
        Ok(())
    }

    pub(crate) fn four_score_indices(&self) -> (usize, usize) {
        (self.fs_index1, self.fs_index2)
    }

    pub(crate) fn set_four_score_indices(&mut self, indices: (usize, usize)) {
        self.fs_index1 = indices.0;
        self.fs_index2 = indices.1;
    }

    pub(crate) fn mark_polled(&mut self) {
        self.input_polled = true;
    }

    pub(crate) fn finish_frame(&mut self) {
        if !self.input_polled {
            self.lag_count = self.lag_count.saturating_add(1);
            self.last_frame_lagged = true;
        } else {
            self.last_frame_lagged = false;
        }
        self.input_polled = false;
    }

    pub(crate) fn clear_frame_poll(&mut self) {
        self.input_polled = false;
    }

    pub fn lag_count(&self) -> u64 {
        self.lag_count
    }

    pub fn last_frame_lagged(&self) -> bool {
        self.last_frame_lagged
    }

    pub fn reset_lag_count(&mut self) {
        self.lag_count = 0;
    }

    pub(crate) fn lag_state(&self) -> (u64, bool, bool) {
        (self.lag_count, self.last_frame_lagged, self.input_polled)
    }

    pub(crate) fn set_lag_state(&mut self, (count, lagged, polled): (u64, bool, bool)) {
        self.lag_count = count;
        self.last_frame_lagged = lagged;
        self.input_polled = polled;
    }

    pub(crate) fn snapshot_expansion_transient(&self) -> ExpansionTransientSnapshot {
        ExpansionTransientSnapshot {
            oeka: self.oeka_tablet.as_ref().map(|d| d.snapshot_state()),
            hyper: self.bandai_hyper_shot.as_ref().map(|d| d.snapshot_state()),
        }
    }

    pub(crate) fn restore_expansion_transient(&mut self, state: ExpansionTransientSnapshot) {
        if let (Some(d), Some(s)) = (self.oeka_tablet.as_mut(), state.oeka) {
            d.restore_state(s);
        }
        if let (Some(d), Some(s)) = (self.bandai_hyper_shot.as_mut(), state.hyper) {
            d.restore_state(s);
        }
    }

    /// `$4016` read.
    pub fn read_4016(&mut self, open_bus: u8, cart: &CartData, scanline: i32, framebuffer: &[u32]) -> u8 {
        if let Some(device) = &mut self.expansion.pinball {
            return (open_bus & 0xe0) | device.read_plunger(self.controller1.live_state());
        }
        let mut v;
        let vs = Self::vs_system(cart);
        let mode = self.effective_controller_mode();
        if let Some(zapper) = self.vs_zapper.as_mut() {
            let v = (zapper.read(self.controller_strobing) & 0x01) | self.vs_4016_flags(cart);
            return v;
        } else if vs {
            let v = (self.controller1.read(open_bus) & 0x01) | self.vs_4016_flags(cart);
            self.controller_strobed = false;
            return v;
        } else if let Some(zapper) = self.header_zappers[0].as_ref() {
            v = (open_bus & 0xE0) | zapper.read_lines(scanline, framebuffer);
        } else if let Some(mouse) = &mut self.mice[0] {
            v = (open_bus & 0xE0) | mouse.read(self.controller_strobing, self.expansion.lines);
        } else if let Some(controller) = &mut self.snes_pads[0] {
            v = (open_bus & 0xe0) | controller.read(self.controller_strobing, self.controller1.live_state());
        } else if mode == ControllerMode::FourScore {
            v = self.read_four_score(0, open_bus);
        } else if let Some(hyper) = self.bandai_hyper_shot.as_mut() {
            v = hyper.read_4016(open_bus);
        } else if let Some(paddle) = self.arkanoid[0].as_mut() {
            v = paddle.read(open_bus);
        } else if let Some(zapper) = self.zapper.as_ref().filter(|_| self.zapper_port == 0) {
            v = zapper.read(open_bus, scanline, framebuffer);
        } else {
            v = self.controller1.read(open_bus);
            if self.vs_coin {
                // Non-VS boards with a coin input (e.g., mapper 124) still use bit 5.
                v |= 0x20;
            }
            self.controller_strobed = false;
        }
        if mode == ControllerMode::FamicomFourPlayer {
            v |= self.controller3.read(0) << 1;
            self.controller_strobed = false;
        }
        if let Some(paddle) = &self.famicom_arkanoid[0] {
            v |= u8::from(paddle.button) << 1;
        }
        self.read_expansion(0, v)
    }

    /// `$4017` read.
    pub fn read_4017(&mut self, open_bus: u8, cart: &CartData, scanline: i32, framebuffer: &[u32]) -> u8 {
        if let Some(device) = &self.expansion.pinball {
            return (open_bus & 0xe0)
                | device.read_switches(self.expansion.lines, self.controller1.live_state());
        }
        if Self::vs_system(cart) {
            let v = (self.controller2.read(open_bus) & 0x01) | (cart.dip_switch & 0xFC);
            self.controller_strobed = false;
            return v;
        }
        let mut v;
        let mode = self.effective_controller_mode();
        let expansion_zapper = cart.input_device == 0x08
            && matches!(mode, ControllerMode::Famicom | ControllerMode::FamicomFourPlayer);
        if let Some(pad) = self.power_pad.as_mut() {
            v = (open_bus & 0xE0) | pad.read_4017();
        } else if let Some(zapper) = self.header_zappers[1].as_ref().filter(|_| !expansion_zapper) {
            v = (open_bus & 0xE0) | zapper.read_lines(scanline, framebuffer);
        } else if let Some(mouse) = &mut self.mice[1] {
            let bits = if self.zoson_mouse && mouse.kind == MouseKind::Subor {
                mouse.read_zoson()
            } else {
                mouse.read(self.controller_strobing, self.expansion.lines)
            };
            v = (open_bus & 0xE0) | bits;
        } else if let Some(controller) = &mut self.snes_pads[1] {
            v = (open_bus & 0xe0) | controller.read(self.controller_strobing, self.controller2.live_state());
        } else if mode == ControllerMode::FourScore
            && (cart.input_device != 0x0F || self.arkanoid[1].is_none())
        {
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
                v = (v & 0x01) | (cart.dip_switch & 0xFC);
            }
            self.controller_strobed = false;
            if self.mic_active && !Self::vs_system(cart) {
                v &= 0xFB;
            }
        }
        if let Some(zapper) = self.header_zappers[1].as_ref().filter(|_| expansion_zapper && self.expansion_auto) {
            v |= zapper.read_lines(scanline, framebuffer);
        }
        if let Some(paddle) = &mut self.famicom_arkanoid[0] {
            v |= paddle.read() << 1;
        }
        if let Some(paddle) = &mut self.famicom_arkanoid[1] {
            v |= (paddle.read() << 4) | (u8::from(paddle.button) << 3);
        }
        if let Some(tablet) = self.oeka_tablet.as_ref() {
            v |= tablet.read_4017();
        }
        if let Some(trainer) = self.family_trainer.as_ref() {
            v |= trainer.read_4017();
        }
        if let Some(hyper) = self.bandai_hyper_shot.as_ref() {
            v |= hyper.read_4017(scanline, framebuffer);
        }
        if mode == ControllerMode::FamicomFourPlayer {
            v |= self.controller4.read(0) << 1;
            self.controller_strobed = false;
        }
        self.read_expansion(1, v)
    }

    /// `$4016` write: strobe latch plus all expansion-port side effects.
    pub fn write_strobe(&mut self, value: u8) {
        let was_strobing = self.controller_strobing;
        self.controller_strobing = (value & 1) != 0;
        for mouse in self.mice.iter_mut().flatten() {
            mouse.write(value, was_strobing);
        }
        if let Some(keyboard) = &mut self.expansion.keyboard {
            keyboard.write(value);
        }
        let previous = self.expansion.lines;
        self.expansion.lines = value & 7;
        if previous & !value & 4 != 0 {
            if let Some(device) = &mut self.expansion.pinball {
                device.push_byte();
            }
        }
        self.expansion.storage.write(value, previous);
        if let Some(controller) = &mut self.expansion.classic {
            controller.write(value, previous, self.controller1.live_state());
        }
        if let Some(gun) = &mut self.expansion.city_patrolman {
            gun.write();
        }
        if was_strobing && !self.controller_strobing {
            let buttons = [self.controller1.live_state(), self.controller2.live_state()];
            for (pad, buttons) in self.snes_pads.iter_mut().zip(buttons) {
                if let Some(pad) = pad {
                    pad.latch(buttons);
                }
            }
        }
        if !self.controller_strobing {
            self.controller_strobed = false;
        }
        for paddle in self.arkanoid.iter_mut().flatten() {
            paddle.write_strobe(value);
        }
        if self.controller_strobing && !was_strobing {
            for paddle in self.famicom_arkanoid.iter_mut().flatten() {
                paddle.latch();
            }
        }
        if let Some(pad) = &mut self.power_pad {
            pad.write(value);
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

    /// Samples VS Zapper light and trigger on the falling edge of OUT0.
    pub(crate) fn latch_light_gun(&mut self, value: u8, scanline: i32, framebuffer: &[u32]) {
        if self.controller_strobing && value & 1 == 0 {
            if let Some(zapper) = &mut self.vs_zapper {
                zapper.latch(scanline, framebuffer);
            }
        }
    }

    /// Controller shift processing — runs every APU (CPU) cycle while the
    /// strobe line is low; two reads on consecutive cycles do not shift.
    pub fn process_controller_shift(&mut self) {
        let expansion_pads = self.effective_controller_mode() == ControllerMode::FamicomFourPlayer;
        if self.controller_strobing {
            self.controller1.shift_counter = 0;
            self.controller2.shift_counter = 0;
            if expansion_pads {
                self.controller3.shift_counter = 0;
                self.controller4.shift_counter = 0;
            }
            return;
        }
        self.controller1.shift_tick();
        self.controller2.shift_tick();
        if expansion_pads {
            self.controller3.shift_tick();
            self.controller4.shift_tick();
        }
    }

    /// Controller strobe latch — runs on APU GET cycles.
    pub fn process_controller_strobe(&mut self) {
        if self.controller_strobing {
            if !self.controller_strobed {
                self.controller_strobed = true;
                self.controller1.latch_shift();
                self.controller2.latch_shift();
                if self.effective_controller_mode() == ControllerMode::FamicomFourPlayer {
                    self.controller3.latch_shift();
                    self.controller4.latch_shift();
                }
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
        let mut ctrl = if let Some(mouse) = &mut self.mice[port] {
            (external_bus & 0xe0) | mouse.read(self.controller_strobing, self.expansion.lines)
        } else if let Some(controller) = &mut self.snes_pads[port] {
            (external_bus & 0xe0) | controller.read(self.controller_strobing, pad.live_state())
        } else {
            pad.read(external_bus)
        };
        if self.effective_controller_mode() == ControllerMode::FamicomFourPlayer {
            let expansion = if port == 0 {
                &mut self.controller3
            } else {
                &mut self.controller4
            };
            ctrl |= expansion.read(0) << 1;
        }
        self.controller_strobed = false;
        self.read_expansion(port, ctrl)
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

fn connect<T: Default>(device: &mut Option<T>, attached: bool) {
    if attached {
        device.get_or_insert_with(T::default);
    } else {
        *device = None;
    }
}
