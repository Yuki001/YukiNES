//! iNES mapper 186: Study Box cassette controller.
//!
//! Study Box (Mapper 186) cassette controller protocol and timing; the
//! decoded media format is the NESdev StudyBox file format (see
//! [`crate::media::studybox`]).

use crate::audio::AudioChannel;
use crate::error::{EmuError, EmuResult};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::media::studybox::StudyBoxTape;
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::Machine;

/// Study Box cassette controller (mapper 186).
pub struct Mapper186 {
    ram: Vec<u8>,
    regs: [u8; 4],
    tape: Option<StudyBoxTape>,
    ready: bool,
    motor: bool,
    found: bool,
    data_region: bool,
    irq: bool,
    bit_delay: i32,
    command_bits: i32,
    command: u8,
    current_page: i32,
    seek_page: i32,
    seek_delay: i32,
    page_index: i32,
    position: i32,
    byte_delay: i32,
    lead_delay: i64,
    audio_position: f64,
    playing: bool,
    machine: Machine,
}

impl Mapper186 {
    /// Creates the Study Box board.
    pub fn new(cart: &mut CartData) -> Mapper186 {
        cart.mirroring = Mirroring::FourScreen;
        let mut board = Mapper186 {
            ram: vec![0u8; 65536],
            regs: [0; 4],
            tape: None,
            ready: false,
            motor: false,
            found: false,
            data_region: false,
            irq: false,
            bit_delay: 0,
            command_bits: 0,
            command: 0,
            current_page: 0,
            seek_page: 0,
            seek_delay: 0,
            page_index: 0,
            position: -1,
            byte_delay: 0,
            lead_delay: 0,
            audio_position: 0.0,
            playing: false,
            machine: Machine::Ntsc,
        };
        board.power_on(cart);
        board
    }

    /// Mounts a cassette (or ejects it with `None`).
    pub fn insert_tape(&mut self, tape: Option<StudyBoxTape>, cart: &mut CartData) {
        self.tape = tape;
        self.reset(cart);
    }

    /// Currently mounted cassette.
    pub fn tape(&self) -> Option<&StudyBoxTape> {
        self.tape.as_ref()
    }

    fn cpu_rate(&self) -> f64 {
        match self.machine {
            Machine::Pal => 1662607.0,
            Machine::Dendy => 1773447.5,
            _ => 1789773.0,
        }
    }

    fn ram_offset(&self, addr: u16) -> usize {
        if addr < 0x5000 {
            0x8000 + usize::from(addr & 0xFFF)
        } else {
            0x8000 + (self.regs[0] as usize & 7) * 4096 + usize::from(addr & 0xFFF)
        }
    }

    fn execute_command(&mut self) {
        let Some(tape) = self.tape.as_ref() else {
            return;
        };
        if self.command == 0x86 {
            // Same physical page can contain multiple consecutive PAGE records.
            // Match the reference controller's end-of-tape wrap convention.
            self.page_index = (self.page_index + 1) % tape.pages.len() as i32;
            self.seek_page = self.current_page;
            self.begin_lead_in();
        } else if self.command < 0x40 || (self.command > 0x40 && self.command < 0x80) {
            self.seek_page = if self.command < 0x40 {
                i32::min(256, self.current_page + i32::from(self.command))
            } else {
                i32::max(0, self.current_page - (i32::from(self.command) - 0x40))
            };
            if self.command == 0 {
                self.seek_page = i32::max(1, self.current_page);
                self.current_page = self.seek_page - 1;
            }
            self.seek_delay = 3000000;
            self.motor = true;
            self.playing = false;
            self.found = false;
            self.data_region = false;
            self.position = -1;
            self.byte_delay = 0;
            self.lead_delay = 0;
            if self.seek_page == self.current_page {
                self.motor = false;
            }
        }
    }

    fn begin_lead_in(&mut self) {
        let Some(tape) = self.tape.as_ref() else {
            return;
        };
        let page = &tape.pages[self.page_index as usize];
        // Even a zero-length lead-in finishes on the next clock, after the
        // command-register write has acknowledged any previous IRQ.
        self.lead_delay = i64::max(
            1,
            ((page.audio_offset as f64 - page.lead_in_offset as f64) * self.cpu_rate()
                / f64::from(tape.sample_rate)) as i64,
        );
        self.position = -1;
        self.byte_delay = 0;
        self.motor = true;
        self.found = true;
        self.data_region = false;
        self.playing = false;
    }

    fn begin_data(&mut self) {
        let Some(tape) = self.tape.as_ref() else {
            return;
        };
        self.data_region = true;
        self.byte_delay = 7820;
        self.audio_position = f64::from(tape.pages[self.page_index as usize].audio_offset);
        self.playing = true;
        self.irq = true; // Lead-in completion IRQ is independent of the byte IRQ enable.
    }

    fn tick(&mut self) {
        if self.bit_delay > 0 {
            self.bit_delay -= 1;
            if self.bit_delay == 0 {
                self.ready = true;
            }
        }
        if !self.motor || self.tape.is_none() {
            return;
        }
        if self.seek_page != self.current_page {
            self.seek_delay -= 1;
            if self.seek_delay == 0 {
                self.seek_delay = 3000000;
                self.current_page += (self.seek_page - self.current_page).signum();
                let mut index = -1i32;
                let tape = self.tape.as_ref().expect("tape");
                for (i, page) in tape.pages.iter().enumerate() {
                    if page.data.len() > 5 && i32::from(page.data[5]) == self.current_page - 1 {
                        index = i as i32;
                        break;
                    }
                }
                if index >= 0 {
                    self.page_index = index;
                    self.begin_lead_in();
                } else if self.current_page == self.seek_page {
                    self.motor = false;
                    self.found = false;
                    self.data_region = false;
                    self.playing = false;
                }
            }
        } else if self.lead_delay > 0 {
            self.data_region = true;
            self.lead_delay -= 1;
            if self.lead_delay == 0 {
                self.begin_data();
            }
        } else if self.byte_delay > 0 {
            self.byte_delay -= 1;
            if self.byte_delay == 0 {
                self.byte_delay = 3355;
                self.position += 1;
                let tape = self.tape.as_ref().expect("tape");
                if self.position as usize >= tape.pages[self.page_index as usize].data.len() {
                    self.motor = false;
                    self.found = false;
                    self.data_region = false;
                    self.playing = false;
                }
                if (self.regs[2] & 2) != 0 {
                    self.irq = true;
                }
            }
        }
        if self.playing && self.motor && self.seek_page == self.current_page {
            let tape = self.tape.as_ref().expect("tape");
            self.audio_position = f64::min(
                tape.audio.len() as f64,
                self.audio_position + f64::from(tape.sample_rate) / self.cpu_rate(),
            );
        }
    }
}

impl Mapper for Mapper186 {
    fn irq_line(&self) -> bool {
        self.irq
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        for byte in &mut self.ram {
            *byte = 0;
        }
        self.regs = [0; 4];
        cart.mirroring = Mirroring::FourScreen;
        self.reset(cart);
    }

    fn reset(&mut self, _cart: &mut CartData) {
        self.regs[2] = 0;
        self.ready = false;
        self.motor = false;
        self.found = false;
        self.data_region = false;
        self.irq = false;
        self.playing = false;
        self.bit_delay = 0;
        self.command_bits = 0;
        self.current_page = 0;
        self.seek_page = 0;
        self.seek_delay = 0;
        self.command = 0;
        self.page_index = 0;
        self.position = -1;
        self.byte_delay = 0;
        self.lead_delay = 0;
        self.audio_position = 0.0;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = i32::from(if addr < 0xC000 { self.regs[1] } else { 0 }).rem_euclid(banks);
        cart.prg
            .get((bank * 16384) as usize | (addr & 0x3FFF) as usize)
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = i32::from(if addr < 0xC000 { self.regs[1] } else { 0 }).rem_euclid(banks);
        cart.prg
            .get((bank * 16384) as usize | (addr & 0x3FFF) as usize)
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let index = (i32::from(self.regs[0] >> 6) * 8192 + i32::from(addr & 0x1FFF)) as usize;
        self.ram.get(index).copied().unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        let index = (i32::from(self.regs[0] >> 6) * 8192 + i32::from(addr & 0x1FFF)) as usize;
        if index < self.ram.len() {
            self.ram[index] = val;
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if (0x4400..=0x5FFF).contains(&addr) {
            return self.ram[self.ram_offset(addr)];
        }
        match addr {
            0x4200 => {
                let tape = &self.tape;
                match tape {
                    Some(tape)
                        if self.position >= 0
                            && (self.position as usize)
                                < tape.pages[self.page_index as usize].data.len() =>
                    {
                        tape.pages[self.page_index as usize].data[self.position as usize]
                    }
                    _ => 0xAA,
                }
            }
            0x4201 => {
                (u8::from(self.data_region) << 5)
                    | (u8::from(self.found) << 6)
                    | (u8::from((self.regs[2] & 1) != 0) << 7)
            }
            0x4202 => {
                if self.ready {
                    0x40
                } else {
                    0
                }
            }
            0x4203 => 0,
            _ => 0xFF,
        }
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let result = self.peek_cpu_exp(cart, addr, ctx);
        match addr {
            0x4200 => self.irq = false,
            0x4201 => self.found = false,
            _ => {}
        }
        result
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x4400..=0x5FFF).contains(&addr) {
            let index = self.ram_offset(addr);
            self.ram[index] = value;
            return;
        }
        if !(0x4200..=0x4203).contains(&addr) {
            return;
        }
        if addr == 0x4202 {
            if (self.regs[2] & 0x10) != 0 && (value & 0x10) == 0 {
                self.command = (self.command << 1) | (value >> 7);
                self.command_bits += 1;
                if self.command_bits == 8 {
                    self.command_bits = 0;
                    self.execute_command();
                }
            }
            if (value & 0x10) != 0 {
                self.ready = false;
                self.bit_delay = 100;
            }
            if (self.regs[2] & 0x20) != 0 && (value & 0x20) == 0 {
                self.command = 0;
                self.command_bits = 0;
                self.ready = true;
                self.bit_delay = 0;
            }
            self.irq = false;
        }
        self.regs[(addr & 3) as usize] = value;
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.tick();
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        cart.chr.get((addr & 0x1FFF) as usize).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let index = (addr & 0x1FFF) as usize;
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        match &self.tape {
            Some(tape)
                if self.motor
                    && self.playing
                    && (self.regs[2] & 4) == 0
                    && self.audio_position < tape.audio.len() as f64 =>
            {
                tape.audio[self.audio_position as usize] * 0.35
            }
            _ => 0.0,
        }
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::StudyBox
    }

    fn insert_study_box_tape(&mut self, tape: Option<StudyBoxTape>) {
        let mut cart = CartData::default();
        self.insert_tape(tape, &mut cart);
    }

    fn study_box_tape(&self) -> Option<&StudyBoxTape> {
        self.tape.as_ref()
    }

    fn set_machine_hint(&mut self, machine: Machine) {
        self.machine = machine;
    }

    fn save_state(&self, w: &mut StateWriter) {
        let fingerprint = self
            .tape
            .as_ref()
            .map(|t| t.fingerprint.clone())
            .unwrap_or_default();
        w.write_sized_bytes(fingerprint.as_bytes());
        w.write_bytes(&self.ram);
        w.write_bytes(&self.regs);
        for flag in [
            self.ready,
            self.motor,
            self.found,
            self.data_region,
            self.irq,
            self.playing,
        ] {
            w.write_bool(flag);
        }
        w.write_i32(self.bit_delay);
        w.write_i32(self.command_bits);
        w.write_u8(self.command);
        w.write_i32(self.current_page);
        w.write_i32(self.seek_page);
        w.write_i32(self.seek_delay);
        w.write_i32(self.page_index);
        w.write_i32(self.position);
        w.write_i32(self.byte_delay);
        w.write_i64(self.lead_delay);
        w.write_f64(self.audio_position);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        version: i32,
    ) -> EmuResult<()> {
        if version <= 10 {
            self.ram.fill(0);
            r.read_into(&mut self.ram[0x8400..0x8400 + 3072])?;
            r.read_into(&mut self.regs)?;
            r.read_into(&mut self.ram[0..32768])?;
            let mut cart = CartData::default();
            self.reset(&mut cart);
            return Ok(());
        }
        let fingerprint = String::from_utf8_lossy(r.read_sized_bytes()?).to_string();
        let expected = self
            .tape
            .as_ref()
            .map(|t| t.fingerprint.clone())
            .unwrap_or_default();
        if fingerprint != expected {
            return Err(EmuError::invalid_rom(
                "Mount the same Study Box cassette before restoring this state.",
            ));
        }
        r.read_into(&mut self.ram)?;
        r.read_into(&mut self.regs)?;
        self.ready = r.read_bool()?;
        self.motor = r.read_bool()?;
        self.found = r.read_bool()?;
        self.data_region = r.read_bool()?;
        self.irq = r.read_bool()?;
        self.playing = r.read_bool()?;
        self.bit_delay = r.read_i32()?;
        self.command_bits = r.read_i32()?;
        self.command = r.read_u8()?;
        self.current_page = r.read_i32()?;
        self.seek_page = r.read_i32()?;
        self.seek_delay = r.read_i32()?;
        self.page_index = r.read_i32()?;
        self.position = r.read_i32()?;
        self.byte_delay = r.read_i32()?;
        self.lead_delay = r.read_i64()?;
        self.audio_position = r.read_f64()?;

        let page_count = self.tape.as_ref().map(|t| t.pages.len()).unwrap_or(1) as i32;
        let page_len = self
            .tape
            .as_ref()
            .and_then(|t| t.pages.get(self.page_index.max(0) as usize))
            .map(|p| p.data.len())
            .unwrap_or(0) as i32;
        let audio_len = self.tape.as_ref().map(|t| t.audio.len()).unwrap_or(0) as f64;
        if self.page_index < 0
            || self.page_index >= page_count
            || self.position < -1
            || self.position > page_len
            || !(0..=100).contains(&self.bit_delay)
            || !(0..=7).contains(&self.command_bits)
            || !(0..=3000000).contains(&self.seek_delay)
            || !(0..=7820).contains(&self.byte_delay)
            || self.lead_delay < 0
            || !self.audio_position.is_finite()
            || self.audio_position < 0.0
            || self.audio_position > audio_len
            || !(0..=256).contains(&self.current_page)
            || !(0..=256).contains(&self.seek_page)
            || (self.motor && self.tape.is_none())
        {
            return Err(EmuError::invalid_rom("Invalid Study Box controller state."));
        }
        Ok(())
    }
}
