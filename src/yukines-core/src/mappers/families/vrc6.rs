//! Konami VRC6 (iNES mappers 24 / 26).
//!
//! Cartridge mapper family implementation.
//! Copyright (C) 2009-2012 CaH4e3). VRC6 expansion audio synthesis lives in
//! [`crate::audio::vrc6::Vrc6Audio`].

use crate::audio::vrc6::Vrc6Audio;
use crate::audio::AudioChannel;
use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// VRC6 board (mapper 24 Rev A, mapper 26 Rev B).
#[derive(Clone, Debug)]
pub struct MapperVrc6 {
    is26: bool, // Rev B: swaps A1/A0 of the register address
    prg: [u8; 2],
    chr: [u8; 8],
    mirr: u8,
    irq_latch: u8,
    irq_a: u8,
    irq_d: u8,
    irq_count: i32,
    cycle_count: i32,
    irq_asserted: bool,

    // VRC6 expansion audio (two pulse channels + one saw)
    audio: Vrc6Audio,
    vpsg1: [u8; 8], // raw register mirror
    vpsg2: [u8; 4],
}

impl MapperVrc6 {
    /// iNES mapper 24 (VRC6 Rev A).
    pub fn create24(cart: &mut CartData) -> MapperVrc6 {
        MapperVrc6::new(cart, false)
    }

    /// iNES mapper 26 (VRC6 Rev B); only this variant maps WRAM at `$6000-$7FFF`.
    pub fn create26(cart: &mut CartData) -> MapperVrc6 {
        MapperVrc6::new(cart, true)
    }

    fn new(cart: &mut CartData, is26: bool) -> MapperVrc6 {
        let mut board = MapperVrc6 {
            is26,
            prg: [0; 2],
            chr: [0; 8],
            mirr: 0,
            irq_latch: 0,
            irq_a: 0,
            irq_d: 0,
            irq_count: 0,
            cycle_count: 0,
            irq_asserted: false,
            audio: Vrc6Audio::new(),
            vpsg1: [0; 8],
            vpsg2: [0; 4],
        };
        for (i, slot) in board.chr.iter_mut().enumerate() {
            *slot = i as u8;
        }
        board.update_mirroring(cart);
        board
    }

    fn prg_banks16(cart: &CartData) -> i32 {
        i32::max(1, cart.prg.len() as i32 / 16384)
    }

    fn prg_banks8(cart: &CartData) -> i32 {
        i32::max(1, cart.prg.len() as i32 / 8192)
    }

    fn chr_banks1(cart: &CartData) -> i32 {
        i32::max(1, cart.chr.len() as i32 / 1024)
    }

    fn update_mirroring(&mut self, cart: &mut CartData) {
        cart.mirroring = match self.mirr & 3 {
            0 => Mirroring::Vertical,
            1 => Mirroring::Horizontal,
            2 => Mirroring::SingleLow,
            _ => Mirroring::SingleHigh,
        };
    }

    /// CPU read of `$8000-$FFFF`.
    pub fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        if addr < 0xC000 {
            // $8000-$BFFF = 16KB PRG bank prg[0]
            let bank = i32::from(self.prg[0]).rem_euclid(Self::prg_banks16(cart));
            return cart
                .prg
                .get((bank * 16384) as usize | (addr & 0x3FFF) as usize)
                .copied()
                .unwrap_or(0);
        }
        if addr < 0xE000 {
            let bank = i32::from(self.prg[1]).rem_euclid(Self::prg_banks8(cart));
            return cart
                .prg
                .get((bank * 8192) as usize | (addr & 0x1FFF) as usize)
                .copied()
                .unwrap_or(0);
        }
        // $E000-$FFFF = last 8KB (~0)
        let bank = Self::prg_banks8(cart) - 1;
        cart.prg
            .get((bank * 8192) as usize | (addr & 0x1FFF) as usize)
            .copied()
            .unwrap_or(0)
    }

    /// CPU write to `$8000-$FFFF`.
    pub fn write_prg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let mut a = addr;
        if self.is26 {
            a = (a & 0xFFFC) | ((a >> 1) & 1) | ((a << 1) & 2);
        }

        if (0x9000..=0xB002).contains(&a) {
            self.write_sound(a, value);
            return;
        }

        match a & 0xF003 {
            0x8000 => self.prg[0] = value,
            0xB003 => {
                self.mirr = (value >> 2) & 3;
                self.update_mirroring(cart);
            }
            0xC000 => self.prg[1] = value,
            0xD000 => self.chr[0] = value,
            0xD001 => self.chr[1] = value,
            0xD002 => self.chr[2] = value,
            0xD003 => self.chr[3] = value,
            0xE000 => self.chr[4] = value,
            0xE001 => self.chr[5] = value,
            0xE002 => self.chr[6] = value,
            0xE003 => self.chr[7] = value,
            0xF000 => {
                self.irq_latch = value;
                self.irq_asserted = false;
            }
            0xF001 => {
                self.irq_a = value & 2;
                self.irq_d = value & 1;
                if (value & 2) != 0 {
                    self.irq_count = i32::from(self.irq_latch);
                }
                self.cycle_count = 0;
                self.irq_asserted = false;
            }
            0xF002 => {
                self.irq_a = self.irq_d;
                self.irq_asserted = false;
            }
            _ => {}
        }
    }

    // VRC6SW: audio register writes ($9000-$9002 pulse 1, $9003 audio control,
    // $A000-$A002 pulse 2, $B000-$B002 saw).
    fn write_sound(&mut self, a: u16, value: u8) {
        let s = a & 0xF003;
        if s == 0x9003 {
            self.vpsg1[3] = value;
            self.audio.write_control(value);
        } else if (0x9000..=0x9002).contains(&s) {
            self.vpsg1[(s & 3) as usize] = value;
            self.audio.write_pulse(0, (s & 3) as usize, value);
        } else if (0xA000..=0xA002).contains(&s) {
            self.vpsg1[4 | (s & 3) as usize] = value;
            self.audio.write_pulse(1, (s & 3) as usize, value);
        } else if (0xB000..=0xB002).contains(&s) {
            self.vpsg2[(s & 3) as usize] = value;
            self.audio.write_saw((s & 3) as usize, value);
        }
    }

    /// PPU read with 1 KiB CHR banking.
    pub fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let addr = addr & 0x1FFF;
        let bank = i32::from(self.chr[(addr >> 10) as usize]).rem_euclid(Self::chr_banks1(cart));
        cart.chr
            .get((bank * 1024) as usize | (addr & 0x3FF) as usize)
            .copied()
            .unwrap_or(0)
    }

    /// PPU write (CHR RAM boards only).
    pub fn write_chr(&self, cart: &mut CartData, addr: u16, value: u8) {
        if cart.chr_is_ram {
            let index = (addr & 0x1FFF) as usize;
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    // VRC6IRQHook: prescaler of 341 PPU dots = ~113.67 CPU cycles per count.
    /// Clocks the IRQ prescaler once per CPU cycle.
    pub fn tick_irq(&mut self) {
        if self.irq_a == 0 {
            return;
        }
        self.cycle_count += 3;
        while self.cycle_count >= 341 {
            self.cycle_count -= 341;
            self.irq_count += 1;
            if self.irq_count == 0x100 {
                self.irq_count = i32::from(self.irq_latch);
                self.irq_asserted = true;
            }
        }
    }

    /// Serializes the board in canonical save-state order.
    pub fn save_core(&self, w: &mut StateWriter) {
        w.write_bytes(&self.prg);
        w.write_bytes(&self.chr);
        w.write_u8(self.mirr);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_a);
        w.write_u8(self.irq_d);
        w.write_i32(self.irq_count);
        w.write_i32(self.cycle_count);
        w.write_bool(self.irq_asserted);
        w.write_bytes(&self.vpsg1);
        w.write_bytes(&self.vpsg2);
        self.audio.save_state(w);
    }

    /// Restores the state written by [`MapperVrc6::save_core`].
    pub fn load_core(&mut self, cart: &mut CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.prg)?;
        r.read_into(&mut self.chr)?;
        self.mirr = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_a = r.read_u8()?;
        self.irq_d = r.read_u8()?;
        self.irq_count = r.read_i32()?;
        self.cycle_count = r.read_i32()?;
        self.irq_asserted = r.read_bool()?;
        r.read_into(&mut self.vpsg1)?;
        r.read_into(&mut self.vpsg2)?;
        self.audio.load_state(r)?;
        self.update_mirroring(cart);
        Ok(())
    }
}

impl Mapper for MapperVrc6 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart, self.is26);
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    // only mapper 26 maps WRAM at $6000-$7FFF
    fn wram_enabled(&self) -> bool {
        self.is26
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return cart
                .wram
                .get((addr & 0x1FFF) as usize)
                .copied()
                .unwrap_or(0);
        }
        self.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return cart
                .wram
                .get((addr & 0x1FFF) as usize)
                .copied()
                .unwrap_or(0);
        }
        self.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            let index = (addr & 0x1FFF) as usize;
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
            return;
        }
        self.write_prg(cart, addr, value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.tick_irq();
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.write_chr(cart, addr, value);
    }

    fn audio_clock(&mut self, _machine: crate::Machine) {
        self.audio.clock();
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        self.audio.output()
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Vrc6
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.save_core(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.load_core(cart, r)
    }
}
