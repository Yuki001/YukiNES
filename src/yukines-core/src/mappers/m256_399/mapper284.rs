//! NES 2.0 mapper 284 — Drip Game, with its two-channel "DripSound" DAC.
//!
//! Cartridge mapper implementation.
//! `mappers/sound/dripsound.c` (GPL-2.0+, Copyright (C) 2023-2026
//! Mapper 284 (DripGame) hardware implementation
//! `UnlDripGame.h` / `UnlDripGameAudio.h`.
//!
//! The board adds two 256-byte FIFO waveform channels read by the CPU at
//! `$5000-$5FFF`, a DIP/jumper read at `$4800-$4FFF`, a CPU-cycle down-counter
//! IRQ, and an "extended attribute" nametable mode that overrides attribute
//! fetches with a per-cell palette byte.

use crate::audio::channel::calibration;
use crate::error::EmuResult;
use crate::machine::Machine;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Palette table returned for attribute fetches in extended-attribute mode.
const EXT_ATTRIB: [u8; 4] = [0x00, 0x55, 0xAA, 0xFF];

fn mirroring_from(bits: u8) -> Mirroring {
    match bits & 3 {
        0 => Mirroring::Vertical,
        1 => Mirroring::Horizontal,
        2 => Mirroring::SingleLow,
        _ => Mirroring::SingleHigh,
    }
}

fn prg16(cart: &CartData, bank: usize, addr: u16) -> u8 {
    let banks = usize::max(1, cart.prg.len() / 16384);
    let offset = ((bank % banks) * 16384) | usize::from(addr & 0x3FFF);
    cart.prg.get(offset).copied().unwrap_or(0)
}

fn chr2(cart: &CartData, bank: u8, addr: u16) -> u8 {
    let banks = usize::max(1, cart.chr.len() / 2048);
    let offset = ((usize::from(bank) % banks) * 2048) | usize::from(addr & 0x07FF);
    cart.chr.get(offset).copied().unwrap_or(0)
}

/// One DripSound FIFO channel.
#[derive(Clone, Copy)]
struct DripChannel {
    buffer: [u8; 256],
    read_pos: u8,
    write_pos: u8,
    full: bool,
    empty: bool,
    volume: u8,
    freq: u16,
    timer: i32,
    out: i32,
}

impl DripChannel {
    fn new() -> DripChannel {
        DripChannel {
            buffer: [0; 256],
            read_pos: 0,
            write_pos: 0,
            full: false,
            empty: true,
            volume: 0,
            freq: 0,
            timer: 0,
            out: 0,
        }
    }

    /// `ChannelReset`: drops the FIFO contents and the current output level.
    fn reset(&mut self) {
        self.buffer = [0; 256];
        self.read_pos = 0;
        self.write_pos = 0;
        self.full = false;
        self.empty = true;
        self.out = 0;
        self.timer = i32::from(self.freq);
    }

    /// `ChannelRead`: FIFO status bits at `$5000`/`$5800`.
    fn status(&self) -> u8 {
        let mut result = 0;
        if self.full {
            result |= 0x80;
        }
        if self.empty {
            result |= 0x40;
        }
        result
    }

    /// `ChannelWrite`: one of the four per-channel registers.
    fn write(&mut self, reg: u8, val: u8) {
        match reg {
            0 => self.reset(),
            1 => {
                if self.read_pos == self.write_pos && !self.full {
                    self.empty = false;
                    self.out = (i32::from(val) - 128) * i32::from(self.volume);
                    self.timer = i32::from(self.freq);
                }
                self.buffer[usize::from(self.write_pos)] = val;
                self.write_pos = self.write_pos.wrapping_add(1);
                if self.read_pos == self.write_pos {
                    self.full = true;
                }
            }
            2 => self.freq = (self.freq & 0x0F00) | u16::from(val),
            _ => {
                self.freq = (self.freq & 0x00FF) | (u16::from(val & 0x0F) << 8);
                self.volume = (val >> 4) & 0x0F;
                if !self.empty {
                    self.out = (i32::from(self.buffer[usize::from(self.read_pos)]) - 128)
                        * i32::from(self.volume);
                }
            }
        }
    }

    /// `GenerateWaveHQ`: one output sample per CPU cycle.
    fn tick(&mut self) {
        if self.empty {
            return;
        }
        self.timer -= 1;
        if self.timer <= 0 {
            self.timer = i32::from(self.freq);
            if self.read_pos == self.write_pos {
                self.full = false;
            }
            self.read_pos = self.read_pos.wrapping_add(1);
            if self.read_pos == self.write_pos {
                self.empty = true;
            }
            self.out =
                (i32::from(self.buffer[usize::from(self.read_pos)]) - 128) * i32::from(self.volume);
        }
    }
}

/// Mapper 284 (`DRIPGAME`).
pub struct Mapper284 {
    ext_attrib: [[u8; 1024]; 2],
    ciram: [u8; 2048],
    last_nt_addr: u16,
    jumper: u8,
    control: u8,
    prg: u8,
    chr: [u8; 4],
    irq_latch: u8,
    irq_count: u16,
    irq_enabled: bool,
    irq_pending: bool,
    channels: [DripChannel; 2],
}

impl Mapper284 {
    /// Creates the board with the power-on register defaults.
    pub fn new(cart: &mut CartData) -> Mapper284 {
        if cart.wram.len() < 8192 {
            cart.wram.resize(8192, 0);
        }
        let board = Mapper284 {
            ext_attrib: [[0; 1024]; 2],
            ciram: [0; 2048],
            last_nt_addr: 0,
            jumper: 0,
            control: 0,
            prg: 0,
            chr: [0, 1, 2, 3],
            irq_latch: 0,
            irq_count: 0,
            irq_enabled: false,
            irq_pending: false,
            channels: [DripChannel::new(), DripChannel::new()],
        };
        board.update_mirroring(cart);
        board
    }

    fn update_mirroring(&self, cart: &mut CartData) {
        cart.mirroring = mirroring_from(self.control);
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let bank = if addr < 0xC000 {
            usize::from(self.prg & 0x0F)
        } else {
            0x0F
        };
        prg16(cart, bank, addr)
    }

    /// Extended-attribute bank for an attribute fetch, from the live mirroring.
    fn ext_attrib_bank(&self, cart: &CartData, addr: u16) -> usize {
        match cart.mirroring {
            Mirroring::SingleHigh => 1,
            Mirroring::Horizontal => usize::from((addr & 0x0800) != 0),
            Mirroring::Vertical => usize::from((addr & 0x0400) != 0),
            // `SingleLow`, `FourScreen` and any unknown mode: hardware default 0
            _ => 0,
        }
    }

    /// Nametable value for `addr`; attribute fetches may be replaced by the
    /// extended-attribute palette byte latched from the last tile fetch.
    fn nt_value(&self, cart: &CartData, addr: u16) -> u8 {
        if (self.control & 0x04) == 0 || (addr & 0x03FF) < 0x03C0 {
            return self.ciram[cart.mirroring.ciram_index(addr)];
        }
        let bank = self.ext_attrib_bank(cart, addr);
        let entry = self.ext_attrib[bank][usize::from(self.last_nt_addr & 0x03FF)] & 0x03;
        EXT_ATTRIB[usize::from(entry)]
    }

    fn channel_status(&self, addr: u16) -> u8 {
        self.channels[usize::from((addr & 0x0800) != 0)].status()
    }
}

impl Mapper for Mapper284 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq_pending
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        (self.control & 0x08) != 0
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn reset(&mut self, _cart: &mut CartData) {
        self.jumper ^= 0x80;
    }

    fn set_dip_switch(&mut self, _cart: &mut CartData, value: u8) -> bool {
        self.jumper = if value != 0 { 0x80 } else { 0 };
        true
    }

    fn clear_irq_line(&mut self) {
        self.irq_pending = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        self.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            if (0x6000..0x8000).contains(&addr) && self.wram_enabled() {
                return cart
                    .wram
                    .get(usize::from(addr & 0x1FFF))
                    .copied()
                    .unwrap_or(0);
            }
            return ctx.open_bus;
        }
        self.read_prg(cart, addr)
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x4800..=0x4FFF).contains(&addr) {
            return self.jumper | b'd';
        }
        if (0x5000..=0x5FFF).contains(&addr) {
            return self.channel_status(addr);
        }
        ctx.open_bus
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if !self.wram_enabled() {
            return ctx.open_bus;
        }
        cart.wram
            .get(usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !self.wram_enabled() {
            return;
        }
        if let Some(slot) = cart.wram.get_mut(usize::from(addr & 0x1FFF)) {
            *slot = value;
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        if addr < 0xC000 {
            if (addr & 0x08) == 0 {
                let idx = usize::from((addr & 0x04) != 0);
                self.channels[idx].write((addr & 0x03) as u8, value);
                return;
            }
            match addr & 0x07 {
                0 => self.irq_latch = value,
                1 => {
                    self.irq_count = (u16::from(value & 0x7F) << 8) | u16::from(self.irq_latch);
                    self.irq_enabled = (value & 0x80) != 0;
                    self.irq_pending = false;
                }
                2 => {
                    self.control = value & 0x0F;
                    self.update_mirroring(cart);
                }
                3 => self.prg = value & 0x0F,
                _ => self.chr[usize::from(addr & 0x03)] = value & 0x0F,
            }
        } else {
            let idx = usize::from((addr & 0x0400) >> 10);
            self.ext_attrib[idx][usize::from(addr & 0x03FF)] = value & 0x03;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let slot = usize::from((addr >> 11) & 3);
        chr2(cart, self.chr[slot], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let addr = addr & 0x1FFF;
        let slot = usize::from((addr >> 11) & 3);
        let banks = usize::max(1, cart.chr.len() / 2048);
        let offset = ((usize::from(self.chr[slot]) % banks) * 2048) | usize::from(addr & 0x07FF);
        if let Some(slot) = cart.chr.get_mut(offset) {
            *slot = value;
        }
    }

    fn read_nt(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if (self.control & 0x04) != 0 && (addr & 0x03FF) < 0x03C0 {
            self.last_nt_addr = addr & 0x03FF;
        }
        self.nt_value(cart, addr)
    }

    fn peek_nt(&self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_value(cart, addr)
    }

    fn write_nt(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let index = cart.mirroring.ciram_index(addr);
        self.ciram[index] = value;
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if !self.irq_enabled || self.irq_count == 0 {
            return;
        }
        self.irq_count -= 1;
        if self.irq_count == 0 {
            self.irq_enabled = false;
            self.irq_pending = true;
        }
    }

    fn audio_clock(&mut self, _machine: Machine) {
        for channel in &mut self.channels {
            channel.tick();
        }
    }

    fn mix_expansion_audio(&self, _cart: &CartData, _gains: &[f32]) -> f32 {
        (self.channels[0].out + self.channels[1].out) as f32
            * (calibration::APU_PULSE_FULL_SCALE / 1920.0)
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.ext_attrib[0]);
        w.write_bytes(&self.ext_attrib[1]);
        w.write_bytes(&self.ciram);
        w.write_u16(self.last_nt_addr);
        w.write_u8(self.jumper);
        w.write_u8(self.control);
        w.write_u8(self.prg);
        w.write_bytes(&self.chr);
        w.write_u8(self.irq_latch);
        w.write_u16(self.irq_count);
        w.write_bool(self.irq_enabled);
        w.write_bool(self.irq_pending);
        for channel in &self.channels {
            w.write_bytes(&channel.buffer);
            w.write_u8(channel.read_pos);
            w.write_u8(channel.write_pos);
            w.write_bool(channel.full);
            w.write_bool(channel.empty);
            w.write_u8(channel.volume);
            w.write_u16(channel.freq);
            w.write_i32(channel.timer);
            w.write_i32(channel.out);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.ext_attrib[0])?;
        r.read_into(&mut self.ext_attrib[1])?;
        r.read_into(&mut self.ciram)?;
        self.last_nt_addr = r.read_u16()?;
        self.jumper = r.read_u8()?;
        self.control = r.read_u8()?;
        self.prg = r.read_u8()?;
        r.read_into(&mut self.chr)?;
        self.irq_latch = r.read_u8()?;
        self.irq_count = r.read_u16()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_pending = r.read_bool()?;
        for channel in &mut self.channels {
            r.read_into(&mut channel.buffer)?;
            channel.read_pos = r.read_u8()?;
            channel.write_pos = r.read_u8()?;
            channel.full = r.read_bool()?;
            channel.empty = r.read_bool()?;
            channel.volume = r.read_u8()?;
            channel.freq = r.read_u16()?;
            channel.timer = r.read_i32()?;
            channel.out = r.read_i32()?;
        }
        self.update_mirroring(cart);
        Ok(())
    }
}
