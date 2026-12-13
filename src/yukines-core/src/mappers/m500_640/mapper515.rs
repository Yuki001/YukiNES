//! NES 2.0 mapper 515 — Family Noraebang (Korean karaoke system).
//!
//! Cartridge mapper implementation.
//!
//! The board is a plain latch board (`$8000-$FFFF` selects the 16 KiB PRG
//! window) with a YM2413 (OPLL) FM synth on `$6000-$6FFF` and a microphone
//! ADC readback at `$6003`/`$6007`/... (bit-reversed serial data).

use crate::audio::channel::{calibration, AudioChannel};
use crate::audio::opll::{Opll, TONE_2413};
use crate::error::EmuResult;
use crate::machine::Machine;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// OPLL sample rate (YM2413 clock / 72).
const OPLL_RATE: u32 = 49716;

/// Mapper 515 (Family Noraebang).
pub struct Mapper515 {
    latch: u8,
    adc_data: u8,
    opll: Opll,
    opll_timer: f64,
    opll_out: i32,
    machine: Machine,
}

impl Mapper515 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper515 {
        Mapper515 {
            latch: 0,
            adc_data: 0,
            opll: Opll::new(3579545, OPLL_RATE, TONE_2413),
            opll_timer: 0.0,
            opll_out: 0,
            machine: Machine::Ntsc,
        }
    }

    fn cpu_rate(&self) -> f64 {
        match self.machine {
            Machine::Pal => 1662607.0,
            Machine::Dendy => 1773447.5,
            Machine::Ntsc => 1789772.5,
        }
    }

    /// 16 KiB PRG window: `latch & $3F`, optionally relocated into the last
    /// 1 MiB of PRG ROM (Chinese internal-ROM banks).
    fn read_prg(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        let prg16_count = usize::max(1, cart.prg.len() / 16384);
        let bank = if addr < 0xC000 {
            let mut bank = u64::from(self.latch & 0x3F);
            if (self.latch & 0x80) != 0 {
                bank = bank.wrapping_add((prg16_count as u64).wrapping_sub(64));
            }
            (bank % prg16_count as u64) as usize
        } else {
            prg16_count - 1
        };
        let offset = (bank * 16384) | usize::from(addr & 0x3FFF);
        cart.prg.get(offset).copied().unwrap_or(0)
    }
}

impl Mapper for Mapper515 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn audio_clock(&mut self, machine: Machine) {
        self.machine = machine;
        self.opll_timer += 1.0;
        let cycles_per_sample = self.cpu_rate() / f64::from(OPLL_RATE);
        if self.opll_timer >= cycles_per_sample {
            self.opll_timer -= cycles_per_sample;
            self.opll_out = i32::from(self.opll.calc()).clamp(-4096, 4096);
        }
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        self.opll_out as f32 * calibration::VRC7_STEP
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Vrc7
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_prg(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_prg(cart, addr, ctx)
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x6000..0x7000).contains(&addr) && addr & 3 == 3 {
            self.adc_data & 0x80
        } else {
            ctx.open_bus
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x6000..0x7000).contains(&addr) && (addr & 3) == 3 {
            let ret = self.adc_data & 0x80;
            self.adc_data <<= 1;
            return ret;
        }
        ctx.open_bus
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x6000..0x7000).contains(&addr) {
            self.opll.write_io(u32::from(addr & 1), value);
        }
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        if (0xC000..0xD000).contains(&addr) {
            // Microphone ADC trigger; the latch is left untouched.
            if (addr & 3) == 2 {
                self.adc_data = 0;
            }
        } else {
            self.latch = value;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        cart.chr
            .get(usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        if let Some(slot) = cart.chr.get_mut(usize::from(addr & 0x1FFF)) {
            *slot = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.latch);
        w.write_u8(self.adc_data);
        w.write_f64(self.opll_timer);
        w.write_i32(self.opll_out);
        self.opll.save_state(w);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latch = r.read_u8()?;
        self.adc_data = r.read_u8()?;
        self.opll_timer = r.read_f64()?;
        self.opll_out = r.read_i32()?;
        self.opll.load_state(r)?;
        Ok(())
    }
}
