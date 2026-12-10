//! Specialized controllers on the Famicom expansion connector.

use super::{ExpansionDevice, Key, KeyboardState};
use crate::error::{EmuError, EmuResult};
use crate::machine::Machine;
use crate::savestate::{StateReader, StateWriter};

use ExpansionDevice::{
    ExcitingBoxing, FcnsController, HoriTrack, JissenMahjong, KonamiHyperShot, Pachinko, PartyTap,
    PokkunMoguraa, TopRider,
};
use Key::*;

impl ExpansionDevice {
    /// Host keys used by the dedicated buttons in addition to gamepad input.
    pub fn controller_keys(self) -> &'static [Key] {
        match self {
            JissenMahjong => &[
                A, B, C, D, E, F, G, H, I, J, K, L, M, N, Space, Enter, Num1, Num2, Num3, Num4,
                Num5,
            ],
            PartyTap => &[Num1, Num2, Num3, Num4, Num5, Num6],
            ExcitingBoxing => &[Q, Right, Left, E, A, S, D, W],
            PokkunMoguraa => &[Num1, Num2, Num3, Num4, Q, W, E, R, A, S, D, F],
            FcnsController => &[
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
                NumpadMultiply,
                NumpadDivide,
                Dot,
                C,
                Esc,
            ],
            TopRider => &[Z, X, C, Down, Up, V, A, S],
            _ => &[],
        }
    }
}

/// Most expansion controllers are a live button matrix or an OUT0-latched
/// serial report. They share the output pins with the standard pads.
#[derive(Clone, Debug)]
pub(super) struct ClassicController {
    device: ExpansionDevice,
    buttons: u32,
    report: u32,
    dial: u8,
    tracker_dx: i32,
    tracker_dy: i32,
    tracker_buttons: u8,
}

impl ClassicController {
    pub(super) fn from_id(id: u8) -> Option<Self> {
        Some(Self {
            device: match id {
                0x12 => KonamiHyperShot,
                0x13 => Pachinko,
                0x14 => ExcitingBoxing,
                0x15 => JissenMahjong,
                0x16 => PartyTap,
                0x1a => PokkunMoguraa,
                0x1b => TopRider,
                0x3b => FcnsController,
                0x50 => HoriTrack,
                _ => return None,
            },
            buttons: 0,
            report: 0,
            dial: 0,
            tracker_dx: 0,
            tracker_dy: 0,
            tracker_buttons: 0,
        })
    }

    pub(super) fn device(&self) -> ExpansionDevice {
        self.device
    }

    pub(super) fn set_keys(&mut self, keys: KeyboardState) {
        self.buttons = self
            .device
            .controller_keys()
            .iter()
            .enumerate()
            .fold(0, |bits, (i, &key)| {
                bits | (u32::from(keys.contains(key)) << i)
            });
    }

    pub(super) fn set_mouse(&mut self, dx: i32, dy: i32, left: bool, right: bool) {
        match self.device {
            Pachinko => {
                self.dial = if left && !right {
                    self.dial.saturating_add(1).min(99)
                } else {
                    self.dial.saturating_sub(1)
                };
            }
            HoriTrack => {
                self.tracker_dx = self.tracker_dx.saturating_add(dx);
                self.tracker_dy = self.tracker_dy.saturating_add(dy);
                self.tracker_buttons = u8::from(left) | (u8::from(right) << 1);
            }
            _ => {}
        }
    }

    fn latch(&mut self, lines: u8, pad: u8) {
        self.report = match self.device {
            JissenMahjong => match (lines >> 1) & 3 {
                1 => u32::from(((self.buttons >> 8) as u8).reverse_bits()) & 0xfc,
                2 => u32::from((self.buttons as u8).reverse_bits()),
                3 => u32::from(((self.buttons >> 14) as u8 & 0x7f).reverse_bits()),
                _ => 0,
            },
            PartyTap => self.buttons & 0x3f | (5 << 6),
            Pachinko => 0xffff_0000 | (u32::from(!self.dial.reverse_bits()) << 8) | u32::from(pad),
            HoriTrack => {
                let dx = self.tracker_dx.clamp(-8, 7);
                let dy = self.tracker_dy.clamp(-8, 7);
                self.tracker_dx -= dx;
                self.tracker_dy -= dy;
                let axis = |delta: i32| u32::from(!(delta as u8).reverse_bits() >> 4);
                0xff09_0000
                    | (axis(dx) << 12)
                    | (axis(dy) << 8)
                    | u32::from(pad | self.tracker_buttons)
            }
            FcnsController => {
                let keypad = (self.buttons & 0x3fff) | (self.buttons & 0x4000) << 1;
                0xff00_0000 | (keypad << 8) | u32::from(pad)
            }
            TopRider => self.top_rider_report(pad),
            PokkunMoguraa => self.buttons,
            _ => 0,
        };
    }

    fn top_rider_report(&self, pad: u8) -> u32 {
        let throttle = match (self.buttons & 7, pad & 3) {
            (buttons, _) if buttons & 4 != 0 => 1,
            (buttons, p) if buttons & 2 != 0 || p & 1 != 0 => 1 << 4,
            (buttons, _) if buttons & 1 != 0 => 1 << 5,
            _ => 0,
        };
        let start_select = (pad & 8) << 3 | (pad & 4) << 5;
        let brake = self.buttons & 8 != 0 || pad & 0x22 != 0;
        let controls = (self.buttons & 0x10) << 2 // high gear
            | (self.buttons & 0x20) << 2 // wheelie
            | (self.buttons & 0x40) >> 4 // tilt left
            | (self.buttons & 0x80) >> 6 // tilt right
            | u32::from(pad & 0x40) >> 2 // turn left
            | u32::from(pad & 0x80) >> 4 // turn right
            | u32::from(brake) << 5;
        (controls << 8) | u32::from(throttle | start_select)
    }

    pub(super) fn write(&mut self, lines: u8, previous: u8, pad: u8) {
        if self.device == PokkunMoguraa || previous & 1 != 0 && lines & 1 == 0 {
            self.latch(lines, pad);
        }
    }

    pub(super) fn read(&mut self, port: usize, lines: u8, pads: [u8; 2]) -> u8 {
        let strobing = lines & 1 != 0;
        match (port, self.device) {
            (1, KonamiHyperShot) => {
                // On each pad B runs and A jumps.
                let p1 = if lines & 4 == 0 {
                    (pads[0] & 1) << 2 | pads[0] & 2
                } else {
                    0
                };
                let p2 = if lines & 2 == 0 {
                    (pads[1] & 1) << 4 | (pads[1] & 2) << 2
                } else {
                    0
                };
                p1 | p2
            }
            (1, ExcitingBoxing) => ((!self.buttons >> ((lines & 2) * 2)) as u8 & 0xf) << 1,
            (1, PokkunMoguraa) => {
                let hits = match !lines & 7 {
                    rows if rows & 1 != 0 => self.report >> 8,
                    rows if rows & 2 != 0 => self.report >> 4,
                    rows if rows & 4 != 0 => self.report,
                    _ => 0,
                };
                ((!hits as u8) & 0xf) << 1
            }
            (1, PartyTap) => {
                if strobing {
                    return (self.buttons as u8 & 7) << 2;
                }
                if self.report < 8 {
                    return 0x14;
                }
                let bits = (self.report as u8 & 7) << 2;
                self.report >>= 3;
                bits
            }
            (1, TopRider) => {
                if strobing {
                    let data = self.top_rider_report(pads[0]);
                    return ((data as u8 & 1) << 3) | ((data >> 4) as u8 & 0x10);
                }
                let data = self.report;
                self.report = (data >> 1) & 0x7f7f;
                ((data as u8 & 1) << 3) | ((data >> 4) as u8 & 0x10)
            }
            (0, Pachinko | HoriTrack | FcnsController) => {
                if strobing {
                    return ((pads[0] | self.tracker_buttons) & 1) << 1;
                }
                let bit = (self.report as u8 & 1) << 1;
                self.report = (self.report >> 1) | 0x8000_0000;
                bit
            }
            (1, JissenMahjong) => {
                if strobing {
                    self.latch(lines, pads[0]);
                }
                let bit = (self.report as u8 & 1) << 1;
                self.report >>= 1;
                bit
            }
            _ => 0,
        }
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.device as u8);
        w.write_u32(self.buttons);
        w.write_u32(self.report);
        match self.device {
            Pachinko => w.write_u8(self.dial),
            HoriTrack => {
                w.write_i32(self.tracker_dx);
                w.write_i32(self.tracker_dy);
                w.write_u8(self.tracker_buttons);
            }
            _ => {}
        }
    }

    pub(super) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let mut controller = Self::from_id(r.read_u8()?)
            .ok_or_else(|| EmuError::corrupt_state("Unknown classic expansion controller."))?;
        controller.buttons = r.read_u32()?;
        controller.report = r.read_u32()?;
        match controller.device {
            Pachinko => controller.dial = r.read_u8()?,
            HoriTrack => {
                controller.tracker_dx = r.read_i32()?;
                controller.tracker_dy = r.read_i32()?;
                controller.tracker_buttons = r.read_u8()?;
            }
            _ => {}
        }
        if controller.dial > 99 || controller.tracker_buttons > 3 {
            return Err(EmuError::corrupt_state(
                "Invalid expansion controller position.",
            ));
        }
        Ok(controller)
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct BarcodeBattler {
    transfer: Option<BarcodeTransfer>,
}

const BARCODE_BYTES: usize = 20;
const BARCODE_BITS: u8 = BARCODE_BYTES as u8 * 10;

#[derive(Clone, Debug)]
struct BarcodeTransfer {
    bytes: [u8; BARCODE_BYTES],
    bit: u8,
    phase: u32,
}

impl BarcodeBattler {
    pub(super) fn set_barcode(&mut self, code: &str) -> bool {
        if !matches!(code.len(), 8 | 13) || !code.bytes().all(|digit| digit.is_ascii_digit()) {
            return false;
        }
        let mut bytes = [b' '; BARCODE_BYTES];
        bytes[13 - code.len()..13].copy_from_slice(code.as_bytes());
        bytes[13..].copy_from_slice(b"EPOCH\r\n");
        self.transfer = Some(BarcodeTransfer {
            bytes,
            bit: 0,
            phase: 0,
        });
        true
    }

    pub(super) fn tick(&mut self, machine: Machine) {
        let Some(transfer) = &mut self.transfer else {
            return;
        };
        let cpu_rate = (machine.cpu_rate() * 2.0) as u32;
        transfer.phase += 2 * 1200;
        if transfer.phase >= cpu_rate {
            transfer.phase -= cpu_rate;
            transfer.bit += 1;
            if transfer.bit == BARCODE_BITS {
                self.transfer = None;
            }
        }
    }

    pub(super) fn read(&self) -> u8 {
        let Some(transfer) = &self.transfer else {
            return 0;
        };
        match transfer.bit % 10 {
            0 => 4,
            9 => 0,
            bit => ((!transfer.bytes[usize::from(transfer.bit / 10)] >> (bit - 1)) & 1) << 2,
        }
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_bool(self.transfer.is_some());
        if let Some(transfer) = &self.transfer {
            w.write_bytes(&transfer.bytes);
            w.write_u8(transfer.bit);
            w.write_u32(transfer.phase);
        }
    }

    pub(super) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let transfer = if r.read_bool()? {
            let mut bytes = [0; BARCODE_BYTES];
            bytes.copy_from_slice(r.read_bytes(BARCODE_BYTES)?);
            let bit = r.read_u8()?;
            let phase = r.read_u32()?;
            if bit >= BARCODE_BITS || phase >= (Machine::Ntsc.cpu_rate() * 2.0) as u32 {
                return Err(EmuError::corrupt_state(
                    "Invalid Barcode Battler serial position.",
                ));
            }
            Some(BarcodeTransfer { bytes, bit, phase })
        } else {
            None
        };
        Ok(Self { transfer })
    }
}

/// Two data lines carry the interleaved X/Y coordinates and gun status.
#[derive(Clone, Debug)]
pub(super) struct CityPatrolmanLightgun {
    x: u8,
    y: u8,
    trigger: bool,
    reload: bool,
    elapsed: u16,
    report: u32,
}

impl Default for CityPatrolmanLightgun {
    fn default() -> Self {
        Self {
            x: 255,
            y: 255,
            trigger: false,
            reload: false,
            elapsed: 0,
            report: 0,
        }
    }
}

impl CityPatrolmanLightgun {
    const SAMPLE_CYCLES: u16 = 8192;

    pub(super) fn aim(&mut self, x: i32, y: i32, trigger: bool) {
        (self.x, self.y) = if (0..=255).contains(&x) && (8..=239).contains(&y) {
            (x as u8, (y - 8) as u8)
        } else {
            (255, 255)
        };
        self.trigger = trigger;
    }

    pub(super) fn set_reload(&mut self, pressed: bool) {
        self.reload = pressed;
    }

    pub(super) fn tick(&mut self) {
        self.elapsed = (self.elapsed + 1).min(Self::SAMPLE_CYCLES);
    }

    pub(super) fn write(&mut self) {
        if self.elapsed < Self::SAMPLE_CYCLES {
            return;
        }
        self.elapsed = 0;
        self.report = u32::from(self.trigger) << 16
            | u32::from(self.reload) << 17
            | u32::from(self.x != 255 && self.y != 255) << 18;
        for i in 0..8 {
            let pair = (self.x >> i & 1) | ((self.y >> i & 1) << 1);
            self.report |= u32::from(pair) << (2 * i);
        }
    }

    pub(super) fn read(&mut self) -> u8 {
        let pair = self.report as u8 & 3;
        self.report >>= 2;
        pair
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.x);
        w.write_u8(self.y);
        w.write_bool(self.trigger);
        w.write_bool(self.reload);
        w.write_u16(self.elapsed);
        w.write_u32(self.report);
    }

    pub(super) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let gun = Self {
            x: r.read_u8()?,
            y: r.read_u8()?,
            trigger: r.read_bool()?,
            reload: r.read_bool()?,
            elapsed: r.read_u16()?,
            report: r.read_u32()?,
        };
        if gun.elapsed > Self::SAMPLE_CYCLES || gun.report >= 1 << 19 {
            return Err(EmuError::corrupt_state(
                "Invalid City Patrolman lightgun state.",
            ));
        }
        Ok(gun)
    }
}
