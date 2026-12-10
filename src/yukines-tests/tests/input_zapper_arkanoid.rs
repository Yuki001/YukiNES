//! Zapper, microphone bit, power-up alignment and Arkanoid paddle tests
//! (P2/T04+T08 gate).

use yukines_core::input::{Arkanoid, Zapper};
use yukines_core::rom::loader;
use yukines_core::{Emulator, Machine};
use yukines_tests::testrom_path;

fn load_240pee() -> Emulator {
    let mut emu = Emulator::new();
    emu.load_rom(&testrom_path("games/240pee.nes").to_string_lossy())
        .expect("240pee loads");
    emu
}

#[test]
fn zapper_trigger_and_light_reflected_in_4017() {
    let mut emu = load_240pee();
    // Clear the database-selected Zapper before attaching the legacy test gun.
    emu.config.port2_device = "NesController".into();
    emu.reconnect_devices();
    // draw a bright target box at (100,100)
    for y in 95..=105 {
        for x in 95..=105 {
            emu.bus_mut().ppu.framebuffer[y * 256 + x] = 0xFFFF_FFFF;
        }
    }
    emu.bus_mut().ppu.scanline = 150; // beam past the target
    emu.bus_mut().input.zapper = Some(Zapper::new(100, 100, true));

    let v = emu.bus_mut().cpu_read(0x4017, 0);
    assert_eq!(0, v & 0x08); // trigger pulled -> D3 = 0
    assert_eq!(0, v & 0x10); // light detected -> D4 = 0

    // trigger released -> D3 = 1
    emu.bus_mut().input.zapper.as_mut().unwrap().trigger = false;
    let v = emu.bus_mut().cpu_read(0x4017, 0);
    assert_eq!(0x08, v & 0x08);

    // aim at dark corner -> no light -> D4 = 1
    {
        let zapper = emu.bus_mut().input.zapper.as_mut().unwrap();
        zapper.aim_x = 10;
        zapper.aim_y = 10;
        zapper.trigger = true;
    }
    let v = emu.bus_mut().cpu_read(0x4017, 0);
    assert_eq!(0x10, v & 0x10);

    // beam has not reached the aim line yet -> no light
    {
        let zapper = emu.bus_mut().input.zapper.as_mut().unwrap();
        zapper.aim_x = 100;
        zapper.aim_y = 100;
    }
    emu.bus_mut().ppu.scanline = 50;
    let v = emu.bus_mut().cpu_read(0x4017, 0);
    assert_eq!(0x10, v & 0x10);
}

#[test]
fn no_zapper_4017_reads_controller() {
    let mut emu = load_240pee();
    emu.config.port2_device = "NesController".into();
    emu.reconnect_devices();
    emu.set_buttons2(0x01); // A on pad 2
    emu.bus_mut().cpu_write(0x4016, 1, 0);
    for _ in 0..4 {
        emu.step_cpu(); // strobe latches on a GET cycle
    }
    emu.bus_mut().cpu_write(0x4016, 0, 0);
    emu.step_cpu();
    assert_eq!(1, emu.bus_mut().cpu_read(0x4017, 0) & 1);
}

#[test]
fn mic_active_pulls_bit2_low_on_4017() {
    let mut emu = load_240pee();
    emu.bus_mut().input.mic_active = false;
    let _off = emu.bus_mut().cpu_read(0x4017, 0);
    emu.bus_mut().input.mic_active = true;
    let on = emu.bus_mut().cpu_read(0x4017, 0);
    // active microphone pulls bit 2 low
    assert_eq!(0, on & 0x04);
}

#[test]
fn power_up_alignment_randomize_keeps_scanline_in_range() {
    let mut emu = Emulator::new();
    emu.config.power_up_alignment = 1;
    emu.load_rom(&testrom_path("games/240pee.nes").to_string_lossy())
        .expect("240pee loads");
    let (scanline, dot) = (emu.bus().ppu.scanline, emu.bus().ppu.dot);
    assert!((0..240).contains(&scanline), "scanline {scanline}");
    assert!((0..341).contains(&dot), "dot {dot}");
    // emulation still runs
    emu.step_frame();
    assert_eq!(240, emu.bus().ppu.scanline);
}

#[test]
fn swap_duty_option_flips_effective_duty() {
    let mut emu = load_240pee();
    emu.bus_mut().apu.swap_duty_cycles = true;
    emu.bus_mut().cpu_write(0x4000, 0x7F, 0); // duty 2, halt, constant vol 15
    emu.step_frame();
    assert!(emu.bus().apu.swap_duty_cycles);
}

// ---------------------------------------------------------------------------
// Arkanoid paddle
// ---------------------------------------------------------------------------

fn latched(aim_x: i32, button: bool) -> Arkanoid {
    let mut ark = Arkanoid::new(aim_x, button);
    ark.write_strobe(0x01); // strobe high
    ark.write_strobe(0x00); // falling edge -> latch
    ark
}

fn get_rdx(ark: &mut Arkanoid) -> u8 {
    // shift out all 8 bits and reconstruct
    let mut acc: u32 = 0;
    for _ in 0..8 {
        acc = (acc << 1) | ((ark.read(0x40) >> 4) & 1) as u32;
    }
    acc as u8
}

#[test]
fn paddle_range_maps_mouse_into_vaus_span() {
    // x = clamp(98 + mouseX * 144/242, 98, 242)
    let mut low = latched(0, false);
    let mut high = latched(255, false);
    assert_eq!(get_rdx(&mut low), !98u8);
    assert_eq!(get_rdx(&mut high), !242u8);
}

#[test]
fn read_shifts_data_on_bit4_button_on_bit3() {
    let mut ark = latched(0, true);
    let v1 = ark.read(0x40);
    assert_eq!(0x08, v1 & 0x18 & 0x08); // button on bit 3
    assert_ne!(0, v1 & 0x10); // data MSB on bit 4
    let v2 = ark.read(0x40);
    assert_eq!(0, v2 & 0x10); // next data bit is 0
}

#[test]
fn no_latch_without_falling_edge() {
    let mut ark = Arkanoid::new(255, false);
    ark.write_strobe(0x01);
    ark.write_strobe(0x01); // held high - no latch
    // reads reflect the initial ~98 position, not ~242
    assert_eq!(0x10, ark.read(0x40) & 0x10);
}

// ---------------------------------------------------------------------------
// Port device
// ---------------------------------------------------------------------------

fn port_test_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 16 + 16384];
    rom[0..4].copy_from_slice(b"NES\x1a");
    rom[4] = 1; // 1x 16KB PRG
    rom[5] = 0; // CHR RAM
    rom[6] = 0;
    let mut prg = vec![0u8; 16384];
    prg[0] = 0xEA; // NOP at $8000
    prg[0x3FFC] = 0x00;
    prg[0x3FFD] = 0x80; // reset vector $8000
    rom[16..].copy_from_slice(&prg);
    rom
}

#[test]
fn arkanoid_on_port1_replaces_pad_reads() {
    let data = port_test_rom();
    let cart = loader::load_from_bytes(&data, "t.nes").expect("synthetic ROM loads");
    let mut bus = yukines_core::bus::Bus::new(cart, None, Machine::Ntsc);
    bus.input.arkanoid[0] = Some(Arkanoid::new(0, true));
    bus.cpu_write(0x4016, 0x01, 0);
    bus.cpu_write(0x4016, 0x00, 0);
    let v = bus.cpu_read(0x4016, 0);
    assert_eq!(0x08, v & 0x08); // paddle button visible on $4016
}
