//! Mapper 69 — Sunsoft FME-7 / Sunsoft-5B.
//!
//! Including the
//! Sunsoft-5B expansion audio.

use crate::audio::channel::AudioChannel;
use crate::audio::sunsoft5b::Sunsoft5bAudio;
use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn mirroring_from(bits: u8) -> Mirroring {
    match bits & 3 {
        0 => Mirroring::Vertical,
        1 => Mirroring::Horizontal,
        2 => Mirroring::SingleLow,
        _ => Mirroring::SingleHigh,
    }
}

/// Mapper 69.
pub struct Mapper069 {
    cmd: u8,
    preg: [u8; 4], // 0-2: PRG banks, 3: $6000 control
    creg: [u8; 8], // 1 KiB CHR banks
    mirr: u8,
    irq_a: u8, // hardware stores the whole byte
    irq_count: u16,
    irq_asserted: bool,
    snd_cmd: u8,
    sreg: [u8; 16],
    audio: Sunsoft5bAudio,
}

impl Mapper069 {
    /// Creates the board (power-on: `cmdreg = sndcmd = 0`, `IRQCount = 0xFFFF`).
    pub fn new(cart: &mut CartData) -> Mapper069 {
        let board = Mapper069 {
            cmd: 0,
            preg: [0; 4],
            creg: [0; 8],
            mirr: 0,
            irq_a: 0,
            irq_count: 0xFFFF,
            irq_asserted: false,
            snd_cmd: 0,
            sreg: [0; 16],
            audio: Sunsoft5bAudio::new(),
        };
        board.update_mirroring(cart);
        board
    }

    fn update_mirroring(&self, cart: &mut CartData) {
        cart.mirroring = mirroring_from(self.mirr);
    }

    fn wram_index(&self, cart: &CartData, addr: u16) -> usize {
        let bank = usize::from(self.preg[3] & 0x3F);
        (bank * 8192 + usize::from(addr & 0x1FFF)) % cart.wram.len()
    }

    fn write_param(&mut self, cart: &mut CartData, value: u8) {
        match self.cmd {
            0..=7 => self.creg[usize::from(self.cmd)] = value,
            0x8 => self.preg[3] = value,
            0x9 => self.preg[0] = value,
            0xA => self.preg[1] = value,
            0xB => self.preg[2] = value,
            0xC => {
                self.mirr = value & 3;
                self.update_mirroring(cart);
            }
            0xD => {
                self.irq_a = value;
                self.irq_asserted = false; // X6502_IRQEnd(FCEU_IQEXT)
            }
            0xE => self.irq_count = (self.irq_count & 0xFF00) | u16::from(value),
            0xF => self.irq_count = (self.irq_count & 0x00FF) | (u16::from(value) << 8),
            _ => {}
        }
    }
}

impl Mapper for Mapper069 {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn reset(&mut self, _cart: &mut CartData) {
        self.audio.reset_amplifier();
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn audio_clock(&mut self, machine: crate::machine::Machine) {
        self.audio.clock_region(machine);
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        self.audio.output()
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Sunsoft5B
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    // `$6000-$7FFF` is fully decoded here (WRAM / PRG ROM / open bus), so the
    // default WRAM path is disabled.
    fn wram_enabled(&self) -> bool {
        false
    }

    fn banked_work_ram<'a>(&'a self, cart: &'a CartData) -> Option<&'a [u8]> {
        if cart.wram.len() <= 8192 {
            return None;
        }
        if self.preg[3] & 0xC0 != 0xC0 {
            return Some(&[]);
        }
        let offset = self.wram_index(cart, 0);
        Some(&cart.wram[offset..(offset + 8192).min(cart.wram.len())])
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xA000 {
            i32::from(self.preg[0])
        } else if addr < 0xC000 {
            i32::from(self.preg[1])
        } else if addr < 0xE000 {
            i32::from(self.preg[2])
        } else {
            -1 // ~0 -> last 8 KiB bank
        };
        let b = bank.rem_euclid(banks);
        cart.prg
            .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let bank = if addr < 0xA000 {
            i32::from(self.preg[0])
        } else if addr < 0xC000 {
            i32::from(self.preg[1])
        } else if addr < 0xE000 {
            i32::from(self.preg[2])
        } else {
            -1
        };
        let b = bank.rem_euclid(banks);
        cart.prg
            .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    /// `$6000-$7FFF` read:
    /// `preg[3] & 0xC0 == 0x40` -> open bus, `== 0xC0` -> WRAM, else PRG ROM.
    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match self.preg[3] & 0xC0 {
            0x40 => ctx.open_bus,
            0xC0 => cart.wram[self.wram_index(cart, addr)],
            _ => {
                let banks = i32::max(1, cart.prg.len() as i32 / 8192);
                let b = (i32::from(self.preg[3]) & 0x3F) % banks;
                cart.prg
                    .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
                    .copied()
                    .unwrap_or(0)
            }
        }
    }

    /// WRAM writable only when `(preg[3] & 0xC0) == 0xC0`.
    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (self.preg[3] & 0xC0) == 0xC0 {
            let index = self.wram_index(cart, addr);
            cart.wram[index] = value;
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0xE000 {
            0x8000 => self.cmd = value & 0xF,        // command register
            0xA000 => self.write_param(cart, value), // parameter register
            0xC000 => self.snd_cmd = value,          // 5B audio register select
            _ => {
                // $E000-$FFFF: 5B audio register data; a selector with a
                // nonzero high nibble blocks data writes.
                if self.snd_cmd <= 0x0F {
                    self.sreg[usize::from(self.snd_cmd)] = value;
                    self.audio.write_register(usize::from(self.snd_cmd), value);
                }
            }
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        // D7 clocks the counter even when D0 masks the IRQ output.
        if self.irq_a & 0x80 == 0 {
            return;
        }
        self.irq_count = self.irq_count.wrapping_sub(1);
        if self.irq_count == u16::MAX && self.irq_a & 1 != 0 {
            self.irq_asserted = true;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let b = i32::from(self.creg[usize::from(addr >> 10)]).rem_euclid(banks);
        cart.chr
            .get((b * 1024) as usize | usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let b = i32::from(self.creg[usize::from(addr >> 10)]).rem_euclid(banks);
        let index = (b * 1024) as usize | usize::from(addr & 0x3FF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.cmd);
        w.write_bytes(&self.preg);
        w.write_bytes(&self.creg);
        w.write_u8(self.mirr);
        w.write_u8(self.irq_a);
        w.write_i32(i32::from(self.irq_count));
        w.write_bool(self.irq_asserted);
        w.write_u8(self.snd_cmd);
        w.write_bytes(&self.sreg);
        self.audio.save_state(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.cmd = r.read_u8()?;
        r.read_into(&mut self.preg)?;
        r.read_into(&mut self.creg)?;
        self.mirr = r.read_u8()?;
        self.irq_a = r.read_u8()?;
        self.irq_count = r.read_i32()? as u16;
        self.irq_asserted = r.read_bool()?;
        self.snd_cmd = r.read_u8()?;
        r.read_into(&mut self.sreg)?;
        self.audio.load_state(r)?;
        self.update_mirroring(cart);
        Ok(())
    }
}
