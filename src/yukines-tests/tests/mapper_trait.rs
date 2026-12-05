//! Mapper trait defaults (P0): capability flags, expansion-audio mixing and
//! trainer installation. Guards the "default is conservative" contract that
//! declares optional mapper bus hooks via capability flags.

use yukines_core::audio::AudioChannel;
use yukines_core::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use yukines_core::rom::CartData;

struct Nrom;

impl Mapper for Nrom {
    fn cpu_read(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }
    fn peek_cpu(&self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }
    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &CpuBusCtx) {}
    fn ppu_read(&mut self, _cart: &CartData, _addr: u16, _ctx: &PpuBusCtx) -> u8 {
        0
    }
    fn ppu_write(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &PpuBusCtx) {}
}

struct Ch;

impl Mapper for Ch {
    fn cpu_read(&mut self, _c: &CartData, _a: u16, _x: &CpuBusCtx) -> u8 {
        0
    }
    fn peek_cpu(&self, _c: &CartData, _a: u16, _x: &CpuBusCtx) -> u8 {
        0
    }
    fn cpu_write(&mut self, _c: &mut CartData, _a: u16, _v: u8, _x: &CpuBusCtx) {}
    fn ppu_read(&mut self, _c: &CartData, _a: u16, _x: &PpuBusCtx) -> u8 {
        0
    }
    fn ppu_write(&mut self, _c: &mut CartData, _a: u16, _v: u8, _x: &PpuBusCtx) {}
    fn expansion_audio_level(&self, _c: &CartData) -> f32 {
        0.5
    }
    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Vrc6
    }
}

#[test]
fn default_capability_flags_are_conservative() {
    let m = Nrom;
    assert!(!m.has_exp_reads());
    assert!(!m.irq_line());
    assert!(!m.wants_cpu_tick());
    assert!(!m.wants_audio_clock());
    assert!(!m.wants_audio_frame_clock());
    assert!(m.wram_enabled());
    assert!(!m.handles_nametables());
    assert!(!m.handles_cpu_ram_window());
    assert_eq!(m.hard_reset_pc(&CartData::default()), None);
    assert_eq!(m.expansion_audio_channel(), AudioChannel::Count);
    assert_eq!(m.expansion_audio_level(&CartData::default()), 0.0);
    assert!(m.get_battery_blocks().is_empty());
}

#[test]
fn default_expansion_mix_uses_channel_gain() {
    let m = Ch;
    let mut gains = [1.0f32; AudioChannel::COUNT];
    gains[AudioChannel::Vrc6.index()] = 0.25;
    assert_eq!(m.mix_expansion_audio(&CartData::default(), &gains), 0.125);
    // An unmapped channel yields 0.0 instead of indexing out of bounds.
    let short: [f32; 0] = [];
    assert_eq!(m.mix_expansion_audio(&CartData::default(), &short), 0.0);
}

#[test]
fn default_trainer_install_uses_wram_window() {
    let mut cart = CartData::default();
    let trainer = vec![0x5Au8; 512];
    let mut mapper = Nrom;
    mapper.load_trainer(&mut cart, &trainer);
    assert_eq!(&cart.wram[0x1000..0x1200], &trainer[..]);
}

#[test]
fn default_cpu_expansion_read_returns_open_bus() {
    let mut mapper = Nrom;
    let ctx = CpuBusCtx {
        open_bus: 0xA5,
        ..CpuBusCtx::default()
    };
    assert_eq!(mapper.cpu_read_exp(&CartData::default(), 0x5000, &ctx), 0xA5);
    assert_eq!(mapper.cpu_read_wram(&CartData::default(), 0x6000, &ctx), 0xA5);
    assert_eq!(mapper.cpu_read_ram_window(&CartData::default(), 0x0800), 0xFF);
}
