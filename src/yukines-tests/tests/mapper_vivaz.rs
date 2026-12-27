//! PC Vivaz pattern latch and speech port.

use yukines_tests::nes2_spec::assert_case_passes;

#[test]
fn m177_vivaz_ram_and_speech() {
    assert_case_passes("extended/mapper_vivaz.json", "m177_vivaz_ram_and_speech");
}

use yukines_core::{mappers::PpuBusCtx, Emulator};
use yukines_tests::synthetic_rom::{build, Spec};

fn machine() -> Emulator {
    let mut rom = build(Spec {
        mapper: 177,
        submapper: 1,
        prg_banks16k: 64,
        chr_banks8k: 0,
        prg_ram_byte10: 9,
        ..Spec::default()
    });
    rom[11] = 8;
    let mut e = Emulator::new();
    e.config.auto_patch = false;
    e.config.load_battery_from_disk = false;
    e.config.auto_save_battery = false;
    e.load_rom_from_bytes(&rom, "vivaz.nes").unwrap();
    e
}

#[test]
fn vivaz_samples_a8_a9_only_on_a13_rise() {
    let mut e = machine();
    e.bus_mut().cpu_write(0x8000, 32, 0);
    let c = e.cart_mut();
    let ctx = &PpuBusCtx::default();
    for page in 0..4 {
        c.ppu_clock(0, ctx);
        c.ppu_clock(0x2000 | (page << 8), ctx);
        c.ppu_write(0x134, 0x40 + page as u8, ctx);
    }
    assert_eq!(c.ppu_read(0x1134, ctx), 0x43);
    c.ppu_clock(0, ctx);
    c.ppu_clock(0x2200, ctx);
    c.ppu_clock(0x2100, ctx);
    assert_eq!(c.ppu_read(0x134, ctx), 0x42);
    let mut other = machine();
    other.load_state(&e.save_state().unwrap()).unwrap();
    let c = other.cart_mut();
    c.ppu_clock(0x2100, ctx);
    assert_eq!(c.ppu_read(0x134, ctx), 0x42);
    c.ppu_clock(0, ctx);
    c.ppu_clock(
        0x2100,
        &PpuBusCtx {
            display_only: true,
            ..Default::default()
        },
    );
    assert_eq!(c.ppu_read(0x134, ctx), 0x42);
    c.ppu_clock(0x2100, ctx);
    assert_eq!(c.ppu_read(0x134, ctx), 0x41);
}

#[test]
fn abm_speech_restores_partial_command_and_excitation() {
    let mut e = machine();
    for _ in 0..45000 {
        e.bus_mut().tick_cart();
    }
    e.bus_mut().cpu_write(0x5002, 0x4a, 0);
    for _ in 0..10 {
        e.bus_mut().tick_cart();
    }
    let mut other = machine();
    other.load_state(&e.save_state().unwrap()).unwrap();
    for emu in [&mut e, &mut other] {
        // Finish the PE command, then send noise, silence and stop.
        for byte in [0x30, 0xfc, 0x13, 0x80, 0x07] {
            emu.bus_mut().cpu_write(0x5002, byte, 0);
        }
    }
    let output = |e: &Emulator| e.cart().mapper.expansion_audio_level(&e.cart().data);
    let mut audible = false;
    for i in 0..46000 {
        e.bus_mut().tick_cart();
        other.bus_mut().tick_cart();
        if i == 257 {
            other.load_state(&e.save_state().unwrap()).unwrap();
        }
        assert_eq!(output(&e), output(&other));
        audible |= output(&e) != 0.0;
    }
    assert!(audible);
    assert_eq!(other.bus().peek(0x5000), 0x8f);
}

#[test]
fn vivaz_speech_reaches_the_apu_mixer() {
    let mut e = machine();
    let bus = e.bus_mut();
    for _ in 0..45000 {
        bus.tick_cart();
    }
    for byte in [0x4a, 0x30, 0xfc, 0x13, 0x80, 0x07] {
        bus.cpu_write(0x5002, byte, 0);
    }
    bus.apu.clear_samples();
    bus.apu.channel_enabled.fill(false);
    bus.apu.channel_enabled[yukines_core::audio::AudioChannel::Dmc.index()] = true;
    for _ in 0..46000 {
        bus.tick_cart();
        bus.apu.tick(&mut bus.input, &mut bus.cart, bus.machine);
    }
    let mut samples = vec![0; bus.apu.available()];
    bus.apu.read_samples(&mut samples);
    assert!(samples.iter().any(|&v| v != 0));
}
