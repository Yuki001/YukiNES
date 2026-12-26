//! Yhc multicart outer latches, ASIC selection and real menu execution.

use yukines_core::{mappers::PpuBusCtx, ppu::Mirroring, Emulator, Machine};
use yukines_tests::nes2_spec::assert_case_passes;
use yukines_tests::synthetic_rom::{build, Spec};

const CASES: &str = "extended/mapper_500.json";

#[test]
fn m500_uxrom() {
    assert_case_passes(CASES, "m500_uxrom");
}

#[test]
fn m500_axrom() {
    assert_case_passes(CASES, "m500_axrom");
}

#[test]
fn m500_abuxrom() {
    assert_case_passes(CASES, "m500_abuxrom");
}

#[test]
fn m500_small_games() {
    assert_case_passes(CASES, "m500_small_games");
}

#[test]
fn m500_mmc1() {
    assert_case_passes(CASES, "m500_mmc1");
}

#[test]
fn m500_mmc3() {
    assert_case_passes(CASES, "m500_mmc3");
}

#[test]
fn m500_mmc3_chr() {
    assert_case_passes(CASES, "m500_mmc3_chr");
}

#[test]
fn m500_mmc5() {
    assert_case_passes(CASES, "m500_mmc5");
}

#[test]
fn m500_hybrid_discrete() {
    assert_case_passes(CASES, "m500_hybrid_discrete");
}

#[test]
fn m500_hybrid_mmc() {
    assert_case_passes(CASES, "m500_hybrid_mmc");
}

#[test]
fn m500_hybrid_vrc1_2() {
    assert_case_passes(CASES, "m500_hybrid_vrc1_2");
}

#[test]
fn m500_hybrid_vrc3_4() {
    assert_case_passes(CASES, "m500_hybrid_vrc3_4");
}

#[test]
fn m500_hybrid_vrc6_7() {
    assert_case_passes(CASES, "m500_hybrid_vrc6_7");
}

fn image(rom: &[u8]) -> Emulator {
    let mut e = Emulator::new();
    e.config.auto_patch = false;
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.load_rom_from_bytes(rom, "yhc.nes").unwrap();
    e
}

fn rom(submapper: u8) -> Vec<u8> {
    build(Spec {
        mapper: 500,
        submapper,
        prg_banks16k: 32,
        chr_banks8k: if submapper < 3 { 0 } else { 32 },
        ..Spec::default()
    })
}

fn write(e: &mut Emulator, addr: u16, v: u8) {
    e.bus_mut().cpu_write(addr, v, 0);
}

fn restored(e: &Emulator, bytes: &[u8]) -> Emulator {
    let state = e.save_state().unwrap();
    let mut other = image(bytes);
    other.load_state(&state).unwrap();
    assert!(state == other.save_state().unwrap());
    other
}

fn game(e: &mut Emulator, kind: u8, pins: u8) {
    for (addr, val) in [
        (0x4800, 8),
        (0x4802, 16),
        (0x4807, kind),
        (0x4808, pins),
        (0x4806, 1),
    ] {
        write(e, addr, val);
    }
    assert_eq!(e.bus().peek(0x4806), 5);
}

#[test]
fn unassigned_submappers_retain_the_legacy_uxrom_mapping() {
    for n in 8..=15 {
        let mut e = image(&rom(n));
        write(&mut e, 0x6000, 1);
        write(&mut e, 0x6001, 0x80);
        write(&mut e, 0x8000, 3);
        assert_eq!(e.bus().peek(0x7000), 0);
        assert_eq!(e.bus().peek(0x8000), 22);
        assert_eq!(e.bus().peek(0xC000), 30);
        e.soft_reset();
        assert_eq!(e.bus().peek(0x8000), 6);
    }
}

#[test]
fn compact_menu_font_is_visible_after_a_game_changes_the_inner_latch() {
    let mut bytes = rom(0);
    bytes[16 + 0x4000..16 + 0x1C000].fill(0xFF);
    for (value, expected) in [(0xFF, 0), (0, 0xFF)] {
        bytes[16 + 0x4000] = value;
        let mut e = image(&bytes);
        write(&mut e, 0x6000, 2);
        write(&mut e, 0x6001, 0x80);
        write(&mut e, 0x8000, 3);
        assert_eq!(e.bus().peek(0x8000), 38);
        let mut other = restored(&e, &bytes);
        other.soft_reset();
        assert_eq!(other.bus().peek(0x8000), expected);
        assert_eq!(other.bus().peek(0xC000), 14);
        other.reset();
        assert_eq!(other.bus().peek(0x8000), 0);
    }
}

#[test]
fn outer_address_lines_reach_the_last_half_of_a_64_mib_chip() {
    // Exercise the physical address lines without building two full ROM
    // files and running the loader over 128 MiB of padding.
    for sub in [2, 5] {
        let mut e = image(&rom(sub));
        let data = &mut e.cart_mut().data;
        data.prg.resize(64 << 20, 0);
        data.prg[32 << 20] = 0xA5;
        data.prg[(32 << 20) + 0x1E000] = 0x9A;
        if sub == 2 {
            write(&mut e, 0x6001, 0x40);
        } else {
            let data = &mut e.cart_mut().data;
            data.chr.resize(64 << 20, 0);
            data.chr_rom_size = data.chr.len();
            data.chr[48 << 20] = 0x3C;
            write(&mut e, 0x5007, 7);
            assert_eq!(e.cart_mut().ppu_read(0, &PpuBusCtx::default()), 0x3C);
        }
        assert_eq!(e.bus().peek(0x8000), 0xA5, "500.{sub}");
        assert_eq!(e.bus().peek(0xE000), 0x9A, "500.{sub}");
    }
}

#[test]
fn mmc1_preserves_a_partial_serial_write_and_the_write_filter() {
    for sub in [4, 7] {
        let bytes = rom(sub);
        let mut e = image(&bytes);
        if sub == 7 {
            game(&mut e, 0x20, 0xFF);
        } else {
            write(&mut e, 0x5000, 8);
        }
        for (index, bit) in [1, 0, 1, 0, 0].into_iter().enumerate() {
            write(&mut e, 0xE000, bit);
            e.bus_mut().tick_cart();
            if index == 1 {
                e = restored(&e, &bytes);
                write(&mut e, 0xE000, 0);
                e.bus_mut().tick_cart();
            }
            e.bus_mut().tick_cart();
        }
        assert_eq!(e.bus().peek(0x8000), 26);
        assert_eq!(e.bus().peek(0xC000), 30);
    }
}

#[test]
fn txsrom_keeps_the_ppu_slot_across_an_inner_chip_clear() {
    let bytes = rom(5);
    let mut e = image(&bytes);
    write(&mut e, 0x5006, 1);
    e.cart_mut().ppu_clock(0x1000, &PpuBusCtx::default());
    write(&mut e, 0x5005, 1);
    let mut e = restored(&e, &bytes);
    write(&mut e, 0x8000, 2);
    write(&mut e, 0x8001, 0x80);
    assert_eq!(e.cart().data.mirroring, Mirroring::SingleHigh);
}

#[test]
fn invalid_commits_and_incomplete_descriptors_preserve_the_running_game() {
    for sub in [6, 7] {
        let bytes = rom(sub);
        let mut e = image(&bytes);
        write(&mut e, 0x4800, 8);
        write(&mut e, 0x4802, 16);
        write(&mut e, 0x4806, 1);
        assert_eq!(e.bus().peek(0xE000), 31);
        let flag = if sub == 7 { 4 } else { 0 };
        for (reg, invalid) in [
            (0, 0),
            (0, 9),
            (0, 32),
            (2, 0),
            (2, 17),
            (2, 32),
            (4, 0x28),
            (4, 0x70),
            (5, 0x38),
        ] {
            let addr = 0x4800 + reg;
            let valid = e.bus().peek(addr);
            write(&mut e, addr, invalid);
            write(&mut e, 0x4806, 7);
            assert_eq!(e.bus().peek(0x4806), 0x80 | flag);
            assert_eq!(e.bus().peek(0xE000), 31);
            write(&mut e, addr, valid);
        }
        write(&mut e, 0x4800, 16);
        let mut other = restored(&e, &bytes);
        assert_eq!(other.bus().peek(0x4800), 16);
        assert_eq!(other.bus().peek(0x4806), 0x80 | flag);
        assert_eq!(other.bus().peek(0xE000), 31);
        write(&mut other, 0x4806, 1);
        assert_eq!(other.bus().peek(0x4806), 1 | flag);
        assert_eq!(other.bus().peek(0xE000), 47);
    }
}

#[test]
fn shared_battery_ram_survives_game_changes_and_power_cycles() {
    for sub in 4..=7 {
        let mut bytes = rom(sub);
        bytes[6] |= 2;
        bytes[10] = if sub >= 6 { 0x7A } else { 0x77 };
        let enable = |e: &mut Emulator| match sub {
            5 | 7 => write(e, 0xA001, 0x80),
            6 => {
                write(e, 0x5102, 2);
                write(e, 0x5103, 1);
            }
            _ => {}
        };
        let mut e = image(&bytes);
        enable(&mut e);
        write(&mut e, 0x6000, 0xA9);
        let save = e.cart().battery_bytes();
        let mut other = image(&bytes);
        other.cart_mut().load_battery_bytes(&save).unwrap();
        other.reset();
        if sub <= 5 {
            write(&mut other, 0x5000, 8);
        } else {
            write(&mut other, 0x4800, 8);
            write(&mut other, 0x4802, 16);
            write(&mut other, 0x4806, 1);
        }
        enable(&mut other);
        assert_eq!(other.bus().peek(0x6000), 0xA9, "500.{sub}");
        if sub <= 5 {
            write(&mut other, 0x5005, 4);
        } else {
            write(&mut other, 0x4806, 5);
            enable(&mut other);
        }
        assert_eq!(other.bus().peek(0x6000), 0, "500.{sub}");
    }
}

fn level(e: &Emulator) -> f32 {
    e.cart().mapper.expansion_audio_level(&e.cart().data)
}

#[test]
fn hybrid_vrc_audio_and_irq_follow_the_selected_chip() {
    let bytes = rom(7);
    let mut e = image(&bytes);
    assert!(e.cart().mapper.wants_audio_clock());
    game(&mut e, 0xB0, 0x10);
    for (addr, v) in [
        (0x9000, 0x8F),
        (0x9001, 7),
        (0x9002, 0x80),
        (0xF000, 0xFF),
        (0xF001, 6),
    ] {
        write(&mut e, addr, v);
    }
    e.bus_mut().tick_cart();
    e.cart_mut().audio_clock(Machine::Ntsc);
    assert_ne!(level(&e), 0.0);
    assert!(e.cart().irq_line());
    e = restored(&e, &bytes);
    assert!(e.cart().irq_line());
    game(&mut e, 0x30, 0xFF);
    assert_eq!(level(&e), 0.0);
    assert!(!e.cart().irq_line());

    for profile in 0..=2 {
        game(&mut e, 0xC0 | profile, 0xF4);
        for (reg, v) in [(0x30, 0x10), (0x10, 0x80), (0x20, 0x19)] {
            write(&mut e, 0x9010, reg);
            write(&mut e, 0x9030, v);
        }
        let mut audible = false;
        for _ in 0..8192 {
            e.cart_mut().audio_clock(Machine::Ntsc);
            audible |= level(&e) != 0.0;
        }
        assert_eq!(audible, profile == 0);
        let mut other = restored(&e, &bytes);
        for _ in 0..2048 {
            e.cart_mut().audio_clock(Machine::Ntsc);
            other.cart_mut().audio_clock(Machine::Ntsc);
            assert_eq!(level(&e), level(&other));
        }
        e.soft_reset();
        assert_eq!(level(&e), 0.0);
        assert!(!e.cart().irq_line());
    }
}

#[test]
fn hybrid_menu_survives_soft_reset_and_power_restores_default() {
    let bytes = rom(7);
    let mut e = image(&bytes);
    write(&mut e, 0x4807, 0xC0);
    write(&mut e, 0x4808, 0xF4);
    write(&mut e, 0x4806, 0x10);
    game(&mut e, 0xC1, 0xF3);
    write(&mut e, 0xE008, 0xFE);
    write(&mut e, 0xF000, 6);
    e.bus_mut().tick_cart();
    assert!(!e.cart().irq_line());
    let mut other = restored(&e, &bytes);
    other.bus_mut().tick_cart();
    assert!(other.cart().irq_line());
    write(&mut other, 0xE008, 0);
    assert!(other.cart().irq_line());
    other.soft_reset();
    assert_eq!(other.bus().peek(0x4807), 0xC0);
    assert!(!other.cart().irq_line());
    other.reset();
    assert_eq!(other.bus().peek(0x4807), 0x30);
    assert_eq!(other.bus().peek(0x4808), 0xFF);
}

mod diagnostics;
