//! Microsoft serial mouse on the second port or a PS/2 mouse on the AT port.
use crate::{
    error::EmuResult,
    machine::Machine,
    savestate::{StateReader, StateWriter},
    EmuError,
};
use std::collections::VecDeque;

// Microsoft M3 identification followed by the 7-bit PnP descriptor.
const SERIAL_ID: &[u8] = &[
    0x4d, 0x33, 8, 1, 0x24, 0x28, 0x34, 0x2b, 16, 16, 16, 17, 0x3c, 0x3c, 0x2d, 0x2f, 0x35, 0x33,
    0x25, 0x3c, 0x30, 0x2e, 0x30, 16, 0x26, 16, 0x23, 0x19, 0x12, 9,
];

#[derive(Clone, Debug)]
pub(crate) struct UmMouse {
    pub ps2: bool,
    pub control: u8,
    pub data: u8,
    pub output: u8,
    pub irq: bool,
    serial_enable: bool,
    enabled: bool,
    remote: bool,
    rate: u8,
    resolution: u8,
    scale: bool,
    command: u8,
    last: u8,
    buttons: u8,
    previous: u8,
    dx: i32,
    dy: i32,
    scan: u32,
    ticks: u32,
    sending: bool,
    queue: VecDeque<u8>,
}
impl UmMouse {
    pub fn new(ps2: bool) -> Self {
        Self {
            ps2,
            control: if ps2 { 128 } else { 0 },
            data: 0xff,
            output: 0,
            irq: false,
            serial_enable: false,
            enabled: false,
            remote: false,
            rate: if ps2 { 100 } else { 30 },
            resolution: 2,
            scale: false,
            command: 0,
            last: 0xfe,
            buttons: 0,
            previous: 0,
            dx: 0,
            dy: 0,
            scan: 0,
            ticks: 0,
            sending: false,
            queue: VecDeque::new(),
        }
    }
    pub fn mask(&self) -> u8 {
        if self.ps2 {
            0x20
        } else {
            0x40
        }
    }
    pub(super) fn update(&mut self, dx: i32, dy: i32, left: bool, right: bool) {
        self.buttons = u8::from(left) | (u8::from(right) << 1);
        if self.enabled || self.remote {
            self.dx = self.dx.saturating_add(dx);
            self.dy = self.dy.saturating_add(dy);
        }
    }
    pub fn modem(&mut self, val: u8) {
        if self.ps2 {
            return;
        }
        let on = val & 2 != 0;
        if on && !self.serial_enable {
            self.queue.clear();
            self.queue.extend(SERIAL_ID);
            self.enabled = true;
            self.scan = 0;
            self.ticks = 0;
        }
        self.serial_enable = on;
    }
    pub fn set_control(&mut self, val: u8) {
        if !self.ps2 {
            self.control = val;
            return;
        }
        let old = self.control;
        self.control = val & 0x85;
        if (old ^ val) & 0x81 != 0 {
            self.sending = old & 128 == 0 && val & 0x81 == 0x81;
            self.ticks = 0;
        }
    }
    fn packet(&mut self) {
        let clamp = if self.ps2 { 255 } else { 127 };
        let x = self.dx.clamp(-clamp - 1, clamp);
        let y = if self.ps2 {
            self.dy.saturating_neg()
        } else {
            self.dy
        }
        .clamp(-clamp - 1, clamp);
        self.dx -= x;
        if self.ps2 {
            self.dy += y;
            let scale = |v: i32| {
                if self.scale {
                    v.signum()
                        * match v.abs() {
                            0 => 0,
                            1 | 2 => 1,
                            3 => 3,
                            4 => 6,
                            5 => 9,
                            v => v * 2,
                        }
                } else {
                    v
                }
            };
            let (x, y) = (scale(x), scale(y));
            let flags = 8
                | self.buttons
                | (u8::from(x < 0) << 4)
                | (u8::from(y < 0) << 5)
                | (u8::from(!(-256..256).contains(&x)) << 6)
                | (u8::from(!(-256..256).contains(&y)) << 7);
            self.queue.extend([flags, x as u8, y as u8]);
        } else {
            self.dy -= y;
            let flags = 0x40
                | ((self.buttons & 1) << 5)
                | ((self.buttons & 2) << 3)
                | ((y as u8 >> 4) & 12)
                | (x as u8 >> 6);
            self.queue.extend([flags, x as u8 & 63, y as u8 & 63, 0]);
        }
        self.previous = self.buttons;
    }
    fn command(&mut self) {
        let val = self.output;
        self.queue.clear();
        self.queue.push_back(0xfa);
        match std::mem::take(&mut self.command) {
            0xf3 => self.rate = val.clamp(10, 200),
            0xe8 => self.resolution = val & 3,
            _ => match val {
                0xff | 0xf6 => {
                    self.enabled = false;
                    self.remote = false;
                    self.rate = 100;
                    self.resolution = 2;
                    self.scale = false;
                    self.dx = 0;
                    self.dy = 0;
                    self.scan = 0;
                    if val == 0xff {
                        self.queue.extend([0xaa, 0]);
                    }
                }
                0xf2 => self.queue.push_back(0),
                0xf4 => self.enabled = true,
                0xf5 => self.enabled = false,
                0xf0 => self.remote = true,
                0xea => self.remote = false,
                0xeb => self.packet(),
                0xe6 | 0xe7 => self.scale = val == 0xe7,
                0xe8 | 0xf3 => self.command = val,
                0xe9 => self.queue.extend([
                    u8::from(self.remote) << 6
                        | u8::from(self.enabled) << 5
                        | u8::from(self.scale) << 4
                        | (self.buttons & 1) << 2
                        | self.buttons >> 1,
                    self.resolution,
                    self.rate,
                ]),
                _ => self.queue[0] = if val == 0xfe { self.last } else { 0xfe },
            },
        }
    }
    pub fn tick(&mut self, machine: Machine) -> bool {
        if self.enabled && !self.remote {
            self.scan += u32::from(self.rate);
            if self.scan >= machine.cpu_rate() as u32 {
                self.scan -= machine.cpu_rate() as u32;
                if self.queue.is_empty()
                    && (self.buttons != self.previous || self.dx != 0 || self.dy != 0)
                {
                    self.packet();
                }
            }
        }
        if self.ps2 && self.control & 128 == 0
            || !self.sending && (self.queue.is_empty() || self.ps2 && self.control & 1 != 0)
        {
            return false;
        }
        if self.ticks == 0 {
            self.ticks = if self.ps2 {
                (machine.cpu_rate() * 11.0 / 12500.0).round() as u32
            } else {
                (machine.cpu_rate() / 200.0).round() as u32
            };
        }
        self.ticks -= 1;
        if self.ticks != 0 {
            return false;
        }
        if self.sending {
            self.sending = false;
            self.command();
            return self.control & 4 != 0;
        }
        self.last = self.queue.pop_front().unwrap();
        self.data = if self.ps2 { self.last } else { !self.last };
        true
    }
    pub fn save(&self, w: &mut StateWriter) {
        w.write_bytes(b"UMSE");
        for b in [
            self.ps2,
            self.irq,
            self.serial_enable,
            self.enabled,
            self.remote,
            self.scale,
            self.sending,
        ] {
            w.write_bool(b);
        }
        w.write_bytes(&[
            self.control,
            self.data,
            self.output,
            self.rate,
            self.resolution,
            self.command,
            self.last,
            self.buttons,
            self.previous,
        ]);
        w.write_i32(self.dx);
        w.write_i32(self.dy);
        w.write_u32(self.scan);
        w.write_u32(self.ticks);
        w.write_u8(self.queue.len() as u8);
        for &v in &self.queue {
            w.write_u8(v);
        }
    }
    pub fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let mut m = Self::new(r.read_bool()?);
        for b in [
            &mut m.irq,
            &mut m.serial_enable,
            &mut m.enabled,
            &mut m.remote,
            &mut m.scale,
            &mut m.sending,
        ] {
            *b = r.read_bool()?;
        }
        for b in [
            &mut m.control,
            &mut m.data,
            &mut m.output,
            &mut m.rate,
            &mut m.resolution,
            &mut m.command,
            &mut m.last,
            &mut m.buttons,
            &mut m.previous,
        ] {
            *b = r.read_u8()?;
        }
        m.dx = r.read_i32()?;
        m.dy = r.read_i32()?;
        m.scan = r.read_u32()?;
        m.ticks = r.read_u32()?;
        let n = usize::from(r.read_u8()?);
        if n > SERIAL_ID.len()
            || m.scan > 2000000
            || m.rate == 0
            || m.buttons > 3
            || m.resolution > 3
            || m.sending && !m.ps2
        {
            return Err(EmuError::corrupt_state("Invalid UM6578 mouse state."));
        }
        m.queue.extend(r.read_bytes(n)?);
        Ok(m)
    }
}
