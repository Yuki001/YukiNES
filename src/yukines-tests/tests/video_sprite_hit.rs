#![allow(non_snake_case)]

//! 2005 sprite-hit ROMs, which report through the on-screen text console (P3/T09).

use yukines_core::Emulator;
use yukines_tests::{
    console,
    synthetic_rom::{build, Spec},
    testrom_path,
};

fn sprite_hit(name: &str) {
    console::assert_passed(&testrom_path(&format!("sprite_hit/{name}.nes")), 900, |_| {});
}

#[test]
fn sprite_zero_hits_when_only_the_first_pixel_overlaps() {
    let mut rom = build(Spec::default());
    let chr_start = 16 + 16 * 1024;
    // Tile zero in both pattern tables has just one opaque pixel in each row.
    rom[chr_start..chr_start + 8].fill(0x80);
    rom[chr_start + 0x1000..chr_start + 0x1008].fill(0x80);

    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&rom, "sprite-zero-left-edge.nes")
        .unwrap();
    let bus = emu.bus_mut();
    bus.ppu.oam.fill(0xFF);
    bus.ppu.oam[..4].copy_from_slice(&[19, 0, 0, 0]);
    bus.ppu.write_register(0, 0x10, &mut bus.cart, None);
    bus.ppu.write_register(1, 0x1E, &mut bus.cart, None);

    while bus.ppu.scanline != 20 || bus.ppu.dot != 4 {
        bus.tick_ppu();
    }

    let status = bus.ppu.read_register(2, &mut bus.cart, None);
    assert_ne!(status & 0x40, 0);
}

#[test]
fn test_passes__name_01_basics() {
    sprite_hit("01.basics");
}

#[test]
fn test_passes__name_02_alignment() {
    sprite_hit("02.alignment");
}

#[test]
fn test_passes__name_03_corners() {
    sprite_hit("03.corners");
}

#[test]
fn test_passes__name_04_flip() {
    sprite_hit("04.flip");
}

#[test]
fn test_passes__name_05_left_clip() {
    sprite_hit("05.left_clip");
}

#[test]
fn test_passes__name_06_right_edge() {
    sprite_hit("06.right_edge");
}

#[test]
fn test_passes__name_07_screen_bottom() {
    sprite_hit("07.screen_bottom");
}

#[test]
fn test_passes__name_08_double_height() {
    sprite_hit("08.double_height");
}

#[test]
fn test_passes__name_09_timing_basics() {
    sprite_hit("09.timing_basics");
}

#[test]
fn test_passes__name_10_timing_order() {
    sprite_hit("10.timing_order");
}

#[test]
fn test_passes__name_11_edge_timing() {
    sprite_hit("11.edge_timing");
}
