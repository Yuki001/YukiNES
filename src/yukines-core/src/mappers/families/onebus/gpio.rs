//! VT369 GPIO direction/latch registers and OneBus serial devices.

use crate::error::{EmuError, EmuResult};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

#[derive(Clone, Copy)]
struct Port {
    mask: u8,
    latch: u8,
    pins: u8,
}

impl Default for Port {
    fn default() -> Self {
        Self {
            mask: 0,
            latch: 0,
            pins: 0xFF,
        }
    }
}

struct SerialRom {
    clock: bool,
    output: bool,
    bits: u8,
    command: u8,
    position: u16,
}

impl Default for SerialRom {
    fn default() -> Self {
        Self {
            clock: true,
            output: true,
            bits: 0,
            command: 0,
            position: 0,
        }
    }
}

impl SerialRom {
    fn drive(&mut self, pins: u8, rom: &[u8]) {
        let clock = pins & 8 != 0;
        if pins & 0x10 != 0 {
            self.bits = 0;
        } else if !self.clock && clock {
            if self.bits < 8 {
                self.bits += 1;
                self.command = self.command << 1 | ((pins >> 5) & 1);
                if self.bits == 8 {
                    if self.command == 0x30 {
                        self.position = 0;
                    } else {
                        self.bits = 0;
                    }
                }
            } else {
                let pos = usize::from(self.position);
                self.output = rom[pos / 8] & (0x80 >> (pos % 8)) != 0;
                self.position += 1;
                if self.position == 2048 {
                    self.bits = 0;
                    self.position = 0;
                }
            }
        }
        self.clock = clock;
    }
}

struct Inverter {
    clock: bool,
    data: bool,
    output: bool,
    phase: u8,
    command: u8,
    result: u8,
}

impl Default for Inverter {
    fn default() -> Self {
        Self {
            clock: true,
            data: true,
            output: true,
            phase: 0,
            command: 0,
            result: 0,
        }
    }
}

impl Inverter {
    fn drive(&mut self, clock: bool, data: bool) {
        if self.clock && clock && self.data != data {
            self.phase = if data { 19 } else { 1 };
        } else if !self.clock && clock {
            match self.phase {
                1..=8 => {
                    self.command = self.command << 1 | u8::from(data);
                    self.phase += 1;
                    if self.phase == 9 && self.command != 0x80 {
                        self.phase = 0;
                    }
                }
                9 => self.phase = 10,
                10..=17 => {
                    self.result = self.result << 1 | u8::from(data);
                    self.phase += 1;
                    if self.phase == 18 {
                        self.result = self.result.wrapping_neg().rotate_left(4);
                    }
                }
                18 => self.phase = 0,
                19 => {
                    self.output = self.result & 0x80 != 0;
                    self.result <<= 1;
                }
                _ => {}
            }
        }
        self.clock = clock;
        self.data = data;
    }
}

#[derive(Clone, Copy, Default)]
#[repr(u8)]
enum EepromPhase {
    #[default]
    Idle,
    Control,
    Address,
    Write,
    Read,
    ReadAck,
}

#[derive(Default)]
struct Eeprom {
    clock: bool,
    data: bool,
    low: bool,
    waiting_ack: bool,
    ack_clocked: bool,
    phase: EepromPhase,
    address: u16,
    count: u8,
    latch: u8,
}

impl Eeprom {
    fn drive(&mut self, clock: bool, data: bool, storage: &mut [u8]) {
        if self.clock && clock && self.data != data && !self.low {
            self.phase = if data {
                EepromPhase::Idle
            } else {
                EepromPhase::Control
            };
            self.count = 0;
            self.latch = 0;
            self.waiting_ack = false;
        } else if !self.clock && clock {
            if self.waiting_ack {
                self.ack_clocked = true;
            } else {
                self.rise(data, storage);
            }
        } else if self.clock && !clock {
            if self.ack_clocked {
                self.ack_clocked = false;
                self.waiting_ack = false;
            }
            self.low = self.waiting_ack
                || matches!(self.phase, EepromPhase::Read)
                    && storage[usize::from(self.address)] & (0x80 >> self.count) == 0;
        }
        self.clock = clock;
        self.data = data;
    }

    fn rise(&mut self, data: bool, storage: &mut [u8]) {
        match self.phase {
            EepromPhase::Idle => {}
            EepromPhase::Read => {
                self.count += 1;
                if self.count == 8 {
                    self.phase = EepromPhase::ReadAck;
                    self.count = 0;
                    self.address = (self.address & 0x100) | ((self.address + 1) & 0xFF);
                }
            }
            EepromPhase::ReadAck => {
                self.phase = if data {
                    EepromPhase::Idle
                } else {
                    EepromPhase::Read
                };
            }
            EepromPhase::Control | EepromPhase::Address | EepromPhase::Write => {
                self.latch = self.latch << 1 | u8::from(data);
                self.count += 1;
                if self.count == 8 {
                    self.count = 0;
                    let byte = std::mem::take(&mut self.latch);
                    self.waiting_ack = true;
                    self.phase = match self.phase {
                        EepromPhase::Control if byte & 0xFC == 0xA0 => {
                            self.address = (self.address & 0xFF) | (u16::from(byte & 2) << 7);
                            if byte & 1 == 0 {
                                EepromPhase::Address
                            } else {
                                EepromPhase::Read
                            }
                        }
                        EepromPhase::Address => {
                            self.address = (self.address & 0x100) | u16::from(byte);
                            EepromPhase::Write
                        }
                        EepromPhase::Write => {
                            storage[usize::from(self.address)] = byte;
                            self.address = (self.address & 0x100) | ((self.address + 1) & 0xFF);
                            EepromPhase::Write
                        }
                        _ => {
                            self.waiting_ack = false;
                            EepromPhase::Idle
                        }
                    };
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Gpio {
    ports: [Port; 4],
    serial: SerialRom,
    inverter: Inverter,
    eeprom: Eeprom,
    parallel: Option<super::mapper496::Parallel>,
}

impl Gpio {
    pub fn new(cart: &CartData) -> Self {
        Self {
            parallel: (cart.mapper_number == 496).then(Default::default),
            ..Self::default()
        }
    }

    pub fn tick(&mut self) {
        if let Some(device) = &mut self.parallel {
            device.tick();
        }
    }

    fn inverter_pins(cart: &CartData, port: usize) -> Option<(u8, u8)> {
        match (cart.mapper_number, cart.submapper, port) {
            (427, 0, 1) => Some((5, 4)),
            (427, 1, 2) => Some((0, 1)),
            _ => None,
        }
    }

    fn has_eeprom(cart: &CartData, port: usize) -> bool {
        port == 2
            && cart.mapper_number == 427
            && cart.submapper == 0
            && cart.prg_ram_save_size == 512
            && cart.wram.len() >= 512
    }

    pub fn is_input_poll(&self, addr: u16) -> bool {
        addr == 0x414B
            && self.ports[1].mask & (1 << 3) == 0
            && self
                .parallel
                .as_ref()
                .is_some_and(super::mapper496::Parallel::is_input_poll)
    }

    pub fn read(&mut self, addr: u16, cart: &CartData) -> u8 {
        let value = self.peek(addr, cart);
        let index = usize::from((addr >> 3) & 3);
        if addr & 7 == 3 && !(index == 1 && self.parallel.is_some()) {
            self.ports[index].pins = value;
        }
        value
    }

    pub fn peek(&self, addr: u16, cart: &CartData) -> u8 {
        let index = usize::from((addr >> 3) & 3);
        let port = & self.ports[index];
        match addr & 7 {
            0 => port.mask,
            2 => port.latch,
            3 => {
                if index == 1 {
                    if let Some(device) = &self.parallel {
                        return (device.input() & !port.mask) | (port.latch & port.mask);
                    }
                }
                let mut pins = !port.mask;
                if index == 2
                    && cart.mapper_number == 426
                    && cart.serial_rom_256().is_some()
                    && !self.serial.output
                {
                    pins &= !(1 << 5);
                }
                if let Some((_, data)) = Self::inverter_pins(cart, index) {
                    if !self.inverter.output {
                        pins &= !(1 << data);
                    }
                }
                if Self::has_eeprom(cart, index) && self.eeprom.low {
                    pins &= !(1 << 3);
                }
                pins
            }
            _ => 0xFF,
        }
    }

    pub fn write(
        &mut self,
        addr: u16,
        value: u8,
        cart: &mut CartData,
        ctx: &crate::mappers::CpuBusCtx,
    ) {
        let index = usize::from((addr >> 3) & 3);
        let port = &mut self.ports[index];
        match addr & 7 {
            0 => port.mask = value,
            2 | 3 => port.latch = value,
            _ => return,
        }
        port.pins = (port.pins & !port.mask) | (port.latch & port.mask);
        let pins = port.pins;
        if index == 1 && port.mask & 4 != 0 {
            if let Some(device) = &mut self.parallel {
                device.drive(pins, &mut cart.wram[..256], ctx);
            }
        }
        if index == 2 && cart.mapper_number == 426 {
            if let Some(rom) = cart.serial_rom_256() {
                self.serial.drive(pins, rom);
            }
        }
        if let Some((clock, data)) = Self::inverter_pins(cart, index) {
            self.inverter
                .drive(pins & (1 << clock) != 0, pins & (1 << data) != 0);
        }
        if Self::has_eeprom(cart, index) {
            self.eeprom
                .drive(pins & 4 != 0, pins & 8 != 0, &mut cart.wram[..512]);
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        for port in self.ports {
            w.write_bytes(&[port.mask, port.latch, port.pins]);
        }
        w.write_bool(self.serial.clock);
        w.write_bool(self.serial.output);
        w.write_u8(self.serial.bits);
        w.write_u8(self.serial.command);
        w.write_u16(self.serial.position);
        w.write_bool(self.inverter.clock);
        w.write_bool(self.inverter.data);
        w.write_bool(self.inverter.output);
        w.write_bytes(&[
            self.inverter.phase,
            self.inverter.command,
            self.inverter.result,
        ]);
        w.write_bool(self.eeprom.clock);
        w.write_bool(self.eeprom.data);
        w.write_bool(self.eeprom.low);
        w.write_bool(self.eeprom.waiting_ack);
        w.write_bool(self.eeprom.ack_clocked);
        w.write_u8(self.eeprom.phase as u8);
        w.write_u16(self.eeprom.address);
        w.write_u8(self.eeprom.count);
        w.write_u8(self.eeprom.latch);
        if let Some(device) = &self.parallel {
            device.save(w);
        }
    }

    pub fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        for port in &mut self.ports {
            port.mask = r.read_u8()?;
            port.latch = r.read_u8()?;
            port.pins = r.read_u8()?;
        }
        self.serial.clock = r.read_bool()?;
        self.serial.output = r.read_bool()?;
        self.serial.bits = r.read_u8()?;
        self.serial.command = r.read_u8()?;
        self.serial.position = r.read_u16()?;
        self.inverter.clock = r.read_bool()?;
        self.inverter.data = r.read_bool()?;
        self.inverter.output = r.read_bool()?;
        self.inverter.phase = r.read_u8()?;
        self.inverter.command = r.read_u8()?;
        self.inverter.result = r.read_u8()?;
        self.eeprom.clock = r.read_bool()?;
        self.eeprom.data = r.read_bool()?;
        self.eeprom.low = r.read_bool()?;
        self.eeprom.waiting_ack = r.read_bool()?;
        self.eeprom.ack_clocked = r.read_bool()?;
        self.eeprom.phase = match r.read_u8()? {
            0 => EepromPhase::Idle,
            1 => EepromPhase::Control,
            2 => EepromPhase::Address,
            3 => EepromPhase::Write,
            4 => EepromPhase::Read,
            5 => EepromPhase::ReadAck,
            _ => return Err(EmuError::corrupt_state("Invalid 24C04 phase.")),
        };
        self.eeprom.address = r.read_u16()?;
        self.eeprom.count = r.read_u8()?;
        self.eeprom.latch = r.read_u8()?;
        if let Some(device) = &mut self.parallel {
            device.load(r)?;
        }
        if self.serial.bits > 8
            || self.serial.position >= 2048
            || self.inverter.phase > 19
            || self.eeprom.address >= 512
            || self.eeprom.count >= 8
        {
            return Err(EmuError::corrupt_state("Invalid OneBus serial transfer."));
        }
        Ok(())
    }
}
