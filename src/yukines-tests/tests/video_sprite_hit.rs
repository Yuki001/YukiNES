#![allow(non_snake_case)]

//! Sprite memory timing and the 2005 sprite-hit ROMs (P3/T09).

use yukines_core::Emulator;
use yukines_tests::{
    console,
    synthetic_rom::{build, Spec},
    testrom_path,
};

fn sprite_hit(name: &str) {
    console::assert_passed(
        &testrom_path(&format!("sprite_hit/{name}.nes")),
        900,
        |_| {},
    );
}

#[test]
fn late_oam_dma_cannot_overwrite_the_first_sprites_when_rendering_resumes() {
    let mut rom = build(Spec::default());
    // LDA #$07, STA $4014, NOP. The DMA holds the following opcode fetch.
    rom[16..22].copy_from_slice(&[0xa9, 7, 0x8d, 0x14, 0x40, 0xea]);
    rom[16 + 0x3ffc..16 + 0x3ffe].copy_from_slice(&0x8000u16.to_le_bytes());
    for mask in [0, 0x08, 0x10, 0x18] {
        let mut emu = Emulator::new();
        emu.load_rom_from_bytes(&rom, "late-oam-dma.nes").unwrap();
        emu.step_cpu();
        let bus = emu.bus_mut();
        bus.ram[0x700..0x780].fill(0x21);
        bus.ram[0x780..0x800].fill(0xff);
        bus.ppu.oam.fill(0);
        bus.ppu.oam_addr = 0;
        bus.cpu_write(0x2001, mask, 0);
        bus.ppu.scanline = 258;
        bus.ppu.dot = 206;
        emu.step_cpu();
        assert!(emu.cpu().oam_dma_active());
        let pending = emu.save_state().unwrap();

        for restore in [false, true] {
            if restore {
                emu.load_state(&pending).unwrap();
            }
            emu.step_cpu();
            assert!(!emu.cpu().oam_dma_active());
            let ppu = &emu.bus().ppu;
            assert_eq!(ppu.scanline, 1);
            // The transfer begins in vblank. Its tail crosses the OAMADDR
            // reset on pre-render dot 257 and ends during visible rendering.
            assert_eq!(ppu.oam[..128], [0x21; 128]);
            assert_eq!(&ppu.oam[128..132], &[0xff, 0xff, 0xe3, 0xff]);
            if mask == 0 {
                assert_eq!(&ppu.oam[252..], &[0xff, 0xff, 0xe3, 0xff]);
            } else {
                assert_eq!(&ppu.oam[136..], &[0; 120]);
            }
        }
    }
}

#[test]
fn ppudata_and_oam_delays_survive_forced_blank_and_restore() {
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&build(Spec::default()), "mask-delays.nes")
        .unwrap();
    let bus = emu.bus_mut();
    bus.ppu.write_register(6, 0x20, &mut bus.cart, None);
    bus.ppu.write_register(6, 0, &mut bus.cart, None);
    bus.ppu.commit_pending_v();
    bus.ppu.scanline = 8;
    bus.ppu.dot = 0;
    bus.ppu.oam.fill(0x55);
    bus.ppu.oam[..8].fill(0x22);
    bus.ppu.write_register(1, 8, &mut bus.cart, None);
    for _ in 0..3 {
        bus.tick_ppu();
    }
    bus.ppu.read_register(7, &mut bus.cart, None);
    for _ in 0..3 {
        bus.tick_ppu();
    }
    // At dot 6 the read still has one dot to go. Blanking starts a
    // separate three-dot delay for corruption of OAM row four.
    bus.ppu.write_register(1, 0, &mut bus.cart, None);
    let pending = emu.save_state().unwrap();
    for blank_dots in 0..=4 {
        emu.load_state(&pending).unwrap();
        let bus = emu.bus_mut();
        for _ in 0..blank_dots {
            bus.tick_ppu();
        }
        bus.ppu.write_register(7, 0xa5, &mut bus.cart, None);
        let address = if blank_dots == 0 { 0x2000 } else { 0x2001 };
        assert_eq!(bus.ppu.peek_nametable(&bus.cart, None, address), 0xa5);
        bus.ppu.write_register(1, 8, &mut bus.cart, None);
        bus.tick_ppu();
        let expected = if blank_dots < 3 { 0x55 } else { 0x22 };
        assert_eq!(&bus.ppu.oam[32..40], &[expected; 8], "blank {blank_dots}");
    }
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
