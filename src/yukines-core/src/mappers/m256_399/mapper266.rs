//! Mapper 266 — City Fight VRC4 derivative.

use crate::audio::AudioChannel;
use crate::error::EmuResult;
use crate::mappers::common::nes2_vrc24::Nes2Vrc24Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

// The speech stream rests near the middle of the 4-bit DAC range.
const DAC_IDLE: u8 = 7;

pub struct Mapper266 {
    core: Nes2Vrc24Core,
    ext_prg: u8,
    pcm: u8,
}

impl Mapper266 {
    pub fn new(cart: &mut CartData) -> Mapper266 {
        let mut mapper = Mapper266 {
            core: Nes2Vrc24Core::new(true, true, 0x04, 0x08),
            ext_prg: 0,
            pcm: DAC_IDLE,
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        let bank = i32::from(self.ext_prg);
        for slot in 0..4 {
            self.core.prg8[slot] = bank * 4 + slot as i32;
        }
        self.core.sync_chr(0x1FF, 0);
        self.core.sync_mirror(cart);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let decoded = self.core.decode_reg(addr);
        if decoded & 0xF003 == 0x9003 {
            // A11 selects one of two independent latches on the external port.
            if addr & 0x800 == 0 {
                self.ext_prg = (value >> 2) & 3;
                self.sync(cart);
            } else {
                self.pcm = value & 0x0f;
            }
            return;
        }
        if decoded & 0xF003 == 0x9001 {
            return;
        }
        if self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper266 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Dmc
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        // The board holds this level until the next write. Its own DAC
        // shares the mixer control with DMC but does not drive $4011.
        (f32::from(self.pcm) - f32::from(DAC_IDLE)) / 16.0
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.ext_prg = 0;
        self.pcm = DAC_IDLE;
        self.core.clear();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            (addr >> 8) as u8
        } else {
            self.core.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            let addr = (addr & !0x6000) | ((addr << 1) & 0x4000) | ((addr >> 1) & 0x2000);
            self.write_reg(cart, addr, value);
        }
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        (addr >> 8) as u8
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.core.tick_vrc4_irq();
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], &mut [], addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        // Old snapshots stored value >> 2, leaving D7 clear. Both latches
        // fit in that same byte, keeping the rest of the state aligned.
        w.write_u8(0x80 | (self.pcm << 2) | self.ext_prg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        let latches = r.read_u8()?;
        self.ext_prg = latches & 3;
        self.pcm = if latches & 0x80 != 0 {
            (latches >> 2) & 0x0f
        } else {
            DAC_IDLE
        };
        self.sync(cart);
        Ok(())
    }
}
