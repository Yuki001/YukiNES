//! Mapper 177: educational cartridges with an ABM speech port.
//! On PC Vivaz, D5 enables a pattern latch clocked by PPU A13 instead of
//! selecting the nametable layout.
use crate::audio::AudioChannel;
use crate::error::EmuResult;
use crate::mappers::common::lpc10::Speech;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper177 {
    reg: u8,
    vivaz: bool,
    chr_page: u8,
    a13: bool,
    speech: Speech,
}

impl Mapper177 {
    pub fn new(cart: &mut CartData) -> Self {
        Self {
            reg: 0,
            vivaz: cart.submapper == 1,
            chr_page: 0,
            a13: false,
            speech: Speech::abm(),
        }
    }

    fn update_mirroring(&self, cart: &mut CartData) {
        if !self.vivaz {
            cart.mirroring = if self.reg & 0x20 != 0 {
                Mirroring::Horizontal
            } else {
                Mirroring::Vertical
            };
        }
    }

    fn chr_index(&self, addr: u16) -> usize {
        if self.vivaz && self.reg & 0x20 != 0 {
            let page = if addr & 0x1000 == 0 { self.chr_page } else { 3 };
            (usize::from(page) << 12) | usize::from(addr & 0xFFF)
        } else {
            usize::from(addr & 0x1FFF)
        }
    }

    fn ram_index(&self, cart: &CartData, addr: u16) -> usize {
        let pages = (cart.wram.len() / 8192).max(1);
        (usize::from(self.reg >> 6) % pages) * 8192 + usize::from(addr & 0x1FFF)
    }
}

impl Mapper for Mapper177 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
        self.update_mirroring(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.speech.reset();
        self.update_mirroring(cart);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        cart.wram
            .get(self.ram_index(cart, addr))
            .copied()
            .unwrap_or(ctx.open_bus)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _: &CpuBusCtx) {
        let index = self.ram_index(cart, addr);
        if let Some(cell) = cart.wram.get_mut(index) {
            *cell = val;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = usize::from(self.reg & 31) % cart.prg_bank_count(32768);
        cart.prg
            .get(bank * 32768 + usize::from(addr & 0x7FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.reg = value;
        self.update_mirroring(cart);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn peek_cpu_exp(&self, _: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x5000 {
            self.speech.status()
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_exp(&mut self, _: &mut CartData, addr: u16, val: u8, _: &CpuBusCtx) {
        if addr == 0x5002 {
            self.speech.write(val);
        }
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }
    fn cpu_tick(&mut self, _: &mut CartData, ctx: &CpuBusCtx) {
        self.speech.tick(ctx.machine.cpu_rate() as u32);
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }
    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Dmc
    }
    fn expansion_audio_level(&self, _: &CartData) -> f32 {
        self.speech.level()
    }

    fn observes_ppu_bus(&self) -> bool {
        self.vivaz
    }

    fn ppu_clock(&mut self, _: &mut CartData, addr: u16, ctx: &PpuBusCtx) {
        if !self.vivaz || ctx.display_only {
            return;
        }
        let a13 = addr & 0x2000 != 0;
        if a13 && !self.a13 && self.reg & 0x20 != 0 {
            self.chr_page = (addr >> 8) as u8 & 3;
        }
        self.a13 = a13;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        cart.chr
            .get(self.chr_index(addr) % cart.chr.len().max(1))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        if cart.chr_is_ram {
            let index = self.chr_index(addr) % cart.chr.len().max(1);
            if let Some(cell) = cart.chr.get_mut(index) {
                *cell = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
        w.write_bytes(b"L177");
        w.write_u8(self.chr_page);
        w.write_bool(self.a13);
        self.speech.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        if r.consume_prefix(b"L177") {
            self.chr_page = r.read_u8()? & 3;
            self.a13 = r.read_bool()?;
            self.speech.load(r)?;
        } else {
            self.chr_page = 0;
            self.a13 = false;
            self.speech.reset();
        }
        self.update_mirroring(cart);
        Ok(())
    }
}
