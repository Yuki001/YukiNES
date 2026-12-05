//! Triangle channel ultrasonic-alias and audible-wave tests (P2/T07 gate).

use yukines_core::bus::Bus;
use yukines_core::machine::Machine;
use yukines_core::mappers::m000_099::mapper000::MapperNrom;
use yukines_core::rom::{CartData, Cartridge};

fn create_triangle(period: u16) -> Bus {
    let cart = Cartridge::new(
        CartData {
            prg: vec![0u8; 32768],
            chr: vec![0u8; 8192],
            chr_is_ram: true,
            ..CartData::default()
        },
        Box::new(MapperNrom::new()),
    );
    let mut bus = Bus::new(cart, None, Machine::Ntsc);
    bus.apu.enable_pulse1 = false;
    bus.apu.enable_pulse2 = false;
    bus.apu.enable_noise = false;
    bus.apu.enable_dmc = false;
    bus.apu.enable_expansion = false;

    bus.cpu_write(0x4015, 0x04, 0);
    bus.cpu_write(0x4008, 0xFF, 0);
    bus.cpu_write(0x400A, period as u8, 0);
    bus.cpu_write(0x400B, (0x08 | ((period >> 8) & 7)) as u8, 0);
    bus
}

fn render_peak_to_peak(bus: &mut Bus) -> i32 {
    // Cross the first quarter-frame so the linear counter is loaded, then
    // render enough host samples to distinguish a tone from a held DAC.
    for _ in 0..12_000 {
        bus.tick_apu();
    }
    let mut samples = vec![0i16; bus.apu.available()];
    bus.apu.read_samples(&mut samples);
    let mut min = i16::MAX;
    let mut max = i16::MIN;
    for sample in samples {
        min = min.min(sample);
        max = max.max(sample);
    }
    max as i32 - min as i32
}

#[test]
fn ultrasonic_period0_does_not_alias_into_host_audio() {
    assert_eq!(0, render_peak_to_peak(&mut create_triangle(0)));
}

#[test]
fn ultrasonic_period1_does_not_alias_into_host_audio() {
    assert_eq!(0, render_peak_to_peak(&mut create_triangle(1)));
}

#[test]
fn audible_period_still_produces_triangle_wave() {
    assert!(render_peak_to_peak(&mut create_triangle(32)) > 1_000);
}
