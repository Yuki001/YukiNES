//! BBK Voice No. 2. Four independently selected PRG banks expose both the
//! base software and lessons. The keyboard uses the standard parallel port.
use crate::audio::AudioChannel;
use crate::error::EmuResult;
use crate::mappers::common::lpc10::Speech;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub(crate) struct BbkVoice {
    banks: [u8; 4],
    speech: Speech,
}

impl BbkVoice {
    pub(crate) fn new() -> Self {
        Self {
            banks: [0, 1, 0x7e, 0x7f],
            speech: Speech::bbk(),
        }
    }
}

impl Mapper for BbkVoice {
    fn power_on(&mut self, _: &mut CartData) {
        *self = Self::new();
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.power_on(cart);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn peek_cpu_exp(&self, _: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x5000..=0x5003 => self.banks[usize::from(addr & 3)],
            0x5007 => self.speech.status(),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write_exp(&mut self, _: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        match addr {
            0x5000..=0x5003 => self.banks[usize::from(addr & 3)] = value,
            0x5007 => self.speech.write(value),
            0x5027 if value & 1 == 0 => self.speech.reset(),
            _ => {}
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _: &CpuBusCtx) -> u8 {
        let bank = self.banks[usize::from(addr >> 13 & 3)];
        // A7 selects the smaller lesson ROM, whose A6 bank line is absent.
        let page = if bank & 0x80 != 0 { bank & 0xbf } else { bank };
        cart.read_prg_bank(i32::from(page), 8192, usize::from(addr & 0x1fff))
    }

    fn cpu_write(&mut self, _: &mut CartData, _: u16, _: u8, _: &CpuBusCtx) {}

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        cart.read_chr_bank(0, 8192, usize::from(addr & 0x1fff))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        cart.write_chr_bank(0, 8192, usize::from(addr & 0x1fff), value);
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

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.banks);
        self.speech.save(w);
    }
    fn load_state(&mut self, _: &mut CartData, r: &mut StateReader<'_>, _: i32) -> EmuResult<()> {
        r.read_into(&mut self.banks)?;
        self.speech.load(r)
    }
}
