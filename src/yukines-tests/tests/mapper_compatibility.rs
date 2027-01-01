//! Power, soft reset and fresh-machine replay checks using in-memory images.
use yukines_core::ppu::Mirroring;
use yukines_core::Emulator;
use yukines_tests::synthetic_rom::{build, Spec};

fn image(mapper: u16, submapper: u8, prg: usize, chr: usize) -> Vec<u8> {
    build(Spec {
        mapper,
        submapper,
        prg_banks16k: prg,
        chr_banks8k: chr,
        ..Spec::default()
    })
}

fn load(rom: &[u8]) -> Emulator {
    let mut e = Emulator::new();
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.config.auto_patch = false;
    e.load_rom_from_bytes(rom, "mapper.nes").unwrap();
    e
}

fn restored(e: &Emulator, rom: &[u8]) -> Emulator {
    let mut other = load(rom);
    other.load_state(&e.save_state().unwrap()).unwrap();
    other
}

fn read(e: &mut Emulator, address: u16) -> u8 {
    e.bus_mut().cpu_read(address, 0)
}

fn write(e: &mut Emulator, address: u16, v: u8) {
    e.bus_mut().cpu_write(address, v, 0);
}

fn chr(e: &mut Emulator, addr: u16) -> u8 {
    e.cart_mut().ppu_read(addr, &Default::default())
}

fn set_chr(e: &mut Emulator, addr: u16, v: u8) {
    e.cart_mut().ppu_write(addr, v, &Default::default());
}

fn with_trainer(mut rom: Vec<u8>, code: &[u8]) -> Vec<u8> {
    rom[6] |= 4;
    let mut trainer = [0; 512];
    trainer[..code.len()].copy_from_slice(code);
    rom.splice(16..16, trainer);
    rom
}

#[test]
fn trainer_enters_once_per_power_cycle_and_soft_reset_follows_game_vector() {
    for (mapper, sub, entry) in [
        (6, 1, 0x5000),
        (8, 0, 0x5000),
        (12, 1, 0x5000),
        (561, 1, 0x0500),
        (562, 1, 0x0500),
    ] {
        let mut rom = image(mapper, sub, 8, 0);
        // Real reset vector -> JMP $E000. The trainer increments a byte then returns.
        for bank in rom[16..].chunks_exact_mut(8192) {
            bank[0x1FFC..0x1FFE].copy_from_slice(&[0x00, 0xE0]);
            bank[..3].copy_from_slice(&[0x4C, 0x00, 0xE0]);
        }
        let rom = with_trainer(rom, &[0, 0, 0, 0xE6, 0x1F, 0x60]);
        let mut e = load(&rom);
        for _ in 0..2 {
            assert_eq!((e.cpu().pc, e.cpu().s), (entry, 0xFD), "mapper {mapper}");
            write(&mut e, 0x1F, 0);
            e = restored(&e, &rom);
            for _ in 0..12 {
                e.step_cpu();
            }
            assert_eq!(read(&mut e, 0x1F), 1, "mapper {mapper}");
            assert_eq!(e.cpu().pc, 0xE000, "mapper {mapper}");
            e.soft_reset();
            assert_eq!((e.cpu().pc, e.cpu().s), (0xE000, 0xFA));
            assert_eq!(read(&mut e, 0x1F), 1);
            write(&mut e, 0x7003, 0);
            e.reset();
            assert_eq!(read(&mut e, 0x7003), 0xE6);
        }
    }
}

#[test]
fn super_magic_card_uses_submapper_trainer_address_and_unshifted_4m_banks() {
    for (sub, entry) in [(0, 0x7000), (1, 0x5D00), (2, 0x5E00), (3, 0x5F00)] {
        let rom = with_trainer(image(17, sub, 16, 0), &[0xA9, 0x3B]);
        let mut e = load(&rom);
        assert_eq!(e.cpu().pc, entry);
        e.step_cpu();
        assert_eq!(e.cpu().a, 0x3B);
        assert_eq!(read(&mut e, 0x8000), 28);
        write(&mut e, 0x4504, 9);
        let mut e = restored(&e, &rom);
        assert_eq!(read(&mut e, 0x8000), 9);
        e.reset();
        assert_eq!(e.cpu().pc, entry);
        assert_eq!(read(&mut e, 0x8000), 28);
    }
}

#[test]
fn ffe_4m_split_and_linear_dumps_preserve_both_prg_halves() {
    for (prg, chr, first) in [(16, 32, 28), (32, 0, 60)] {
        let mut rom = image(12, 1, prg, chr);
        rom[16 + 256 * 1024] = 0x5A;
        let mut e = load(&rom);
        assert_eq!(read(&mut e, 0x8000), first);
        write(&mut e, 0x4504, 32);
        assert_eq!(read(&mut e, 0x8000), 0x5A);
        write(&mut e, 0x42FD, 0x20);
        write(&mut e, 0x8000, 0x42);
        e = restored(&e, &rom);
        assert_eq!(read(&mut e, 0x8000), 0x42);
        e.reset();
        write(&mut e, 0x4504, 32);
        assert_eq!(read(&mut e, 0x8000), 0x5A);
    }
}

#[test]
fn copier_dram_replays_changes_to_a_fresh_machine_and_reverts_on_power() {
    for mapper in [6, 561, 562] {
        let rom = image(mapper, 1, 16, 4);
        let mut e = load(&rom);
        let battery = e.cart().battery_bytes();
        write(&mut e, 0x42FD, 0x20);
        write(&mut e, 0x8100, 0x63);
        set_chr(&mut e, 0x0010, 0x92);
        e.soft_reset();
        e = restored(&e, &rom);
        assert_eq!(read(&mut e, 0x8100), 0x63, "mapper {mapper}");
        assert_eq!(chr(&mut e, 0x10), 0x92);
        assert_eq!(e.cart().battery_bytes(), battery);
        e.reset();
        assert_eq!(read(&mut e, 0x8100), 0);
        assert_eq!(chr(&mut e, 0x10), 0);
    }
}

#[test]
fn venus_3mbit_upper_chip_mirrors_without_aliasing_lower_chip() {
    let rom = image(562, 1, 24, 16);
    let mut e = load(&rom);
    write(&mut e, 0x4411, 0xC3);
    write(&mut e, 0xE000, 0xFC);
    write(&mut e, 0xC000, 0x78);
    let mut e = restored(&e, &rom);
    assert_eq!(read(&mut e, 0xE000), 47);
    assert_eq!(read(&mut e, 0xC000), 30);
}

#[test]
fn address_latch_and_reset_multicarts_return_to_the_power_on_game() {
    for (mapper, power, soft) in [(60, 0, 2), (230, 16, 0)] {
        let rom = image(mapper, 0, 32, 4);
        let mut e = load(&rom);
        assert_eq!(read(&mut e, 0x8000), power);
        e.soft_reset();
        e = restored(&e, &rom);
        assert_eq!(read(&mut e, 0x8000), soft);
        e.reset();
        assert_eq!(read(&mut e, 0x8000), power);
    }
}

#[test]
fn m237_reset_releases_lock_and_advances_dip_while_power_restores_it() {
    let rom = image(237, 0, 64, 0);
    let mut e = load(&rom);
    for dip in [1, 2, 3, 0] {
        write(&mut e, 0x8002, 0xBC);
        assert_eq!(e.cart().data.mirroring, Mirroring::Horizontal);
        e = restored(&e, &rom);
        assert_eq!(e.cart().data.mirroring, Mirroring::Horizontal);
        e.soft_reset();
        assert_eq!(read(&mut e, 0x8000), 0);
        assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
        write(&mut e, 0x8001, 0);
        assert_eq!(read(&mut e, 0x8000), dip);
    }
    e.soft_reset();
    e.reset();
    write(&mut e, 0x8001, 0);
    assert_eq!(read(&mut e, 0x8000), 0);
}

#[test]
fn m246_forces_vector_a17_and_shares_the_battery_window() {
    let mut rom = image(246, 0, 16, 0);
    rom[6] |= 2;
    rom[10] = 0x50;
    for (bank, vector) in [(0, 0x8100u16), (16, 0x8200), (31, 0x8300)] {
        let at = 16 + bank * 8192 + 0x1FFC;
        rom[at..at + 2].copy_from_slice(&vector.to_le_bytes());
    }
    let mut e = load(&rom);
    assert_eq!(e.cpu().pc, 0x8300);
    write(&mut e, 0x6003, 0);
    assert_eq!(read(&mut e, 0xE000), 0);
    e.soft_reset();
    assert_eq!(e.cpu().pc, 0x8200);
    write(&mut e, 0x6800, 0xA5);
    write(&mut e, 0x6FFF, 0x5A);
    let battery = e.cart().battery_bytes();
    e = restored(&e, &rom);
    assert_eq!(read(&mut e, 0xFFFD), 0x82);
    assert_eq!(read(&mut e, 0x6800), 0xA5);
    e = load(&rom);
    e.cart_mut().load_battery_bytes(&battery).unwrap();
    assert_eq!(read(&mut e, 0x6FFF), 0x5A);
    e.reset();
    assert_eq!(e.cpu().pc, 0x8300);
    assert_eq!(read(&mut e, 0x6800), 0xA5);
}

#[test]
fn mmc1_rmw_filter_survives_save_and_d7_still_resets_the_shifter() {
    let rom = image(1, 0, 16, 0);
    let mut e = load(&rom);
    e.bus_mut().cpu_write(0xE000, 1, 10);
    e = restored(&e, &rom);
    e.bus_mut().cpu_write(0xE000, 1, 11); // ignored
    for cycle in [15, 20, 25, 30] {
        e.bus_mut().cpu_write(0xE000, 0, cycle);
    }
    assert_eq!(read(&mut e, 0x8000), 2);
    e.bus_mut().cpu_write(0xE000, 1, 50);
    e.bus_mut().cpu_write(0xE000, 0x80, 51);
    for cycle in [55, 60, 65, 70, 75] {
        e.bus_mut().cpu_write(0xE000, 0, cycle);
    }
    assert_eq!(read(&mut e, 0x8000), 0);
}

fn serial(e: &mut Emulator, address: u16, v: u8) {
    for bit in 0..5 {
        write(e, address, (v >> bit) & 1);
    }
}

#[test]
fn mmc1_partial_chr_keeps_populated_pages_and_mirrors_the_last_chip() {
    let rom = image(1, 0, 8, 14);
    let mut e = load(&rom);
    for page in (0..28).step_by(2) {
        serial(&mut e, 0xA000, page + 1);
        assert_eq!(chr(&mut e, 0), page * 4);
        assert_eq!(chr(&mut e, 0x1000), (page + 1) * 4);
    }
    serial(&mut e, 0x8000, 0x1C);
    serial(&mut e, 0xA000, 13);
    serial(&mut e, 0xC000, 31);
    let mut copy = restored(&e, &rom);
    for m in [&mut e, &mut copy] {
        m.soft_reset();
        assert_eq!(chr(m, 0), 13 * 4);
        assert_eq!(chr(m, 0x1000), 27 * 4);
        m.reset();
        assert_eq!(chr(m, 0), 0);
        assert_eq!(chr(m, 0x1000), 4);
    }
}

#[test]
fn mmc1_prg_bit_four_disables_wram_without_changing_a18() {
    let mut rom = image(1, 0, 32, 0);
    rom[10] = 7; // 8 KiB of PRG RAM
    let mut e = load(&rom);
    write(&mut e, 0x6A00, 0xC7);
    serial(&mut e, 0xA000, 16);
    serial(&mut e, 0xE000, 0x13);
    e = restored(&e, &rom);
    assert_eq!(read(&mut e, 0x8000), 38);
    write(&mut e, 0x6A00, 0x1C);
    write(&mut e, 0x0000, 0xAB);
    assert_eq!(read(&mut e, 0x6A00), 0xAB);
    serial(&mut e, 0xE000, 3);
    assert_eq!(read(&mut e, 0x6A00), 0xC7);
    e.reset();
    assert_eq!(read(&mut e, 0x8000), 0);
    let rom = image(1, 5, 2, 2);
    let mut e = load(&rom);
    serial(&mut e, 0xE000, 1);
    assert_eq!(read(&mut restored(&e, &rom), 0x8000), 0);
}

#[test]
fn extended_nrom_and_short_nina_images_reach_their_vectors() {
    let mut rom = image(0, 0, 3, 1);
    rom[16 + 0x800] = 0x4A;
    rom[16 + 0xBFFC..16 + 0xBFFE].copy_from_slice(&0x4800u16.to_le_bytes());
    let mut e = load(&rom);
    assert_eq!(e.cpu().pc, 0x4800);
    assert_eq!(read(&mut e, 0x4800), 0x4A);
    write(&mut e, 0x6000, 0xE7);
    e = restored(&e, &rom);
    for (addr, tag) in [(0x6000, 1), (0x8000, 2), (0xC000, 4), (0xE000, 5)] {
        assert_eq!(read(&mut e, addr), tag);
    }
    let mut rom = image(79, 0, 1, 4);
    rom[16 + 0x3FFC..16 + 0x3FFE].copy_from_slice(&0xC456u16.to_le_bytes());
    let mut e = load(&rom);
    assert_eq!(e.cpu().pc, 0xC456);
    write(&mut e, 0x4100, 11);
    let mut e = restored(&e, &rom);
    assert_eq!(read(&mut e, 0xFFFD), 0xC4);
    assert_eq!(chr(&mut e, 0), 24);
    e.reset();
    assert_eq!(chr(&mut e, 0), 0);
}

#[test]
fn vrc4_odd_prg_uses_full_offset_and_external_ram_survives_bank_switching() {
    let mut rom = image(23, 2, 9, 16);
    rom[10] = 7;
    let mut e = load(&rom);
    write(&mut e, 0x9008, 0);
    write(&mut e, 0x6943, 0xD6);
    let mut e = restored(&e, &rom);
    assert_eq!(read(&mut e, 0x6943), 0xD6);
    assert_eq!(read(&mut e, 0xC000), 16);
    assert_eq!(read(&mut e, 0xE000), 17);
}

#[test]
fn m185_decodes_both_chr_ce_lines_and_bus_conflicts() {
    for sub in 4..=7 {
        let mut rom = image(185, sub, 2, 1);
        rom[16 + 1] = 0xFF;
        let mut e = load(&rom);
        for key in 0..4 {
            write(&mut e, 0x8001, key);
            e = restored(&e, &rom);
            assert_eq!(chr(&mut e, 0x400), if key == sub & 3 { 1 } else { 0xFF });
        }
        write(&mut e, 0x8000, 3);
        assert_eq!(chr(&mut e, 0x400), if sub == 4 { 1 } else { 0xFF });
    }
}

#[test]
fn m195_and_m212_keep_independent_ram_and_floating_data_lines() {
    let rom = image(195, 0, 16, 16);
    let mut e = load(&rom);
    for (a, v) in [
        (0x5000, 0x51),
        (0x5FFF, 0x5F),
        (0x6000, 0x61),
        (0x6FFF, 0x6F),
    ] {
        write(&mut e, a, v);
    }
    let mut e = restored(&e, &rom);
    for (a, v) in [
        (0x5000, 0x51),
        (0x5FFF, 0x5F),
        (0x6000, 0x61),
        (0x6FFF, 0x6F),
    ] {
        assert_eq!(read(&mut e, a), v);
    }
    let mut e = load(&image(212, 0, 8, 8));
    for bus in [0x00, 0x12, 0xFE] {
        write(&mut e, 0, bus);
        assert_eq!(read(&mut e, 0x6010), bus);
        assert_eq!(read(&mut e, 0x6000), bus | 0x80);
    }
}

#[test]
fn m232_submapper_controls_outer_prg_wiring() {
    for (sub, first) in [(0, 8), (1, 16)] {
        let rom = image(232, sub, 16, 0);
        let mut e = load(&rom);
        write(&mut e, 0x8000, 8);
        write(&mut e, 0xC000, 1);
        e = restored(&e, &rom);
        assert_eq!(read(&mut e, 0x8000), first + 2);
        assert_eq!(read(&mut e, 0xC000), first + 6);
        e.reset();
        assert_eq!(read(&mut e, 0x8000), 0);
    }
}

#[test]
fn wide_single_game_boards_preserve_the_seventh_prg_bit() {
    for (mapper, sub) in [(4, 0), (176, 1)] {
        let mut rom = image(mapper, sub, 64, 0);
        rom[6] |= 2;
        rom[10] = 0x70;
        let mut e = load(&rom);
        write(&mut e, 0x5FF0, 0x27);
        assert_eq!(read(&mut e, 0x8000), 0);
        assert_eq!(read(&mut e, 0xE000), 127);
        write(&mut e, 0x8000, 6);
        write(&mut e, 0x8001, 71);
        let mut e = restored(&e, &rom);
        assert_eq!(read(&mut e, 0x8000), 71);
    }
}

#[test]
fn mmc6_ram_is_mirrored_to_the_top_of_its_window() {
    let rom = image(4, 1, 16, 16);
    let mut e = load(&rom);
    write(&mut e, 0x8000, 0x20);
    write(&mut e, 0xA001, 0xF0);
    write(&mut e, 0x7C2A, 0xA2);
    write(&mut e, 0x7E2A, 0xB2);
    write(&mut e, 0xA001, 0x50);
    write(&mut e, 0x702A, 0);
    write(&mut e, 0x722A, 0);
    write(&mut e, 0xA001, 0xA0);
    let mut e = restored(&e, &rom);
    assert_eq!(read(&mut e, 0x742A), 0xA2);
    assert_eq!(read(&mut e, 0x7A2A), 0xB2);
}

#[test]
fn pal_fraction_and_ppu_bus_age_survive_fresh_machine_replay() {
    let mut rom = image(0, 0, 2, 0);
    rom[12] = 1;
    rom[16..19].copy_from_slice(&[0x4C, 0, 0x80]);
    rom[16 + 0x7FFD] = 0x80;
    let mut e = load(&rom);
    e.bus_mut().ppu.frame_count = 300;
    write(&mut e, 0x2001, 0x1E);
    e.bus_mut().ppu.frame_count += 29;
    let mut other = restored(&e, &rom);
    assert_eq!(read(&mut other, 0x2002) & 31, 0x1E);
    assert_eq!(read(&mut e, 0x2002) & 31, 0x1E);
    for _ in 0..3 {
        e.step_frame();
        other.step_frame();
        let a = &e.bus().ppu;
        let b = &other.bus().ppu;
        assert_eq!((a.scanline, a.dot), (b.scanline, b.dot));
        assert_eq!(e.cpu().cycle, other.cpu().cycle);
        assert_eq!(read(&mut e, 0x2002), read(&mut other, 0x2002));
    }
    assert_eq!(read(&mut other, 0x2002) & 31, 0);
}

#[test]
fn warm_boot_irq_disable_and_ks202_rom_select_survive_a_state() {
    for mapper in [56, 142] {
        let mut rom = image(mapper, 0, 8, 0);
        rom[10] = 7;
        let mut e = load(&rom);
        let tick = |e: &mut Emulator, clocks: usize| {
            let c = e.cart_mut();
            for _ in 0..clocks {
                c.mapper.cpu_tick(&mut c.data, &Default::default());
            }
        };
        for (addr, value) in [(0x8000, 0xFC), (0x9000, 15), (0xA000, 15), (0xB000, 0xFF)] {
            write(&mut e, addr, value);
        }
        write(&mut e, 0xC000, 5);
        tick(&mut e, 8);
        assert!(!e.cart().irq_line());
        write(&mut e, 0xC000, 2);
        tick(&mut e, 2);
        e = restored(&e, &rom);
        assert!(!e.cart().irq_line());
        tick(&mut e, 1);
        assert!(e.cart().irq_line());
        write(&mut e, 0xD000, 0);
        tick(&mut e, 8);
        assert!(!e.cart().irq_line());

        write(&mut e, 0xE000, 5);
        write(&mut e, 0xF000, 0);
        write(&mut e, 0x6000, 0xAA);
        write(&mut e, 0xE000, 4);
        write(&mut e, 0xF000, 6);
        write(&mut e, 0xE000, 5);
        write(&mut e, 0xF000, 4);
        write(&mut e, 0x6000, 0xBB);
        assert_eq!(read(&mut e, 0x6000), 6);
        e = restored(&e, &rom);
        assert_eq!(read(&mut e, 0x6000), 6);
        write(&mut e, 0xF000, 0);
        assert_eq!(read(&mut e, 0x6000), 0xAA);
    }
}

#[test]
fn vs_cabinet_protection_lines_are_high_before_first_input_poll() {
    for kind in [4, 6] {
        let mut rom = image(99, 0, 4, 2);
        rom[7] |= 1;
        rom[13] = kind << 4;
        rom[15] = 5;
        let mut e = load(&rom);
        for _ in 0..2 {
            assert_eq!(e.bus().input.controller1.live_state(), 8);
            assert_eq!(e.bus().input.controller2.live_state(), 8);
            e = restored(&e, &rom);
            e.soft_reset();
            assert_eq!(e.bus().input.controller1.live_state(), 8);
            e.reset();
        }
    }
}

#[test]
fn m108_chr_rom_and_fixed_prg_decode_are_independent() {
    for (sub, first) in [(1, 0xF000), (2, 0xE000), (3, 0x8000), (4, 0x8000)] {
        let rom = image(108, sub, 4, 4);
        let mut e = load(&rom);
        assert_eq!(read(&mut e, 0x8000), 4);
        if first > 0x8000 {
            write(&mut e, first - 1, 1);
            assert_eq!(chr(&mut e, 0), 0);
        }
        write(&mut e, first, 3);
        e = restored(&e, &rom);
        assert_eq!(chr(&mut e, 0), 24);
        assert_eq!(read(&mut e, 0x6000), if sub == 4 { 7 } else { 3 });
        e.reset();
        assert_eq!(chr(&mut e, 0), 0);
        assert_eq!(read(&mut e, 0x6000), if sub == 4 { 7 } else { 0 });
    }
}

#[test]
fn m126_reset_vectors_and_cpu_reads_use_the_same_outer_bank() {
    let mut rom = image(126, 0, 64, 0);
    for (bank, pc) in [(31, 0x9123u16), (127, 0xC456)] {
        let i = 16 + bank * 8192 + 0x1FFC;
        rom[i..i + 2].copy_from_slice(&pc.to_le_bytes());
    }
    let mut e = load(&rom);
    assert_eq!(e.cpu().pc, 0x9123);
    write(&mut e, 0x6001, 1);
    e = restored(&e, &rom);
    e.soft_reset();
    assert_eq!(e.cpu().pc, 0x9123);
    write(&mut e, 0x6001, 1);
    assert_eq!(read(&mut e, 0xFFFC), 0x91);
    e.reset();
    assert_eq!(e.cpu().pc, 0x9123);
    write(&mut e, 0x6001, 1);
    assert_eq!(read(&mut e, 0xFFFD), 0x23);
}

#[test]
fn blank_sram_does_not_override_existing_saves() {
    for (mapper, sub) in [(153, 0), (23, 2)] {
        let mut rom = image(mapper, sub, 32, 0);
        rom[6] |= 2;
        rom[10] = 0x70;
        let mut e = load(&rom);
        assert!(e.cart().data.wram.iter().all(|&b| b == 0xFF));
        let saved: Vec<_> = (0..8192).map(|i| (i >> 5) as u8).collect();
        e.cart_mut().load_battery_bytes(&saved).unwrap();
        e.reset();
        assert_eq!(e.cart().data.wram, saved);
        e = restored(&e, &rom);
        assert_eq!(e.cart().data.wram, saved);
    }
}

#[test]
fn power_drops_volatile_ram_while_reset_retains_it() {
    let mut rom = image(0, 0, 2, 0);
    rom[10] = 7;
    rom[11] = 7;
    let mut e = load(&rom);
    write(&mut e, 0x6000, 0xA1);
    set_chr(&mut e, 0, 0x22);
    e = restored(&e, &rom);
    e.soft_reset();
    assert_eq!(read(&mut e, 0x6000), 0xA1);
    assert_eq!(chr(&mut e, 0), 0x22);
    e.reset();
    assert_eq!(read(&mut e, 0x6000), 0);
    assert_eq!(chr(&mut e, 0), 0);
}

#[test]
fn m92_keeps_both_independently_clocked_banks() {
    let rom = image(92, 0, 16, 16);
    let mut e = load(&rom);
    write(&mut e, 0x80B5, 0);
    write(&mut e, 0x90E7, 0);
    write(&mut e, 0x9100, 0);
    e = restored(&e, &rom);
    assert_eq!(read(&mut e, 0xC000), 10);
    assert_eq!(chr(&mut e, 0), 56);
    e.reset();
    assert_eq!(read(&mut e, 0xC000), 0);
    assert_eq!(chr(&mut e, 0), 0);
}

#[test]
fn m297_initial_mapping_is_distinct_from_an_explicit_zero_write() {
    let rom = image(297, 0, 16, 32);
    let mut e = load(&rom);
    let boot = read(&mut e, 0xC000);
    assert_eq!(boot, 14);
    e = restored(&e, &rom);
    assert_eq!(read(&mut e, 0xC000), boot);
    write(&mut e, 0x4120, 0);
    e = restored(&e, &rom);
    assert_eq!(read(&mut e, 0xC000), 6);
    e.reset();
    assert_eq!(read(&mut e, 0xC000), boot);
}

#[test]
fn m117_selects_cpu_or_filtered_a12_and_preserves_phase() {
    let rom = image(117, 0, 16, 16);
    let mut e = load(&rom);
    let ticks = |e: &mut Emulator, clocks| {
        for _ in 0..clocks {
            e.bus_mut().tick_cart();
        }
    };
    let high = |e: &mut Emulator| e.cart_mut().ppu_clock(0x1000, &Default::default());

    // CPU mode uses both bytes, including carry from the low byte.
    write(&mut e, 0xC000, 2);
    write(&mut e, 0xC001, 1);
    write(&mut e, 0xC003, 0);
    ticks(&mut e, 257);
    e = restored(&e, &rom);
    assert!(!e.cart().irq_line());
    ticks(&mut e, 1);
    assert!(e.cart().irq_line());

    write(&mut e, 0xC002, 0);
    write(&mut e, 0xE000, 7);
    write(&mut e, 0xC001, 1);
    write(&mut e, 0xC003, 0);
    high(&mut e); // reload
    ticks(&mut e, 3);
    e = restored(&e, &rom);
    ticks(&mut e, 1);
    high(&mut e); // too early, starts a new filter interval
    assert!(!e.cart().irq_line());
    ticks(&mut e, 5);
    high(&mut e);
    assert!(e.cart().irq_line());
    write(&mut e, 0xC002, 0);
    assert!(!e.cart().irq_line());
    write(&mut e, 0xD000, 3);
    assert_eq!(
        restored(&e, &rom).cart().data.mirroring,
        Mirroring::SingleHigh
    );
}

#[test]
fn vrc2_hybrids_do_not_decode_a_ninth_chr_page() {
    for mapper in [14, 116] {
        let rom = image(mapper, 0, 16, 16);
        let mut e = load(&rom);
        if mapper == 116 {
            write(&mut e, 0x4100, 0);
        }
        write(&mut e, 0xE002, 6);
        let before: [u8; 8] = std::array::from_fn(|i| chr(&mut e, i as u16 * 1024));
        for addr in [0xF000, 0xF001, 0xF002, 0xFFFF] {
            write(&mut e, addr, 0xFF);
        }
        e = restored(&e, &rom);
        let after: [u8; 8] = std::array::from_fn(|i| chr(&mut e, i as u16 * 1024));
        assert_eq!(after, before);
    }
}

#[test]
fn mmc5_decodes_ppuctrl_separately_from_its_mirrors_across_states() {
    use yukines_core::mappers::PpuBusCtx;

    let rom = image(5, 0, 16, 17);
    let mut e = load(&rom);
    write(&mut e, 0x5101, 3);
    write(&mut e, 0x2001, 0x18);
    write(&mut e, 0x5124, 0x6E);
    write(&mut e, 0x5128, 5);
    let pattern = |e: &mut Emulator, sprite: bool| {
        let ctx = PpuBusCtx {
            render_enabled: true,
            dot: if sprite { 262 } else { 6 },
            bg_fetch: !sprite,
            sprite_fetch: sprite,
            sprite_16: e.bus().ppu.sprite_16,
            ..Default::default()
        };
        e.cart_mut().ppu_read(0x1000, &ctx)
    };

    // The PPU sees 8x16 sprites, but the board has never seen a $2000 write.
    write(&mut e, 0x2008, 0xB0);
    assert!(e.bus().ppu.sprite_16);
    assert_eq!(pattern(&mut e, false), 0x6E);
    assert_eq!(pattern(&mut e, true), 0x6E);
    let mut e = restored(&e, &rom);
    assert!(e.bus().ppu.sprite_16);
    assert_eq!(pattern(&mut e, false), 0x6E);

    // Reverse the mismatch and leave A as the last set written. During
    // rendering the board must still supply B for background fetches.
    write(&mut e, 0x2000, 0x20);
    write(&mut e, 0x3FF8, 0);
    write(&mut e, 0x5124, 7);
    let mut e = restored(&e, &rom);
    assert!(!e.bus().ppu.sprite_16);
    assert_eq!(pattern(&mut e, false), 5);
    assert_eq!(pattern(&mut e, true), 7);
    write(&mut e, 0x2000, 0);
    assert_eq!(pattern(&mut e, false), 7);
}

#[test]
fn mmc5_keeps_the_latched_tile_across_an_exram_mode_change_and_reload() {
    let mut rom = image(5, 0, 16, 8);
    // The standard image tags only byte zero of each 1 KiB bank.
    rom[16 + 16 * 16384 + 12 * 1024 + 8] = 0x6B;
    let mut e = load(&rom);
    let fetch = |dot| yukines_core::mappers::PpuBusCtx {
        render_enabled: true,
        bg_fetch: true,
        scanline: 176,
        dot,
        ..Default::default()
    };
    write(&mut e, 0x2001, 8);
    write(&mut e, 0x5104, 2);
    write(&mut e, 0x5C22, 0xC2);
    write(&mut e, 0x5104, 1);
    e.cart_mut().read_nt(0x2022, &fetch(82));
    // The address survives a save before the attribute fetch. The data can
    // still change at this point. After dot 84 both bitplanes share bank 3.
    let mut e = restored(&e, &rom);
    write(&mut e, 0x5104, 2);
    write(&mut e, 0x5C22, 0x83);
    write(&mut e, 0x5104, 1);
    assert_eq!(e.cart_mut().read_nt(0x23C0, &fetch(84)), 0xAA);
    write(&mut e, 0x5104, 2);
    write(&mut e, 0x5C22, 0x41);
    let mut other = restored(&e, &rom);
    for m in [&mut e, &mut other] {
        write(m, 0x5104, 1);
        assert_eq!(m.cart_mut().ppu_read(0, &fetch(86)), 12);
        assert_eq!(m.cart_mut().ppu_read(8, &fetch(88)), 0x6B);
        m.cart_mut().read_nt(0x2022, &fetch(90));
        assert_eq!(m.cart_mut().read_nt(0x23C0, &fetch(92)), 0x55);
        assert_eq!(m.cart_mut().ppu_read(0, &fetch(94)), 4);
        m.soft_reset();
        write(m, 0x5104, 1);
        m.cart_mut().read_nt(0x2000, &fetch(98));
        assert_eq!(m.cart_mut().read_nt(0x23C0, &fetch(100)), 0);
    }
}

#[test]
fn mmc5_32k_uses_5117_and_reset_restores_vector_page_but_not_exram() {
    let mut rom = image(5, 0, 32, 8);
    rom[10] = 7;
    let vector = 16 + 32 * 16384 - 4;
    rom[vector..vector + 2].copy_from_slice(&0xe009u16.to_le_bytes());
    let mut e = load(&rom);
    write(&mut e, 0x5100, 0);
    write(&mut e, 0x5115, 0x84);
    write(&mut e, 0x5117, 0x8e);
    write(&mut e, 0x5104, 2);
    write(&mut e, 0x5d12, 0xab);
    write(&mut e, 0x5102, 2);
    write(&mut e, 0x5103, 1);
    write(&mut e, 0x6011, 0xba);
    let mut e = restored(&e, &rom);
    for i in 0..4 {
        assert_eq!(read(&mut e, 0x8000 + i * 8192), 12 + i as u8);
    }
    e.soft_reset();
    assert_eq!(e.cpu().pc, 0xe009);
    assert_eq!(read(&mut e, 0xe000), 63);
    write(&mut e, 0x5104, 2);
    assert_eq!(read(&mut e, 0x5d12), 0xab);
    assert_eq!(read(&mut e, 0x6011), 0xba);
    write(&mut e, 0x6011, 0x55);
    assert_eq!(read(&mut e, 0x6011), 0xba);
}

#[test]
fn m411_reset_leaves_nrom_mode_and_keeps_mmc3_inner_banks() {
    for sub in 0..=2 {
        let rom = image(411, sub, 64, 64);
        let mut e = load(&rom);
        write(&mut e, 0x8000, 6);
        write(&mut e, 0x8001, 9);
        write(&mut e, 0x5801, 0xca);
        write(&mut e, 0x5800, 0x4f);
        let mut e = restored(&e, &rom);
        assert_eq!(read(&mut e, 0xe000), 127);
        e.soft_reset();
        assert_eq!(read(&mut e, 0x8000), 9);
        assert_eq!(read(&mut e, 0xe000), 31);
        assert_eq!(read(&mut e, 0x5000), 1);
        e.reset();
        assert_eq!(read(&mut e, 0x8000), 0);
        assert_eq!(read(&mut e, 0x5000), 0);
    }
}

#[test]
fn jy_soft_reset_rearms_both_automatic_chr_latches() {
    let rom = image(281, 0, 32, 32);
    let mut e = load(&rom);
    for (reg, value) in [(0, 1), (2, 2), (4, 3), (6, 4)] {
        write(&mut e, 0x9000 + reg, value);
    }
    write(&mut e, 0xd000, 8);
    write(&mut e, 0xd003, 0x80);
    e.cart_mut().ppu_clock(0x0fe0, &Default::default());
    e.cart_mut().ppu_clock(0x1fe0, &Default::default());
    let mut e = restored(&e, &rom);
    assert_eq!((chr(&mut e, 0), chr(&mut e, 0x1000)), (8, 16));
    e.soft_reset();
    assert_eq!((chr(&mut e, 0), chr(&mut e, 0x1000)), (4, 12));
}

#[test]
fn coolboy_unconnected_address_lines_do_not_shift_a_partial_prg_chip() {
    let rom = image(268, 0, 184, 0);
    let mut e = load(&rom);
    assert_eq!(read(&mut e, 0x8000), 0);
    assert_eq!(read(&mut e, 0xe000), 63);
    write(&mut e, 0x8000, 6);
    write(&mut e, 0x8001, 13);
    let mut e = restored(&e, &rom);
    assert_eq!(read(&mut e, 0x8000), 13);
    assert_eq!(read(&mut e, 0xe000), 63);
}

#[test]
fn shot_put_boot_inhibits_frame_irq_only_for_the_vt03_sdk_image() {
    use yukines_core::rom::RomQuirk;

    const CRC: u32 = 0x5B00_5C61;
    let mut rom = image(256, 0, 2, 0);
    rom[7] = 0x0B;
    rom[10] = 0;
    rom[13] = 7;
    rom[15] = 1;
    let e = board_with_crc(&rom, CRC);
    assert_eq!(e.cart().data.quirk, RomQuirk::InhibitBootFrameIrq);
    let mut other = board_with_crc(&rom, CRC);
    other.load_state(&e.save_state().unwrap()).unwrap();
    for mut m in [e, other] {
        m.soft_reset();
        m.bus_mut().apu.frame_irq = true;
        assert!(!m.bus().apu.irq_line());
        write(&mut m, 0x4017, 0);
        m.bus_mut().apu.frame_irq = true;
        assert!(m.bus().apu.irq_line());
        m.reset();
        m.bus_mut().apu.frame_irq = true;
        assert!(!m.bus().apu.irq_line());
        rebuild_board(&mut m, CRC ^ 1);
        assert_eq!(m.cart().data.quirk, RomQuirk::None);
        m.bus_mut().apu.frame_irq = true;
        assert!(m.bus().apu.irq_line());
    }
    for (byte, value) in [(4, 1), (5, 1), (8, 0x11), (13, 6)] {
        let mut other = rom.clone();
        other[byte] = value;
        other.resize(16 + other[4] as usize * 16384 + other[5] as usize * 8192, 0);
        assert_eq!(board_with_crc(&other, CRC).cart().data.quirk, RomQuirk::None);
    }
}

#[test]
fn bootstrap_irq_mask_is_limited_to_the_affected_boards_and_images() {
    use yukines_core::bus::Bus;
    use yukines_core::mappers::registry;
    use yukines_core::rom::{CartData, Cartridge};
    use yukines_core::Machine;
    for (mapper_number, rom_crc32, inhibit) in [
        (3, 0x189a_ca12, true),
        (4, 0xffb3_e74a, true),
        (4, 0x08f3_544b, true),
        (4, 0x2cc4_08d8, true),
        (45, 0x1c8e_23ce, true),
        (45, 0x05ea_fb72, true),
        (45, 0x8c5f_fbbd, true),
        (45, 0xa970_0964, true),
        (45, 0x5a88_0850, true),
        (45, 0xd9ab_1ed0, true),
        (45, 0x4856_c270, true),
        (45, 0x570e_31f2, true),
        (45, 0x570e_31f3, false),
        (45, 0xe902_b515, false),
        (134, 0x12e6_c142, true),
        (134, 0xe902_b515, true),
        (134, 0xe902_b514, false),
        (134, 0x05ea_fb72, false),
        (45, 0x12e6_c142, false),
        (134, 0x1c8e_23ce, false),
        (176, 0x1ca0_423e, true),
        (176, 0x7acd_65d3, true),
        (176, 0x7cc9_5a3e, true),
        (176, 0x40ed_9c3b, true),
        (176, 0x1ca0_423f, false),
        (4, 0x75fa_c84a, false),
        (4, 0x75fa_c84b, false),
        (4, 0x32ad_f32f, false),
        (4, 0x32ad_f32e, false),
        (3, 0x32ad_f32f, false),
        (256, 0x100f_2760, true),
        (256, 0x0688_6d00, true),
        (256, 0x100f_2761, false),
        (4, 0x189a_ca12, false),
        (3, 0x189a_ca13, false),
        (4, 0, false),
    ] {
        let (prg, chr) = if matches!(mapper_number, 45 | 134) {
            (512 * 1024, 512 * 1024)
        } else {
            (32768, 8192)
        };
        let mut data = CartData {
            mapper_number,
            rom_crc32,
            prg: vec![0; prg],
            chr: vec![0; chr],
            chr_rom_size: chr,
            ..Default::default()
        };
        let mapper = registry::create_mapper(&mut data).unwrap();
        let mut bus = Bus::new(Cartridge::new(data, mapper), None, Machine::Ntsc);
        bus.apu.frame_irq = true;
        assert_eq!(bus.apu.irq_line(), !inhibit);
        for value in [1, 0, 0x80] {
            bus.cpu_write(0x4017, value, 0);
            bus.apu.frame_irq = true;
            let strobe = mapper_number == 4
                && matches!(rom_crc32, 0x75fa_c84a | 0x32ad_f32f)
                && value <= 1;
            assert_eq!(bus.apu.irq_line(), !strobe);
        }
    }
}

#[test]
fn private_work_ram_uses_the_live_chip_for_raw_and_nsv1_saves() {
    for (mapper, sub, size) in [
        (83, 2, 9),
        (176, 1, 7),
        (176, 2, 9),
        (268, 0, 7),
        (268, 1, 7),
        (512, 0, 7),
        (534, 0, 7),
    ] {
        let mut rom = image(mapper, sub, 64, 32);
        rom[6] |= 2;
        rom[10] = size << 4;
        let enable = |e: &mut Emulator| {
            if mapper == 268 {
                write(e, 0xa001, 0x80);
            }
        };
        let mut e = load(&rom);
        enable(&mut e);
        write(&mut e, 0x6123, 0x5d);
        assert_eq!(read(&mut e, 0x6123), 0x5d, "write {mapper}.{sub}");
        let mut e = restored(&e, &rom);
        let battery = e.cart().battery_bytes();
        e.reset();
        enable(&mut e);
        assert_eq!(read(&mut e, 0x6123), 0x5d, "power {mapper}.{sub}");

        let mut other = load(&rom);
        other.cart_mut().load_battery_bytes(&battery).unwrap();
        enable(&mut other);
        assert_eq!(read(&mut other, 0x6123), 0x5d, "NSV1 {mapper}.{sub}");
        other
            .cart_mut()
            .load_battery_bytes(&vec![0x72; 64 << size])
            .unwrap();
        assert_eq!(read(&mut other, 0x6123), 0x72, "raw {mapper}.{sub}");
    }
}

#[test]
fn chr_battery_is_independent_of_a_prg_battery() {
    let mut rom = image(513, 0, 96, 0);
    rom[6] |= 2;
    rom[11] = 0x90;
    let mut e = load(&rom);
    set_chr(&mut e, 0x40, 0xa5);
    let battery = e.cart().battery_bytes();
    let mut e = restored(&e, &rom);
    e.reset();
    assert_eq!(chr(&mut e, 0x40), 0xa5);
    let mut other = load(&rom);
    other.cart_mut().load_battery_bytes(&battery).unwrap();
    assert_eq!(chr(&mut other, 0x40), 0xa5);

    // The same battery flag on a PRG-backed board does not power CHR.
    let mut rom = image(1, 0, 8, 0);
    rom[6] |= 2;
    rom[10] = 0x70;
    rom[11] = 7;
    let mut e = load(&rom);
    set_chr(&mut e, 0x40, 0xa5);
    write(&mut e, 0x6123, 0x35);
    e.soft_reset();
    assert_eq!(chr(&mut e, 0x40), 0xa5);
    e.reset();
    assert_eq!(chr(&mut e, 0x40), 0);
    assert_eq!(read(&mut e, 0x6123), 0x35);
}

#[test]
fn racermate_only_backs_up_the_nonvolatile_half_of_chr() {
    let mut rom = image(168, 0, 4, 0);
    rom[6] |= 2;
    rom[11] = 0x99;
    let enable = |e: &mut Emulator| {
        write(e, 0xf080, 0);
        write(e, 0xf000, 0);
        write(e, 0xb000, 9);
    };
    let mut e = load(&rom);
    enable(&mut e);
    set_chr(&mut e, 0x1008, 0xa5);
    set_chr(&mut e, 0x0008, 0x64);
    let mut e = restored(&e, &rom);
    assert_eq!(chr(&mut e, 0x1008), 0xa5);
    e.soft_reset();
    assert_eq!(chr(&mut e, 0x0008), 0x64);
    let battery = e.cart().battery_bytes();
    e.reset();
    enable(&mut e);
    assert_eq!((chr(&mut e, 0x1008), chr(&mut e, 8)), (0xa5, 0));
    let mut other = load(&rom);
    other.cart_mut().load_battery_bytes(&battery).unwrap();
    enable(&mut other);
    assert_eq!((chr(&mut other, 0x1008), chr(&mut other, 8)), (0xa5, 0));
    other
        .cart_mut()
        .load_battery_bytes(&vec![0x31; 32768])
        .unwrap();
    assert_eq!((chr(&mut other, 0x1008), chr(&mut other, 8)), (0x31, 0));
}

#[test]
fn m402_retained_low_page_is_released_on_power_only() {
    let rom = image(402, 0, 64, 0);
    let mut e = load(&rom);
    assert_eq!(read(&mut e, 0x6000), 0);
    write(&mut e, 0x8804, 0);
    write(&mut e, 0x8000, 0);
    let mut e = restored(&e, &rom);
    assert_eq!(read(&mut e, 0x6000), 11);
    e.soft_reset();
    assert_eq!(read(&mut e, 0x6000), 11);
    e.reset();
    assert_eq!(read(&mut e, 0x6000), 0);
}

#[test]
fn smc_nmi_uses_bios_trampoline_and_the_original_game_vector() {
    let mut rom = image(17, 0, 8, 1);
    let last = 16 + 8 * 16384;
    rom[last - 6..last - 4].copy_from_slice(&0xe123u16.to_le_bytes());
    rom[last + 7] = 0xb8;
    let mut e = load(&rom);
    for _ in 0..2 {
        assert_eq!((read(&mut e, 0xfffa), read(&mut e, 0xfffb)), (0x32, 0x50));
        assert_eq!((e.bus().peek(0x504f), e.bus().peek(0x5050)), (0x23, 0xe1));
        assert_eq!(chr(&mut e, 7), 0xb8);
        assert_eq!(read(&mut e, 0x6bbc), 0xff);
        write(&mut e, 0x6bbc, 0x5a);
        e.soft_reset();
        assert_eq!(read(&mut e, 0x6bbc), 0x5a);
        e = restored(&e, &rom);
        assert_eq!(read(&mut e, 0x6bbc), 0x5a);
        assert_eq!(read(&mut e, 0xfffa), 0x32);
        write(&mut e, 0x504f, 0);
        e.reset();
    }
}

#[test]
fn smc_irq_counts_a12_edges_and_saves_the_current_level() {
    let rom = image(6, 1, 8, 0);
    let mut e = load(&rom);
    write(&mut e, 0x4500, 0x4a);
    write(&mut e, 0x4502, 0xfe);
    write(&mut e, 0x4503, 0xff);
    e.cart_mut().ppu_clock(0, &Default::default());
    e.cart_mut().ppu_clock(0x1000, &Default::default());
    let mut e = restored(&e, &rom);
    for _ in 0..128 {
        e.cart_mut().ppu_clock(0x1000, &Default::default());
    }
    assert!(!e.cart().irq_line());
    e.cart_mut().ppu_clock(0, &Default::default());
    e.cart_mut().ppu_clock(0x1000, &Default::default());
    assert!(e.cart().irq_line());
    e.soft_reset();
    assert!(!e.cart().irq_line());
}

#[test]
fn vrc_cpu_timer_bypasses_divider_and_prescaled_mode_restarts_in_phase() {
    let rom = image(528, 0, 32, 64);
    let mut e = load(&rom);
    let tick = |e: &mut Emulator, n: usize| {
        let cart = e.cart_mut();
        for _ in 0..n {
            cart.mapper.cpu_tick(&mut cart.data, &Default::default());
        }
    };
    write(&mut e, 0xc00f, 0xfe);
    write(&mut e, 0xc00d, 7);
    tick(&mut e, 2048);
    assert!(e.cart().irq_line());
    write(&mut e, 0xa00e, 0);
    tick(&mut e, 1);
    let mut e = restored(&e, &rom);
    assert!(!e.cart().irq_line());
    tick(&mut e, 1);
    assert!(e.cart().irq_line());
    write(&mut e, 0xc00d, 2);
    tick(&mut e, 227);
    assert!(!e.cart().irq_line());
    tick(&mut e, 1);
    assert!(e.cart().irq_line());
}

// OUT1 selects the owner of the one RAM chip. The sub CPU acknowledges an
// IRQ by writing the inverted payload through a different 2 KiB alias and
// signalling the main CPU. Each side also has its own CHR selector.
fn dual_cabinet() -> Vec<u8> {
    let mut rom = image(99, 0, 4, 4);
    rom[7] |= 1;
    rom[13] = 0x50;
    rom[15] = 4;
    let (main, sub) = rom[16..].split_at_mut(32768);
    fn install(prg: &mut [u8], offset: usize, code: &[u8]) {
        prg[offset..offset + code.len()].copy_from_slice(code);
    }
    install(
        main,
        0,
        &[
            0x78, 0xa9, 2, 0x8d, 0x16, 0x40, // SEI, take RAM
            0xa9, 0x5a, 0x8d, 0x23, 0x71, // $7123 = $5A
            0xa9, 0, 0x8d, 0x16, 0x40, // pass RAM and /IRQ
            0x58, 0x4c, 0x11, 0x80, // CLI, wait
        ],
    );
    install(
        main,
        0x100,
        &[
            0xa9, 2, 0x8d, 0x16, 0x40, 0xad, 0x23, 0x61, 0x85, 0x12, 0x4c, 0x0a, 0x81,
        ],
    );
    install(
        sub,
        0,
        &[0x78, 0xa9, 2, 0x8d, 0x16, 0x40, 0x58, 0x4c, 7, 0x80],
    );
    install(
        sub,
        0x100,
        &[
            0xad, 0x23, 0x69, 0x49, 0xff, 0x8d, 0x23, 0x79, 0xa9, 4, 0x8d, 0x16,
            0x40, // select upper CHR, signal main
            0xad, 0x16, 0x40, 0x85, 0x13, // save cabinet switches
            0x4c, 0x12, 0x81,
        ],
    );
    for side in [main, sub] {
        install(side, 0x7ffc, &[0, 0x80, 0, 0x81]);
    }
    rom
}

#[test]
fn vs_dual_assigns_peer_polls_to_the_primary_frame_by_cpu_cycle() {
    // The primary takes six cycles (INC $0000), the peer reads $4016 on cycle 4.
    // A read on the cycle that enters scanline 240 belongs to the next frame.
    for (boundary, expected) in [(5, [false, true]), (4, [true, false])] {
        let mut rom = dual_cabinet();
        rom[16..22].copy_from_slice(&[0xee, 0, 0, 0x4c, 3, 0x80]);
        rom[32784..32790].copy_from_slice(&[0xad, 0x16, 0x40, 0x4c, 3, 0x80]);
        let mut e = load(&rom);
        e.bus_mut().ppu.scanline = 239;
        e.bus_mut().ppu.dot = 341 - boundary * 3;
        for lagged in expected {
            e.step_frame();
            assert_eq!(e.last_frame_lagged(), lagged, "boundary cycle {boundary}");
        }
        assert_eq!(e.lag_count(), 1);
    }
}

#[test]
fn vs_dual_keeps_a_peer_read_ahead_of_the_primary_across_restore() {
    let mut rom = dual_cabinet();
    rom[16..19].copy_from_slice(&[0x4c, 0, 0x80]);
    rom[32784..32790].copy_from_slice(&[0xad, 0x17, 0x40, 0x4c, 3, 0x80]);
    let mut e = load(&rom);
    e.bus_mut().ppu.scanline = 239;
    e.bus_mut().ppu.dot = 341 - 4 * 3;
    e.step_cpu(); // Primary at cycle 3, peer has already read on cycle 4.
    let state = e.save_state_with_lag().unwrap();
    let mut replay = Vec::new();
    e.save_replay_into(&mut replay).unwrap();
    for source in 0..3 {
        match source {
            1 => e.load_state(&state).unwrap(),
            2 => e.load_replay(&replay).unwrap(),
            _ => {}
        }
        e.step_frame();
        assert!(e.last_frame_lagged());
        e.step_frame();
        assert!(!e.last_frame_lagged());
    }
}

#[test]
fn vs_dual_cpus_exchange_data_via_irq_and_restore_an_in_flight_handshake() {
    let rom = dual_cabinet();
    let mut e = load(&rom);
    e.insert_vs_coin(0);
    e.insert_vs_coin(1);
    e.press_vs_service_button();
    e.bus_mut().input.controller3.set_buttons(0x81);
    assert_eq!(read(&mut e, 0x4016) & 0xe4, 0x24);
    for _ in 0..7 {
        e.step_cpu();
    }
    assert_eq!(e.cpu().pc, 0x8010);
    assert!(e.vs_peer().unwrap().bus.irq_line());
    write(&mut e, 0x6123, 0x22);
    assert_eq!(read(&mut e, 0x6123), 0x22); // floating data bus
    assert_eq!(e.cart().data.wram[0x123], 0x5a);
    let mut other = restored(&e, &rom);
    for emu in [&mut e, &mut other] {
        for _ in 0..90 {
            emu.step_cpu();
        }
        let peer = emu.vs_peer().unwrap();
        assert_eq!(peer.bus.ram[0x13] & 0xe4, 0xc4);
        assert_eq!(peer.bus.input.controller1.live_state(), 0x81);
        assert_eq!(peer.bus.cart.data.chr[0], 16);
        assert!(!peer.bus.irq_line());
        assert!(emu.bus().irq_line());
        assert_eq!(emu.bus().ram[0x12], 0xa5);
        assert_eq!(read(emu, 0x7923), 0xa5);
        assert_eq!(chr(emu, 0), 0);
    }
    assert_eq!(e.save_state().unwrap(), other.save_state().unwrap());
    let (s1, s2) = (e.cpu().s, e.vs_peer().unwrap().cpu.s);
    e.soft_reset();
    assert_eq!(e.cpu().s, s1 - 3);
    assert_eq!(e.vs_peer().unwrap().cpu.s, s2 - 3);
    assert_eq!(e.vs_peer().unwrap().cpu.pc, 0x8000);
    assert_eq!(read(&mut e, 0x6123), 0xa5);
    e.reset();
    assert_eq!(e.vs_peer().unwrap().cpu.s, 0xfd);
    assert_eq!(read(&mut e, 0x6123), 0);
    assert!(!e.bus().irq_line());
}

#[test]
fn vs_dual_frames_keep_primary_compatibility_and_native_side_by_side_output() {
    let rom = dual_cabinet();
    let mut e = load(&rom);
    assert_eq!(e.framebuffer_size(), (512, 240));
    e.bus_mut().apu.set_sample_rate(48000);
    e.bus_mut().apu.stereo = true;
    e.step_frame();
    let p = e.vs_peer().unwrap();
    assert!(p.cpu.cycle.abs_diff(e.cpu().cycle) <= 7);
    assert_eq!(p.bus.apu.sample_rate(), 48000);
    assert!(p.bus.apu.stereo);
    assert_eq!(e.framebuffer().len(), 256 * 240);
    let view = e.frame_view();
    assert_eq!(
        (view.width, view.height, view.pitch_pixels),
        (512, 240, 512)
    );
    for y in 0..240 {
        let row = &view.pixels[y * 512..(y + 1) * 512];
        assert_eq!(&row[..256], &e.framebuffer()[y * 256..(y + 1) * 256]);
        assert_eq!(&row[256..], &p.bus.ppu.framebuffer[y * 256..(y + 1) * 256]);
    }
    let before = e.save_state().unwrap();
    let mut output = vec![];
    let size = e.speculate_run_ahead(2, &mut vec![], &mut output).unwrap();
    assert_eq!(size, Some((512, 240)));
    assert_eq!(before, e.save_state().unwrap());
    let end = before.windows(4).rposition(|w| w == b"VSDS").unwrap();
    e.load_state(&before[..end]).unwrap();
    assert_eq!(e.vs_peer().unwrap().cpu.cycle, e.cpu().cycle);
    assert!(e.load_state(&before[..end + 20]).is_err());
}

#[test]
fn vs_short_dual_roms_use_their_own_reset_vectors_and_protection_is_single_screen() {
    for kind in [5, 6] {
        let mut rom = image(99, 0, 3, 2);
        rom[7] |= 1;
        rom[13] = kind << 4;
        let main = if kind == 5 { 0x6000 } else { 0x8000 };
        let sub = if kind == 5 { 0xc000 } else { 0xa000 };
        rom[16 + main - 4..16 + main - 2].copy_from_slice(&0xb123u16.to_le_bytes());
        rom[16 + sub - 4..16 + sub - 2].copy_from_slice(&0xe456u16.to_le_bytes());
        let mut e = load(&rom);
        assert_eq!(e.cpu().pc, 0xb123);
        assert_eq!(e.vs_peer().unwrap().cpu.pc, 0xe456);
        assert_eq!(read(&mut e, 0xa000), u8::from(kind == 6));
        assert_eq!(
            e.vs_peer().unwrap().bus.peek(0xe000),
            if kind == 5 { 5 } else { 4 }
        );
        assert_eq!(
            e.framebuffer_size(),
            (if kind == 5 { 512 } else { 256 }, 240)
        );
        let e = restored(&e, &rom);
        assert_eq!(e.vs_peer().unwrap().cpu.pc, 0xe456);
    }
    let mut rom = dual_cabinet();
    rom[13] = 4 << 4;
    assert!(load(&rom).vs_peer().is_none());
    rom[7] &= !8;
    assert!(load(&rom).vs_peer().is_some());
}

#[test]
fn gtrom_captures_open_bus_and_uses_all_eight_nametable_pages_per_bank() {
    let rom = image(111, 0, 32, 0);
    let mut e = load(&rom);
    for addr in [0x5000, 0x5fff, 0x7000, 0x7fff] {
        write(&mut e, 0, 3);
        assert_eq!(read(&mut e, addr), 3);
        assert_eq!(read(&mut e, 0x8000), 12);
        write(&mut e, 0x5000, 0);
    }
    for bank in [0, 0x20] {
        write(&mut e, 0x5000, bank);
        for page in 0..8 {
            let bus = e.bus_mut();
            bus.ppu.poke_nametable(
                &mut bus.cart,
                None,
                0x2112 + page * 1024,
                bank + page as u8 + 1,
            );
        }
    }
    e = restored(&e, &rom);
    for bank in [0, 0x20] {
        write(&mut e, 0x7000, bank);
        for page in 0..8 {
            let addr = 0x2112 + page * 1024;
            let expected = bank + page as u8 + 1;
            assert_eq!(e.bus().peek_nametable(addr), expected);
            write(&mut e, 0x2006, (addr >> 8) as u8);
            write(&mut e, 0x2006, addr as u8);
            e.bus_mut().ppu.commit_pending_v();
            read(&mut e, 0x2007);
            for _ in 0..2 {
                e.step_cpu();
            }
            assert_eq!(read(&mut e, 0x2007), expected);
            e.step_cpu();
        }
    }
    e.reset();
    assert_eq!(e.bus().peek_nametable(0x3112), 0);
}

#[test]
fn gtrom_flash_commands_work_with_no_battery_and_save_mid_unlock() {
    let mut rom = image(111, 0, 2, 0);
    rom[16 + 0x123] = 0xff;
    let mut e = load(&rom);
    let battery = e.cart().battery_bytes();
    write(&mut e, 0x5000, 0);
    write(&mut e, 0xd555, 0xaa);
    write(&mut e, 0xaaaa, 0x55);
    e = restored(&e, &rom);
    write(&mut e, 0xd555, 0x90);
    assert_eq!((read(&mut e, 0x8000), read(&mut e, 0x8001)), (0xbf, 0xb7));
    write(&mut e, 0x8000, 0xf0);
    write(&mut e, 0xd555, 0xaa);
    write(&mut e, 0xaaaa, 0x55);
    write(&mut e, 0xd555, 0xa0);
    write(&mut e, 0x8123, 0x5a);
    e = restored(&e, &rom);
    assert_eq!(read(&mut e, 0x8123), 0x5a);
    write(&mut e, 0x5000, 1);
    assert_eq!(read(&mut e, 0x8123), 0xff);
    e.reset();
    write(&mut e, 0x5000, 0);
    assert_eq!(read(&mut e, 0x8123), 0x5a);
    assert_eq!(battery, e.cart().battery_bytes());
    assert_eq!(read(&mut load(&rom), 0x8123), 0xff);
}

#[test]
fn cnrom_power_up_inhibit_expires_and_does_not_rearm_on_soft_reset() {
    for (mapper, crc, inhibited) in [
        (3, 0x5550_42b3, true),
        (3, 0xd1fe_2138, false),
        (0, 0x5550_42b3, false),
    ] {
        let mut rom = image(mapper, 2, 2, 4);
        rom[16..19].copy_from_slice(&[0x4c, 0, 0x80]);
        rom[16 + 32764..16 + 32766].copy_from_slice(&0x8000u16.to_le_bytes());
        let mut e = board_with_crc(&rom, crc);
        write(&mut e, 0x2000, 0xa0);
        assert_eq!(e.bus().ppu.sprite_16, !inhibited);
        e.step_frame();
        e.soft_reset();
        let state = e.save_state().unwrap();
        let mut e = board_with_crc(&rom, crc);
        e.load_state(&state).unwrap();
        write(&mut e, 0x2000, 0xa0);
        assert!(e.bus().ppu.sprite_16);
        e.reset();
        write(&mut e, 0x2000, 0xa0);
        assert_eq!(e.bus().ppu.sprite_16, !inhibited);
    }
}

fn board_with_crc(rom: &[u8], crc: u32) -> Emulator {
    let mut e = load(rom);
    rebuild_board(&mut e, crc);
    e
}

fn rebuild_board(e: &mut Emulator, crc: u32) {
    let cart = e.cart_mut();
    cart.data.rom_crc32 = crc;
    cart.mapper = yukines_core::mappers::registry::create_mapper(&mut cart.data).unwrap();
    e.reset();
}

#[test]
fn axrom_four_player_trampoline_keeps_ram_across_bank_calls_and_states() {
    use yukines_core::rom::RomQuirk;

    let mut rom = image(7, 2, 32, 0);
    rom[16 + 0x7FBB] = 8;
    let crc = 0x31CB_CD41;
    let mut e = board_with_crc(&rom, crc);
    assert_eq!(e.cart().data.quirk, RomQuirk::FixedWorkRam);
    for (offset, value) in [0, 0x85, 1, 0, 0xFF].into_iter().enumerate() {
        write(&mut e, 0x6000 + offset as u16, value);
    }
    assert_eq!(read(&mut e, 0x8000), 0);
    write(&mut e, 0xFFBB, 8);
    assert_eq!(read(&mut e, 0x8000), 32);
    let mut other = board_with_crc(&rom, crc);
    other.load_state(&e.save_state().unwrap()).unwrap();
    for m in [&mut e, &mut other] {
        assert_eq!(read(m, 0x6000), 0);
        assert_eq!(read(m, 0x6001), 0x85);
        assert_eq!(read(m, 0x6004), 0xFF);
        assert_eq!(read(m, 0x8000), 32);
        m.soft_reset();
        assert_eq!(read(m, 0x6001), 0x85);
        m.reset();
        assert_eq!(read(m, 0x8000), 0);
        assert_eq!(read(m, 0x6001), 0);
    }

    // Without this particular conversion or a declared RAM socket, writes
    // in the low window still reach the latch, including bus conflicts.
    rom[16 + 0x6001] = 3;
    let mut stock = board_with_crc(&rom, crc ^ 1);
    write(&mut stock, 0x6001, 0xFF);
    assert_eq!(read(&mut stock, 0x8000), 12);
    assert_eq!(stock.cart().data.quirk, RomQuirk::None);
    for other in [image(7, 1, 32, 0), image(7, 2, 16, 0)] {
        assert_eq!(
            board_with_crc(&other, crc).cart().data.quirk,
            RomQuirk::None
        );
    }
}

#[test]
fn hyrule_scrolling_keeps_the_sprite_zero_background_on_both_fs005_revisions() {
    use yukines_core::rom::RomQuirk;

    for (mapper, sub, ram, crc) in [
        (176, 2, 0x90, 0xF07C_21E3),
        (176, 2, 0x90, 0xA87D_862F),
        (4, 0, 0x70, 0x2C3A_D058),
    ] {
        let mut rom = image(mapper, sub, 8, 0);
        rom[6] |= 2;
        rom[10] = ram;
        rom[11] = 7;
        let mut e = board_with_crc(&rom, crc);
        assert_eq!(e.cart().data.quirk, RomQuirk::Fs005Mmc3Mirroring);
        // The status bar and new room must occupy different nametable pages.
        write(&mut e, 0xa001, 0xe4);
        write(&mut e, 0xa000, 0x0f);
        assert_eq!(e.cart().data.mirroring, Mirroring::Horizontal);
        let bus = e.bus_mut();
        bus.ppu.poke_nametable(&mut bus.cart, None, 0x20d6, 0xf2);
        bus.ppu.poke_nametable(&mut bus.cart, None, 0x28d6, 0x24);
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for board in [&mut e, &mut other] {
            assert_eq!(board.cart().data.mirroring, Mirroring::Horizontal);
            write(board, 0xa000, 0x0e);
            assert_eq!(board.cart().data.mirroring, Mirroring::Vertical);
            assert_eq!(board.bus().peek_nametable(0x20d6), 0xf2);
            assert_eq!(board.bus().peek_nametable(0x24d6), 0x24);
            board.soft_reset();
            write(board, 0xa000, 0x0f);
            assert_eq!(board.cart().data.mirroring, Mirroring::Horizontal);
        }
        rebuild_board(&mut e, crc ^ 1);
        assert_eq!(e.cart().data.quirk, RomQuirk::None);
        if mapper == 176 {
            write(&mut e, 0xa001, 0xe4);
            write(&mut e, 0xa000, 3);
            assert_eq!(e.cart().data.mirroring, Mirroring::SingleHigh);
            rom[8] = 0;
            assert_eq!(board_with_crc(&rom, crc).cart().data.quirk, RomQuirk::None);
        }
    }
}

#[test]
fn hyrule_banked_save_survives_registration_reset_and_an_older_short_save() {
    use yukines_core::rom::RomQuirk;

    let mut rom = image(4, 0, 8, 0);
    rom[6] |= 2;
    rom[10] = 0x70;
    rom[11] = 7;
    let crc = 0x2C3A_D058;
    let mut e = board_with_crc(&rom, crc);
    assert_eq!(e.cart().data.quirk, RomQuirk::Fs005Mmc3Mirroring);
    assert_eq!(e.cart().data.mapper_number, 4);
    e.cart_mut().load_battery_bytes(&[0x35; 8192]).unwrap();
    for bank in 0..4 {
        write(&mut e, 0xa001, 0xe4 | bank);
        assert_eq!(read(&mut e, 0x652a), if bank == 0 { 0x35 } else { 0 });
        write(&mut e, 0x652a, 0x70 + bank);
    }
    let save = e.cart().battery_bytes();
    assert_eq!(save.len(), 12 + 32768);
    let mut other = board_with_crc(&rom, crc);
    other.load_state(&e.save_state().unwrap()).unwrap();
    assert_eq!(read(&mut other, 0x652a), 0x73);
    let mut fresh = board_with_crc(&rom, crc);
    fresh.cart_mut().load_battery_bytes(&save).unwrap();
    e.reset();
    other.soft_reset();
    for board in [&mut e, &mut other, &mut fresh] {
        for bank in 0..4 {
            write(board, 0xa001, 0xe4 | bank);
            assert_eq!(read(board, 0x652a), 0x70 + bank);
        }
    }

    rebuild_board(&mut e, crc ^ 1);
    assert_eq!(e.cart().data.quirk, RomQuirk::None);
    assert_eq!(e.cart().battery_bytes().len(), 12 + 8192);
    rom[10] = 0x90;
    assert_eq!(board_with_crc(&rom, crc).cart().data.quirk, RomQuirk::None);
}

#[test]
fn lh09_decodes_only_n118_register_five_and_keeps_the_program_chip_fixed() {
    for (sub, banks, legacy) in [(2, 10, false), (2, 16, false), (0, 10, true), (0, 16, false)] {
        let mut rom = image(42, sub, banks, 0);
        if legacy {
            rom[7] &= !8;
        }
        let mut e = load(&rom);
        let fixed = (2 * banks - 4) as u8;
        assert_eq!(read(&mut e, 0x8000), fixed);
        assert_eq!(read(&mut e, 0x6000), 3);
        assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
        write(&mut e, 0x4025, 0x2e);
        write(&mut e, 0x8000, 0x85);
        set_chr(&mut e, 0x1c00, 0x95);
        let mut copy = restored(&e, &rom);
        for board in [&mut e, &mut copy] {
            assert_eq!(board.cart().data.mirroring, Mirroring::Horizontal);
            write(board, 0x8001, 0x3e);
            assert_eq!(read(board, 0x6000), 15);
            write(board, 0x9fff, 0x2f);
            write(board, 0x9ffe, 4);
            write(board, 0x8001, 0);
            write(board, 0xe000, 2);
            write(board, 0xe002, 2);
            for _ in 0..24576 {
                board.bus_mut().tick_cart();
            }
            assert!(!board.cart().irq_line());
            check_peeks(board, &[0x6000, 0x8000, 0xe000]);
            assert_eq!(read(board, 0x6000), 7);
            assert_eq!(read(board, 0xe000), fixed + 3);
            assert_eq!(chr(board, 0x1c00), 0x95);
            board.soft_reset();
            assert_eq!(read(board, 0x6000), 7);
            write(board, 0x4025, 0x47);
            assert_eq!(board.cart().data.mirroring, Mirroring::Vertical);
            board.reset();
            assert_eq!(read(board, 0x6000), 3);
        }
    }

    // The timer board keeps its separate low PRG latch, even with an
    // oversized program image and an explicit submapper.
    for (sub, banks) in [(0, 8), (3, 16)] {
        let mut e = load(&image(42, sub, banks, 0));
        write(&mut e, 0xe000, 9);
        write(&mut e, 0x8000, 5);
        write(&mut e, 0x8001, 0x3e);
        assert_eq!(read(&mut e, 0x6000), 9);
    }
}

#[test]
fn jy010_pattern_uploads_use_declared_ram_and_survive_reload() {
    let mut rom = image(51, 0, 32, 1);
    rom[11] = 7;
    let mut e = load(&rom);
    let crc = e.cart().data.rom_crc32;
    set_chr(&mut e, 0x1d00, 0x97);
    write(&mut e, 0x8000, 3);
    let mut copy = restored(&e, &rom);
    assert_eq!(read(&mut copy, 0x8000), 12);
    assert_eq!(chr(&mut copy, 0x1d00), 0x97);
    copy.soft_reset();
    assert_eq!(chr(&mut copy, 0x1d00), 0x97);
    copy.reset();
    assert_eq!(chr(&mut copy, 0x1d00), 0);
    rom[11] = 0;
    let mut read_only = load(&rom);
    assert_eq!(read_only.cart().data.rom_crc32, crc);
    let original = chr(&mut read_only, 0x1d00);
    set_chr(&mut read_only, 0x1d00, !original);
    assert_eq!(chr(&mut read_only, 0x1d00), original);
}

#[test]
fn bad_dump_repair_rejects_stale_ids_and_unrelated_trainers() {
    use yukines_core::rom::RomQuirk;

    // Even a forced CRC on an otherwise matching board must not transform
    // data that no longer belongs to the identified dump.
    for (mapper, sub, prg, chr, crc) in [
        (0, 0, 2, 1, 0x4049_8C2C),
        (0, 0, 2, 1, 0x3000_8503),
        (0, 0, 2, 1, 0xC376_EAC6),
        (0, 0, 2, 1, 0x187E_9D07),
        (1, 0, 8, 16, 0x1BFE_42AB),
        (206, 1, 2, 4, 0xB8D3_A0DF),
        (4, 0, 8, 16, 0x85D0_2CD4),
        (23, 3, 8, 16, 0x599B_6378),
        (52, 0, 64, 128, 0x68FE_207F),
        (116, 0, 8, 64, 0x3EAF_D012),
        (132, 0, 2, 4, 0x2A5F_4C5A),
        (163, 0, 128, 0, 0x3869_DB94),
        (243, 0, 4, 8, 0x19C1_ED51),
        (319, 0, 8, 8, 0xE5B9_AB1F),
        (358, 0, 64, 128, 0x9FA0_AB3E),
    ] {
        let rom = image(mapper, sub, prg, chr);
        let mut e = load(&rom);
        let before = e.cart().data.prg.clone();
        let graphics = e.cart().data.chr.clone();
        rebuild_board(&mut e, crc);
        let cart = &e.cart().data;
        assert_eq!(cart.quirk, RomQuirk::None);
        assert_eq!(cart.mapper_number, mapper);
        assert_eq!(cart.prg, before);
        assert_eq!(cart.chr, graphics);
    }

    for (mapper, chr, crc) in [(100, 32, 0x1BD5_EFEF), (4, 16, 0xC405_4957)] {
        let mut rom = image(mapper, 0, 8, chr);
        rom[7] &= !8;
        if mapper == 4 {
            rom[6] |= 2;
        }
        let mut rom = with_trainer(rom, &[0xEA, 0x60]);
        rom[16 + 0x103] = 0x8D;
        rom[16 + 512 + 0x1FFFD] = 0x58;
        let e = board_with_crc(&rom, crc);
        assert_eq!(e.cart().data.quirk, RomQuirk::None);
        assert_eq!(e.cart().data.trainer_data[0x103], 0x8D);
        assert_eq!(e.cart().data.prg[0x1FFFD], 0x58);
    }

    let ordinary = image(178, 0, 64, 0);
    let e = board_with_crc(&ordinary, 0xF834_F634);
    assert_eq!(e.cart().data.quirk, RomQuirk::None);
}

#[test]
#[ignore = "set BAD_DUMP_ROMS to a path list of supported damaged iNES images"]
fn bad_dump_repair_preserves_identity_and_is_idempotent() {
    use yukines_core::rom::{loader::parse_ines, RomQuirk};

    let files = std::env::var_os("BAD_DUMP_ROMS").expect("BAD_DUMP_ROMS");
    assert!(!files.is_empty());
    for path in std::env::split_paths(&files) {
        let rom = std::fs::read(&path).unwrap();
        let raw = parse_ines(&rom, "mapper.nes").unwrap();
        let mut e = load(&rom);
        let data = &e.cart().data;
        let profile = data.quirk;
        assert!(
            matches!(profile, RomQuirk::RepairedDump { .. }),
            "no repair for {:08X}",
            raw.rom_crc32
        );
        assert_eq!(data.rom_crc32, raw.rom_crc32);
        assert_eq!(data.fm2_rom_md5, raw.fm2_rom_md5);
        assert_eq!(data.mapper_number, raw.mapper_number);
        assert!(
            data.prg != raw.prg
                || data.chr[..data.chr_rom_size] != raw.chr[..raw.chr_rom_size]
                || data.trainer_data != raw.trainer_data
        );
        let prg = data.prg.clone();
        let graphics = data.chr[..data.chr_rom_size].to_vec();
        let trainer = data.trainer_data.clone();
        rebuild_board(&mut e, raw.rom_crc32);
        for _ in 0..5 {
            e.step_frame();
        }
        let mut other = restored(&e, &rom);
        for m in [&mut e, &mut other] {
            m.step_frame();
            assert_eq!(m.cart().data.rom_crc32, raw.rom_crc32);
            assert_eq!(m.cart().data.quirk, profile);
            assert_eq!(m.cart().data.prg, prg);
            assert_eq!(m.cart().data.chr[..graphics.len()], graphics);
            assert_eq!(m.cart().data.trainer_data, trainer);
        }
        assert_eq!(other.cpu().pc, e.cpu().pc);
        assert_eq!(other.framebuffer(), e.framebuffer());
    }
}

#[test]
fn rebuilding_the_board_replaces_the_previous_image_profile() {
    use yukines_core::rom::RomQuirk;
    for mapper in [115, 248] {
        let mut rom = image(mapper, 0, 32, 64);
        rom[7] &= !8;
        let mut e = load(&rom);
        for (crc, last, profile) in [
            (0x81EB_D060, 63, RomQuirk::DirectMmc3Prg),
            (0x81EB_D061, 31, RomQuirk::None),
            (0x81EB_D060, 63, RomQuirk::DirectMmc3Prg),
        ] {
            rebuild_board(&mut e, crc);
            assert_eq!(e.cart().data.quirk, profile);
            assert_eq!(read(&mut e, 0xE000), last);
            e.soft_reset();
            let mut other = board_with_crc(&rom, crc);
            other.load_state(&e.save_state().unwrap()).unwrap();
            assert_eq!(read(&mut other, 0xE000), last);
            other.reset();
            assert_eq!(read(&mut other, 0xE000), last);
            assert_eq!(other.cart().data.rom_crc32, crc);
        }
    }
}

#[test]
fn rom_profiles_respect_header_format_submapper_and_chip_size() {
    use yukines_core::rom::RomQuirk;
    for (mapper, sub, nes2, prg, chr, crc, expected) in [
        (45, 1, true, 32, 64, 0x05EA_FB72, RomQuirk::None),
        (134, 0, true, 16, 64, 0xE902_B515, RomQuirk::None),
        (114, 0, false, 8, 16, 0x80EB_1839, RomQuirk::BoogermanWiring),
        (114, 0, true, 8, 16, 0x80EB_1839, RomQuirk::None),
        (178, 0, true, 64, 0, 0x9259_26BC, RomQuirk::SwappedPrgGroups),
        (178, 1, true, 64, 0, 0x9259_26BC, RomQuirk::None),
        (178, 0, true, 32, 0, 0x9259_26BC, RomQuirk::None),
        (195, 0, true, 32, 32, 0x396A_5F92, RomQuirk::FixedChrRamPages),
        (4, 0, true, 32, 32, 0x396A_5F92, RomQuirk::None),
        (422, 0, true, 64, 64, 0x5789_017D, RomQuirk::None),
        (534, 0, true, 128, 128, 0xB272_4618, RomQuirk::None),
    ] {
        let mut rom = image(mapper, sub, prg, chr);
        if !nes2 {
            rom[7] &= !8;
        }
        let e = board_with_crc(&rom, crc);
        assert_eq!(e.cart().data.quirk, expected, "{mapper}.{sub} {crc:08X}");
    }
}

#[test]
fn legacy_mmc3_trainer_identifies_three_independent_prg_slots() {
    let mut rom = image(4, 0, 8, 16);
    let vector = 16 + 8 * 16384 - 4;
    rom[vector..vector + 2].copy_from_slice(&0xE235u16.to_le_bytes());
    rom[5] = 8;
    let mut trainer = [0; 512];
    for (i, command) in [6, 7, 0x46].into_iter().enumerate() {
        let offset = 0x30 + 16 * i;
        trainer[4 * i..4 * i + 3].copy_from_slice(&[0x4C, offset as u8, 0x70]);
        trainer[offset..offset + 11].copy_from_slice(&[
            0x48, 0xA9, command, 0x8D, 0, 0x80, 0x68, 0x8D, 1, 0x80, 0x60,
        ]);
    }
    let mut rom = with_trainer(rom, &trainer);
    // An explicit NES 2.0 mapper assignment is authoritative.
    assert_eq!(load(&rom).cart().data.mapper_number, 4);
    rom[7] = 0;
    let mut e = load(&rom);
    assert_eq!(e.cart().data.mapper_number, 100);
    assert_eq!(e.cart().data.chr_rom_size, 128 * 1024);
    assert_eq!(e.cpu().pc, 0xE235);
    for (cmd, page) in [(6, 3), (7, 5), (0x46, 9), (2, 97)] {
        write(&mut e, 0x8000, cmd);
        write(&mut e, 0x8001, page);
    }
    let mut other = restored(&e, &rom);
    for m in [&mut e, &mut other] {
        for (addr, page) in [(0x8000, 3), (0xA000, 5), (0xC000, 9)] {
            assert_eq!(read(m, addr), page);
        }
        assert_eq!(chr(m, 0x1000), 97);
        write(m, 0xB003, 2);
        m.soft_reset();
        write(m, 0x6000, 0xC5);
        assert_eq!(read(m, 0x6000), 0xC5);
        assert_eq!(m.cpu().pc, 0xE235);
        m.reset();
        assert_eq!(m.cpu().pc, 0xE235);
    }

    // A bootstrap with a single JMP still runs at $7000.
    rom[16 + 4] = 0;
    assert_eq!(load(&rom).cpu().pc, 0x7000);
    // A plain MMC3 trainer can select $06/$07 without an independent $46.
    rom[16 + 0x52] = 6;
    let e = load(&rom);
    assert_eq!(e.cart().data.mapper_number, 4);
    assert_eq!(e.cart().data.chr_rom_size, 65536);
    // A game initializing both MMC3 modes in sequence is also insufficient.
    for (i, cmd) in [6, 7, 0x46].into_iter().enumerate() {
        let pos = 16 + 0x30 + i * 16;
        rom[pos..pos + 11].copy_from_slice(&[0xA9, cmd, 0x8D, 0, 0x80, 0xA9, 1, 0x8D, 1, 0x80, 0x60]);
    }
    assert_eq!(load(&rom).cart().data.mapper_number, 4);
}

#[test]
fn mmc3_trainer_can_run_and_update_counters_after_a001_disables_ram() {
    let mut rom = with_trainer(image(4, 0, 8, 16), &[0xA5, 0x4A, 0x60]);
    for active in [false, true] {
        if active {
            rom[7] &= !8;
        }
        let mut e = load(&rom);
        write(&mut e, 0xA001, 0);
        write(&mut e, 0x71FF, 0x57);
        let mut other = restored(&e, &rom);
        for m in [&mut e, &mut other] {
            for (addr, value) in [(0x6FFF, 0x93), (0x7000, 0xA5), (0x71FF, 0x57), (0x7200, 0x93)] {
                m.bus_mut().dma_drive_bus(0x93);
                assert_eq!(read(m, addr), if active { value } else { 0x93 });
            }
            m.soft_reset();
            write(m, 0xA001, 0x80);
            assert_eq!(read(m, 0x71FF), if active { 0x57 } else { 0 });
            write(m, 0xA001, 0xFF);
            write(m, 0x7000, 0x68);
            write(m, 0x7200, 0x44);
            assert_eq!(read(m, 0x7000), if active { 0x68 } else { 0xA5 });
            assert_eq!(read(m, 0x7200), 0);
            m.reset();
            assert_eq!(read(m, 0x71FF), 0);
            assert_eq!(read(m, 0x7000), 0xA5);
        }
    }

    let mut bare = image(4, 0, 8, 16);
    bare[7] &= !8;
    let mut e = board_with_crc(&bare, 0x0142_6D34);
    write(&mut e, 0xA001, 0);
    e.bus_mut().dma_drive_bus(0x93);
    assert_eq!(read(&mut e, 0x7000), 0x93);
}

#[test]
fn hk_sf3_trainer_is_readable_without_intercepting_prg_and_irq_writes() {
    let mut bare = image(91, 0, 8, 64);
    bare[7] &= !8;
    let mut bytes = [0; 512];
    bytes[0] = 0xA5;
    bytes[0x10] = 0x60;
    bytes[511] = 0x36;
    let rom = with_trainer(bare.clone(), &bytes);
    let mut e = load(&rom);
    write(&mut e, 0x7000, 7);
    write(&mut e, 0x7001, 9);
    write(&mut e, 0x7003, 0);
    let mut other = restored(&e, &rom);
    for m in [&mut e, &mut other] {
        assert_eq!((read(m, 0x8000), read(m, 0xA000)), (7, 9));
        assert_eq!(read(m, 0x6FFF), 0xFF);
        assert_eq!(read(m, 0x7000), 0xA5);
        assert_eq!(m.bus().peek(0x7010), 0x60);
        assert_eq!(read(m, 0x71FF), 0x36);
        assert_eq!(read(m, 0x7200), 0xFF);
        for scanline in 0..8 {
            m.cart_mut().ppu_clock(
                0,
                &yukines_core::mappers::PpuBusCtx {
                    scanline,
                    dot: 320,
                    render_enabled: true,
                    ..Default::default()
                },
            );
        }
        assert!(m.cart().irq_line());
        write(m, 0x7002, 0);
        assert!(!m.cart().irq_line());
        m.soft_reset();
        assert_eq!(read(m, 0x7010), 0x60);
        m.reset();
        assert_eq!(read(m, 0x7010), 0x60);
    }
    assert_eq!(read(&mut load(&bare), 0x7000), 0xFF);
}

#[test]
fn yg_multicart_menu_uses_the_last_two_pages_of_the_first_mmc3_window() {
    for banks in [40, 48] {
        let rom = image(45, 0, banks, banks * 2);
        let mut e = load(&rom);
        assert_eq!(read(&mut e, 0xC000), 62);
        assert_eq!(read(&mut e, 0xE000), 63);
        write(&mut e, 0x8000, 0x46);
        write(&mut e, 0x8001, 7);
        let mut other = restored(&e, &rom);
        for m in [&mut e, &mut other] {
            assert_eq!(read(m, 0x8000), 62);
            assert_eq!(read(m, 0xC000), 7);
            for value in [0, 0x40, 0x0F, 0x70] {
                write(m, 0x6000, value);
            }
            assert_eq!(read(m, 0x8000), 78);
            assert_eq!(read(m, 0xE000), 79);
            m.soft_reset();
            assert_eq!(read(m, 0xE000), 63);
            m.reset();
            assert_eq!(read(m, 0xE000), 63);
        }
    }
}

#[test]
fn fk23_menu_reads_the_floating_bus_and_enters_the_correct_reset_bank() {
    let mut rom = image(176, 0, 64, 128);
    rom[7] &= !8;
    for (crc, first) in [(0xD4C4_7179, 63), (0xD4C4_7178, 127)] {
        let mut e = board_with_crc(&rom, crc);
        assert_eq!(read(&mut e, 0xE000), first);
        write(&mut e, 0x5FF0, 0x44);
        write(&mut e, 0x5FF1, 0x3E);
        write(&mut e, 0x5FF2, 0x7F);
        for (index, value) in [(6, 0xFD), (7, 0xFE)] {
            write(&mut e, 0x8000, index);
            write(&mut e, 0x8001, value);
        }
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for m in [&mut e, &mut other] {
            assert_eq!(read(m, 0xE000), 127);
            write(m, 0x5FF3, 0);
            write(m, 0x5FF0, 0x12);
            write(m, 0x5FF1, 0x20);
            write(m, 0x5FF2, 0x30);
            let pages = if first == 63 { (64, 65) } else { (77, 78) };
            assert_eq!((read(m, 0x8000), read(m, 0xA000)), pages);
            write(m, 0x8000, 7);
            write(m, 0x8001, 5);
            assert_eq!(read(m, 0xA000), 69);
            m.soft_reset();
            assert_eq!(read(m, 0xE000), first);
            m.reset();
            assert_eq!(read(m, 0xE000), first);
        }
    }
    let mut declared = board_with_crc(&image(176, 1, 64, 128), 0xD4C4_7179);
    assert_eq!(read(&mut declared, 0xE000), 127);
    let mut e = load(&image(176, 0, 32, 64));
    for value in [0x50, 0x6A] {
        e.bus_mut().dma_drive_bus(value);
        assert_eq!(e.bus().peek(0x5000), value);
        assert_eq!(read(&mut e, 0x5000), value);
    }
}

#[test]
fn n163_boot_window_precedes_the_first_prg_register_write() {
    for size in [8, 32] {
        let rom = image(19, 0, size, 8);
        let mut e = load(&rom);
        let base = size as u8 * 2 - 4;
        for i in 0..4 {
            assert_eq!(read(&mut e, 0x8000 + i * 0x2000), base + i as u8);
        }
        write(&mut e, 0xF000, 7);
        let mut other = restored(&e, &rom);
        for m in [&mut e, &mut other] {
            m.soft_reset();
            assert_eq!(read(m, 0xC000), 7);
            m.reset();
            assert_eq!(read(m, 0xC000), base + 2);
        }
    }
    let mut namco175 = load(&image(210, 1, 8, 8));
    assert_eq!(read(&mut namco175, 0xC000), 0);
}

#[test]
fn n163_menu_keeps_its_copy_counter_writable_while_addressing_sound_ram() {
    let mut rom = image(19, 0, 32, 1);
    rom[6] |= 2;
    rom[10] = 7;
    rom[11] = 7;
    for (crc, writable) in [(0x2DC8_AFF7, true), (0x2DC8_AFF8, false)] {
        let mut e = board_with_crc(&rom, crc);
        write(&mut e, 0xF800, 0x40);
        write(&mut e, 0x6000, 4);
        write(&mut e, 0x6800, 9);
        write(&mut e, 0xF800, 0x80);
        write(&mut e, 0x4800, 0x56);
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for m in [&mut e, &mut other] {
            write(m, 0x6000, 3);
            write(m, 0x6800, 8);
            assert_eq!(read(m, 0x6000), if writable { 3 } else { 4 });
            assert_eq!(read(m, 0x6800), 9);
            write(m, 0x4800, 0x78);
            write(m, 0xF800, 0x80);
            assert_eq!(read(m, 0x4800), 0x56);
            assert_eq!(read(m, 0x4800), 0x78);
            m.soft_reset();
            write(m, 0x6000, 2);
            assert_eq!(read(m, 0x6000), if writable { 2 } else { 4 });
            m.reset();
            write(m, 0xF800, 0x80);
            write(m, 0x6000, 1);
            assert_eq!(read(m, 0x6000), if writable { 1 } else { 0 });
        }
    }
}

#[test]
fn mmc5_intro_end_masks_only_the_affected_pcm_command() {
    let mut rom = image(5, 0, 64, 32);
    rom[6] |= 2;
    rom[7] &= !8;
    for (crc, masked) in [(0xFD45_5096, true), (0xFD45_5097, false)] {
        let mut e = board_with_crc(&rom, crc);
        write(&mut e, 0x5100, 3);
        write(&mut e, 0x5114, 0x80);
        write(&mut e, 0x5010, 0xFF);
        assert_eq!(read(&mut e, 0x8000), 0);
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for m in [&mut e, &mut other] {
            assert_eq!(m.cart().irq_line(), !masked);
            assert_eq!(read(m, 0x5010) & 0x80 != 0, !masked);
            assert!(!m.cart().irq_line());
            write(m, 0x5010, 0x81);
            assert_eq!(read(m, 0x8000), 0);
            assert!(m.cart().irq_line());
            assert_eq!(read(m, 0x5010) & 0x80, 0x80);
            m.reset();
            assert!(!m.cart().irq_line());
        }
    }
}

#[test]
fn vrc7_translation_can_install_its_boot_vector_before_wram_control() {
    let mut rom = image(85, 0, 64, 0);
    rom[6] |= 2;
    rom[10] = 0x70;
    rom[11] = 9;
    for (crc, enabled) in [(0xBEEE_D987, true), (0xBEEE_D986, false)] {
        let mut e = board_with_crc(&rom, crc);
        write(&mut e, 0x6409, 0x36);
        write(&mut e, 0x640A, 0x96);
        write(&mut e, 0xE000, 0);
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for m in [&mut e, &mut other] {
            m.soft_reset();
            write(m, 0x6409, 0xAB);
            write(m, 0xE000, 0x80);
            assert_eq!(read(m, 0x6409), if enabled { 0x36 } else { 0 });
            assert_eq!(read(m, 0x640A), if enabled { 0x96 } else { 0 });
            m.reset();
            write(m, 0x6409, 0x72);
            write(m, 0xE000, 0x80);
            assert_eq!(read(m, 0x6409), if enabled { 0x72 } else { 0 });
        }
    }
    for (sub, chr_ram) in [(0, 7), (2, 9)] {
        rom[8] = sub << 4;
        rom[11] = chr_ram;
        let e = board_with_crc(&rom, 0xBEEE_D987);
        assert_eq!(e.cart().data.quirk, yukines_core::rom::RomQuirk::None);
    }
}

#[test]
fn ga23c_short_chr_chips_ignore_disconnected_outer_lines() {
    // MMK-011-01 has 320 KiB, Xiao Long has 40 KiB.
    for (size, reg, first) in [(40, 0x9A, 264), (5, 0x8A, 8), (64, 0x9A, 264)] {
        let mut rom = image(45, 0, 64, size);
        let offset = 16 + 0x100000 + first * 1024;
        rom[offset] = 0xA5;
        rom[offset + 8191] = 0xF3;
        let mut e = load(&rom);
        for value in [8, 0x34, reg, 0xFC] {
            write(&mut e, 0x6000, value);
        }
        let mut other = restored(&e, &rom);
        for m in [&mut e, &mut other] {
            assert_eq!(chr(m, 0), 0xA5);
            assert_eq!(chr(m, 0x1FFF), 0xF3);
            m.soft_reset();
            assert_eq!(chr(m, 0), 0);
        }
    }
}

#[test]
fn mapper45_outer_chr_bits_select_the_menu_tiles_and_cursor() {
    for (prg, chr_size, values, inner, expected) in [
        (128, 255, [0xE8, 0x30, 0xFF, 0x30], 0x80, 0x7E8),
        (32, 64, [0x90, 0x38, 0x9D, 0x38], 0, 0x190),
        (32, 46, [0xF0, 0x30, 0x8E, 0x30], 4, 0xF4),
    ] {
        let mut rom = image(45, 0, prg, chr_size);
        let start = 16 + prg * 16384;
        rom[start + expected * 1024] = 0xA6;
        let mut e = load(&rom);
        for value in values {
            write(&mut e, 0x6000, value);
        }
        write(&mut e, 0x8000, 2);
        write(&mut e, 0x8001, inner);
        let mut other = restored(&e, &rom);
        for m in [&mut e, &mut other] {
            assert_eq!(chr(m, 0x1000), 0xA6);
            m.soft_reset();
            assert_eq!(chr(m, 0x1000), 4);
        }
    }
}

#[test]
fn jy802_keeps_chr_a17_on_the_inner_pages_in_its_legacy_menu() {
    let mut rom = image(45, 0, 64, 128);
    for (legacy, crc, first) in [
        (true, 0x10E3_D721, 0x31),
        (true, 0x10E3_D722, 0xB1),
        (false, 0x10E3_D721, 0xB1),
    ] {
        rom[7] = (rom[7] & !8) | if legacy { 0 } else { 8 };
        let mut e = board_with_crc(&rom, crc);
        for value in [0x80, 0x30, 0x1F, 0xB0] {
            write(&mut e, 0x6000, value);
        }
        for (register, value) in [(2, 0x31), (3, 0xB3)] {
            write(&mut e, 0x8000, register);
            write(&mut e, 0x8001, value);
        }
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for m in [&mut e, &mut other] {
            assert_eq!(chr(m, 0x1000), first);
            assert_eq!(chr(m, 0x1400), 0xB3);
            m.soft_reset();
            assert_eq!(chr(m, 0x1000), 4);
        }
    }
}

#[test]
fn mapper45_outer_latch_drives_overlapping_prg_lines_on_both_windows() {
    // Super Games entry 3 drives A18. VT-414 entries drive A17 as well.
    for (values, base) in [([0, 0x20, 0x1F, 0], 0x20), ([0x80, 0x30, 0x1D, 0x20], 0x30)] {
        let rom = image(45, 0, 32, 64);
        let mut e = load(&rom);
        for value in values {
            write(&mut e, 0x6000, value);
        }
        write(&mut e, 0x8000, 6);
        write(&mut e, 0x8001, 11);
        write(&mut e, 0x8000, 7);
        write(&mut e, 0x8001, 5);
        let mut other = restored(&e, &rom);
        for m in [&mut e, &mut other] {
            assert_eq!(read(m, 0x8000), base + 11);
            assert_eq!(read(m, 0xA000), base + 5);
            assert_eq!(read(m, 0xE000), 63);
            m.soft_reset();
            assert_eq!(read(m, 0x8000), 0);
        }
    }
}

#[test]
fn classic_games_music_c_uses_outer_prg_a18_for_the_menu_driver() {
    let mut rom = image(45, 0, 128, 255);
    rom[7] &= !8;
    for crc in [0xD468_F1B5, 0xD468_F1B6] {
        let mut e = board_with_crc(&rom, crc);
        for value in [0, 0x20, 0x1F, 0] {
            write(&mut e, 0x6000, value);
        }
        write(&mut e, 0x8000, 6);
        write(&mut e, 0x8001, 11);
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for m in [&mut e, &mut other] {
            assert_eq!(read(m, 0x8000), 0x2B);
            assert_eq!(read(m, 0xC000), 62);
            for value in [0, 0x40, 0x0F, 0x70] {
                write(m, 0x6000, value);
            }
            assert_eq!(read(m, 0x8000), 75);
            m.soft_reset();
            assert_eq!(read(m, 0x8000), 0);
            m.reset();
            assert_eq!(read(m, 0x8000), 0);
        }
    }
}

#[test]
fn expanded_mmc1_translation_banks_fonts_below_a_fixed_program_page() {
    let mut rom = image(1, 0, 18, 0);
    let mut declared = board_with_crc(&rom, 0x74FC_4122);
    assert_eq!(read(&mut declared, 0xC000), 30);
    rom[7] &= !8;
    for (crc, fixed) in [(0x74FC_4122, 34), (0x74FC_4123, 30)] {
        let mut e = board_with_crc(&rom, crc);
        assert_eq!(read(&mut e, 0xC000), fixed);
        serial(&mut e, 0xE000, 15);
        assert_eq!(read(&mut e, 0x8000), 30);
        serial(&mut e, 0xE000, 16);
        write(&mut e, 0x6700, 0x56);
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for m in [&mut e, &mut other] {
            assert_eq!(read(m, 0x8000), if fixed == 34 { 32 } else { 0 });
            assert_eq!(read(m, 0xC000), fixed);
            serial(m, 0xE000, 1);
            assert_eq!(read(m, 0x6700), if fixed == 34 { 0x56 } else { 0 });
            m.soft_reset();
            assert_eq!(read(m, 0xC000), fixed);
            m.reset();
            assert_eq!(read(m, 0xC000), fixed);
            assert_eq!(read(m, 0x8000), 0);
        }
    }
}

#[test]
fn mapper52_distinguishes_the_two_legacy_chr_ram_layouts() {
    for (sub, size, ram_latch, rom_latch) in [
        (13, 32, 0xDB, 0xF9),
        (13, 64, 0xF9, 0xDB),
        (14, 64, 0xF9, 0xDB),
    ] {
        let mut rom = image(52, sub, size, size * 2);
        rom[11] = 7;
        let mut e = load(&rom);
        assert_eq!(e.cart().data.submapper, sub);
        write(&mut e, 0x6001, ram_latch);
        set_chr(&mut e, 0x0000, 0x5D);
        set_chr(&mut e, 0x1000, 0xB3);
        write(&mut e, 0x8000, 0x80);
        write(&mut e, 0x8001, 6);
        let mut other = restored(&e, &rom);
        for m in [&mut e, &mut other] {
            assert_eq!(chr(m, 0), 0x5D);
            assert_eq!(chr(m, 0x1000), 0xB3);
            m.soft_reset();
            write(m, 0x6001, rom_latch);
            set_chr(m, 0, 0x42);
            assert_eq!(chr(m, 0), 0x80);
            m.reset();
            assert_eq!(chr(m, 0), 0);
        }
    }
}

#[test]
fn legacy_super_card_selects_both_latches_and_locks_them_together() {
    let legacy_image = |sub| {
        let mut rom = image(52, sub, 128, 256);
        rom[6] &= !1; // Legacy headers specify horizontal mirroring.
        rom[9] = 0x10;
        for page in 0..2048 {
            rom[16 + 0x200000 + page * 1024 + 1] = (page >> 8) as u8;
        }
        rom
    };
    let rom = legacy_image(2);
    for crc in [0xF66F_31C1, 0x2BE2_EE59, 0x4B7B_E1BF, 0xD367_038B, 0] {
        let mut e = board_with_crc(&rom, crc);
        assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
        write(&mut e, 0xA000, 1);
        write(&mut e, 0x6000, 0x38);
        write(&mut e, 0x6010, 0xF9);
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for m in [&mut e, &mut other] {
            write(m, 0x6000, 0);
            write(m, 0x6010, 0);
            assert_eq!(read(m, 0x8000), 240);
            assert_eq!(read(m, 0xE000), 255);
            assert_eq!((chr(m, 0), chr(m, 1)), (128, 7));
            assert_eq!(m.cart().data.mirroring, Mirroring::Horizontal);
            // A12 alone must not trigger the 8210's scanline IRQ.
            write(m, 0xC000, 0);
            write(m, 0xC001, 0);
            write(m, 0xE001, 0);
            m.cart_mut().ppu_clock(0x1000, &Default::default());
            assert!(!m.cart().irq_line());
            m.cart_mut().ppu_clock(
                0,
                &yukines_core::mappers::PpuBusCtx {
                    scanline: 0,
                    dot: 260,
                    render_enabled: true,
                    ..Default::default()
                },
            );
            assert!(m.cart().irq_line());
            m.soft_reset();
            assert!(!m.cart().irq_line());
            assert_eq!(read(m, 0x8000), 0);
            assert_eq!(read(m, 0xE000), 31);
            write(m, 0x7FE0, 0x08);
            write(m, 0x7FF0, 0x80);
            assert_eq!(read(m, 0x8000), 32);
            m.reset();
            assert_eq!(m.cart().data.mirroring, Mirroring::Vertical);
            assert_eq!(read(m, 0x8000), 0);
        }
    }
    for mut control in [image(52, 2, 64, 128), legacy_image(0), legacy_image(14)] {
        control[6] &= !1;
        let mut e = board_with_crc(&control, 0x4B7B_E1BF);
        assert_eq!(e.cart().data.mirroring, Mirroring::Horizontal);
        write(&mut e, 0x6000, 0x38);
        write(&mut e, 0x6010, 0xF9);
        assert_eq!(read(&mut e, 0x8000), 16);
    }
}

#[test]
fn old_mapper_assignments_retain_identity_and_use_the_correct_board() {
    for (old, crc, current, sub) in [
        (301, 0x4ae9_ee7d, 242, 3),
        (411, 0xc1a0_e1f2, 45, 0),
        (454, 0x45fa_b9d7, 280, 0),
    ] {
        let rom = image(old, 0, 64, 0);
        let mut e = board_with_crc(&rom, crc);
        let mut other = load(&image(current, sub, 64, 0));
        let mut ordinary = load(&rom);
        let trace = |e: &mut Emulator| {
            let mut result = vec![];
            for (addr, val) in [
                (0x6000, 1),
                (0x6000, 0x40),
                (0x6000, 0x0f),
                (0x6000, 4),
                (0x819f, 6),
                (0x829f, 6),
                (0x8001, 2),
            ] {
                write(e, addr, val);
                result.push([0x8000, 0xa000, 0xc000, 0xe000].map(|a| read(e, a)));
            }
            result
        };
        let expected = trace(&mut other);
        assert_eq!(trace(&mut e), expected, "legacy {old}");
        assert_ne!(trace(&mut ordinary), expected, "ordinary {old}");
        assert_eq!(e.cart().data.mapper_number, old);
        let mut restored = board_with_crc(&rom, crc);
        restored.load_state(&e.save_state().unwrap()).unwrap();
        assert_eq!(trace(&mut restored), trace(&mut e));
        e.reset();
        assert_eq!(trace(&mut e), expected);
    }
}

#[test]
fn fds_conversions_decode_both_the_modern_and_rotated_early_layouts() {
    let mut rom = image(347, 0, 8, 0);
    for (tag, page) in rom[16..].chunks_exact_mut(1024).enumerate() {
        page[0] = tag as u8;
    }
    for (crc, tags) in [(0xfa4d_ac91, [12, 40, 41, 43]), (0, [76, 11, 8, 10])] {
        let mut e = board_with_crc(&rom, crc);
        write(&mut e, 0x8003, 0);
        write(&mut e, 0x9002, 0);
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for emu in [&mut e, &mut other] {
            assert_eq!([0x7000, 0x6c00, 0xc000, 0xc800].map(|a| read(emu, a)), tags);
        }
    }
    let rom = image(538, 0, 8, 0);
    for (crc, tags) in [(0xa8c6_d77d, [8, 1, 14, 7, 15]), (0, [1, 10, 13, 14, 15])] {
        let mut e = board_with_crc(&rom, crc);
        write(&mut e, 0xc000, 1);
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for emu in [&mut e, &mut other] {
            assert_eq!(
                [0x6000, 0x8000, 0xa000, 0xc000, 0xe000].map(|a| read(emu, a)),
                tags
            );
        }
    }
}

#[test]
fn mini_mix_host_instructions_are_local_to_the_identified_prg_pages() {
    for (mapper, crc, offset, addr, stored, decoded) in [
        (1, 0xf540_474e, 0x3dcaa, 0xdcaa, 0xfb, 0x8d),
        (1, 0xf540_474e, 0x3c123, 0xc123, 0xff, 0xa5),
        (1, 0xf540_474e, 0x3c7ba, 0xc7ba, 0xfa, 0x88),
        (1, 0x5ec8_86a4, 0x3c130, 0xc130, 0xfb, 0x8d),
        (1, 0x5ec8_86a4, 0x3c161, 0xc161, 0xff, 0xa5),
        (4, 0xa55f_66d7, 0x1fec9, 0xfec9, 0xfc, 0xe8),
    ] {
        let mut rom = image(mapper, 0, if mapper == 1 { 16 } else { 8 }, 0);
        rom[16 + offset] = stored;
        rom[16 + offset - 1] = stored;
        let mut e = board_with_crc(&rom, crc);
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for emu in [&mut e, &mut other] {
            assert_eq!(read(emu, addr), decoded);
            assert_eq!(emu.bus().peek(addr), decoded);
            assert_eq!(read(emu, addr - 1), stored);
            assert_eq!(emu.cart().data.prg[offset], stored);
        }
        assert_eq!(read(&mut load(&rom), addr), stored);
        if mapper == 1 {
            serial(&mut e, 0x8000, 8);
            assert_ne!(read(&mut e, addr), decoded);
        }
    }
}

#[test]
fn soft_reset_starts_a_field_and_cancels_in_flight_ppu_writes_without_erasing_memory() {
    let rom = image(4, 0, 2, 1);
    let mut e = load(&rom);
    {
        let b = e.bus_mut();
        b.ppu.scanline = 239;
        b.ppu.dot = 340;
        b.ppu.odd_frame = true;
        b.ppu.frame_count = 43;
        b.ppu.frame_complete = true;
        b.ppu.oam[7] = 0x71;
        b.ppu.poke_nametable(&mut b.cart, None, 0x2113, 0x5a);
    }
    write(&mut e, 0x2006, 0x21);
    write(&mut e, 0x2006, 0x13);
    e.bus_mut().ppu.commit_pending_v();
    write(&mut e, 0x2000, 0xa4);
    write(&mut e, 0x2001, 0x1f);
    write(&mut e, 0x2006, 0x22);
    write(&mut e, 0x2006, 0x34);
    e.soft_reset();
    let b = e.bus();
    assert_eq!((b.ppu.frame_count, b.ppu.scanline, b.ppu.dot), (43, 0, 21));
    assert!(!b.ppu.odd_frame && !b.ppu.frame_complete && !b.ppu.render_enabled());
    assert!(!b.ppu.sprite_16 && !b.ppu.nmi_asserted);
    assert_eq!(b.ppu.oam[7], 0x71);
    assert_eq!(b.ppu.peek_nametable(&b.cart, None, 0x2113), 0x5a);
    let mut other = restored(&e, &rom);
    for m in [&mut e, &mut other] {
        write(m, 0x2007, 0xa5);
        write(m, 0x2007, 0x7e);
        let b = m.bus();
        assert_eq!(b.ppu.peek_nametable(&b.cart, None, 0x2113), 0xa5);
        assert_eq!(b.ppu.peek_nametable(&b.cart, None, 0x2114), 0x7e);
        assert_eq!(b.ppu.peek_nametable(&b.cart, None, 0x2234), 0);
    }
}

#[test]
fn reset_entry_windows_are_image_specific_and_preserve_cpu_and_cartridge_ram() {
    for (mapper, sub, special, address, paged, startup) in [
        (1, 0, 0xd73f_6974, 0x8000, 6, 0),
        (1, 0, 0x63ee_59f8, 0x8000, 6, 0),
        (2, 2, 0x6d61_8ddd, 0x8000, 6, 0),
        (34, 0, 0xae1a_88a9, 0x8000, 12, 0),
        (281, 0, 0xe7d7_fa3c, 0xe000, 0, 31),
        (6, 1, 0xa140_09af, 0x8000, 3, 12),
    ] {
        let mut rom = image(mapper, sub, 16, 0);
        rom[16 + 0x100] = 0xff; // No conflicts when latching through $8100.
        for crc in [special, 0] {
            let mut e = board_with_crc(&rom, crc);
            write(&mut e, 0x01fa, 0xc1);
            if mapper == 6 {
                write(&mut e, 0x6005, 0x7f);
            }
            match mapper {
                1 => serial(&mut e, 0xe000, 3),
                2 | 34 => write(&mut e, 0x8100, 3),
                281 => write(&mut e, 0xd000, 0x1e),
                6 => {
                    write(&mut e, 0x43fe, 0);
                    write(&mut e, 0x4504, 12);
                }
                _ => unreachable!(),
            }
            let mut other = board_with_crc(&rom, crc);
            other.load_state(&e.save_state().unwrap()).unwrap();
            for m in [&mut e, &mut other] {
                assert_eq!(read(m, address), paged, "mapper {mapper} before reset");
                m.soft_reset();
                assert_eq!(read(m, 0x01fa), 0xc1);
                if mapper == 6 {
                    assert_eq!(read(m, 0x6005), 0x7f);
                    write(m, 0x42ff, 0xc0);
                }
                let expected = if crc == special { startup } else { paged };
                assert_eq!(read(m, address), expected, "mapper {mapper} CRC {crc:08x}");
            }
            other.load_state(&e.save_state().unwrap()).unwrap();
            assert_eq!(read(&mut e, address), read(&mut other, address));
        }
    }
}

#[test]
fn vt_pinball_parallel_inputs_pulses_and_acknowledgement_replay() {
    let mut rom = yukines_tests::vt_test_rom(7, 256, 0, &[0x4c, 0x00, 0xe0]);
    rom[15] = 0x33;
    let mut e = load(&rom);
    write(&mut e, 0x4016, 0);
    assert_eq!(read(&mut e, 0x4017) & 0x1f, 0x18);
    // The receiver must eventually report full even if the CPU polls it.
    for _ in 0..64 {
        write(&mut e, 0x4016, 4);
        write(&mut e, 0x4016, 0);
    }
    assert_eq!(read(&mut e, 0x4017) & 0x1f, 8);
    write(&mut e, 0x4016, 4);
    for (keys, value) in [(1, 4), (2, 2), (8, 1), (0x40, 2), (0x80, 4), (0xcb, 7)] {
        e.set_buttons1(keys);
        assert_eq!(read(&mut e, 0x4017) & 0x0f, value);
    }
    e.set_buttons1(0x24);
    for _ in 0..4 {
        assert_eq!(read(&mut e, 0x4016) & 3, 3);
    }
    assert_eq!(read(&mut e, 0x4016) & 3, 2);
    let mut other = restored(&e, &rom);
    for _ in 0..127 {
        for m in [&mut e, &mut other] {
            assert_eq!(read(m, 0x4016) & 3, 2);
        }
        assert_eq!(read(&mut e, 0x4017), read(&mut other, 0x4017));
    }
    for m in [&mut e, &mut other] {
        assert_eq!(read(m, 0x4016) & 3, 3);
        assert_eq!(read(m, 0x4017) & 0x18, 0);
        m.step_frame();
        assert_eq!(read(m, 0x4017) & 0x18, 0x10);
        m.set_buttons1(0);
        m.soft_reset();
        let pulses = (0..12).filter(|_| read(m, 0x4016) & 1 == 0).count();
        assert_eq!(pulses, 2);
        write(m, 0x4016, 0);
        assert_eq!(read(m, 0x4017) & 0x0f, 8);
    }
}

#[test]
fn pec586_monochrome_fetch_uses_the_same_plane_for_both_bits_and_follows_nt_a9() {
    for (mapper, prg) in [(257, 8), (371, 64), (440, 8), (442, 32)] {
        let rom = image(mapper, 0, prg, 0);
        let mut e = load(&rom);
        for row in 0..8 {
            set_chr(&mut e, row, 0xff);
            set_chr(&mut e, row + 8, 0);
            set_chr(&mut e, 0x1000 + row, 0);
            set_chr(&mut e, 0x1008 + row, 0xff);
        }
        write(&mut e, 0x5000, 0x80);
        for high in [0x3f, 0] {
            write(&mut e, 0x2006, high);
            write(&mut e, 0x2006, 0);
            e.bus_mut().ppu.commit_pending_v();
            if high != 0 {
                for c in [0x0f, 0x16, 0x1a, 0x30] {
                    write(&mut e, 0x2007, c);
                }
            }
        }
        write(&mut e, 0x2001, 0x0a);
        let mut e = restored(&e, &rom);
        for _ in 0..(341 * 180) {
            e.bus_mut().tick_ppu();
        }
        let pixels = &e.bus().ppu.raw_pixels;
        for (row, first, second) in [(24, 0x30, 0x0f), (152, 0x0f, 0x30)] {
            let start = row * 256 + 32;
            assert_eq!(
                &pixels[start..start + 8],
                &[first; 8],
                "mapper {mapper} row {row}"
            );
            assert_eq!(
                &pixels[start + 8..start + 16],
                &[second; 8],
                "mapper {mapper} row {row}"
            );
        }
    }
}

#[test]
fn golden_key_selects_the_eleven_row_keyboard_and_drives_both_serial_lines() {
    use yukines_core::input::{ExpansionDevice, Key, KeyboardState};
    let mut rom = image(442, 0, 32, 0);
    rom[15] = 0x24;
    let mut e = load(&rom);
    assert_eq!(
        e.bus().input.keyboard_device(),
        Some(ExpansionDevice::GoldenKeyboard)
    );
    let mut keys = KeyboardState::default();
    for key in [Key::Num1, Key::LeftShift, Key::Enter, Key::F10] {
        keys.set(key, true);
    }
    e.bus_mut().input.set_keyboard(keys);
    write(&mut e, 0x5400, 0x10);
    assert_eq!(read(&mut e, 0x5500), 9);
    assert_eq!(e.bus().peek(0x5d00), 9);
    write(&mut e, 0x4016, 0);
    write(&mut e, 0x4016, 2);
    for row in 0..11 {
        let mut bits = 0;
        for i in 0..8 {
            if (row, i) == (0, 3) {
                e = restored(&e, &rom);
            }
            let lines = read(&mut e, 0x4017);
            assert_eq!(lines & 0x40, (lines & 2) << 5);
            bits = (bits << 1) | ((lines >> 1) & 1);
        }
        assert_eq!(
            bits,
            match row {
                0 => 0x18,
                6 => 4,
                10 => 2,
                _ => 0,
            }
        );
        write(&mut e, 0x4016, 6);
        write(&mut e, 0x4016, 2);
    }
    assert!(e.set_dip_switch(0x40));
    assert_eq!(read(&mut e, 0x5500), 0x49);
    e.soft_reset();
    assert_eq!(read(&mut e, 0x5500), 0x40);
}

#[test]
fn lh53_debug_reads_follow_the_executable_bank_at_6000() {
    let rom = image(535, 0, 8, 0);
    let mut e = load(&rom);
    for bank in [3, 12] {
        write(&mut e, 0xf000, bank);
        e = restored(&e, &rom);
        assert_eq!(e.bus().peek(0x6000), bank);
        assert_eq!(read(&mut e, 0x6000), bank);
    }
}

#[test]
fn jy_irq_counts_real_a12_edges_and_read_strobes_including_repeated_addresses() {
    for id in [
        35, 90, 209, 211, 281, 282, 295, 358, 386, 387, 388, 394, 397, 421,
    ] {
        let rom = image(id, 0, 16, 32);
        let mut e = load(&rom);
        if id == 394 {
            write(&mut e, 0x5001, 0x10);
        }
        // A down-counter starting at 1 fires on the second edge.
        write(&mut e, 0xC001, 0x81);
        write(&mut e, 0xC004, 1);
        write(&mut e, 0xC005, 0);
        write(&mut e, 0xC003, 0);
        for _ in 0..3410 {
            e.bus_mut().tick_ppu();
        }
        assert!(!e.cart().irq_line(), "mapper {id} during blanking");
        let addr = |e: &mut Emulator, a| e.cart_mut().ppu_clock(a, &Default::default());
        addr(&mut e, 0x0000);
        addr(&mut e, 0x1000);
        e = restored(&e, &rom);
        addr(&mut e, 0x1FFF);
        addr(&mut e, 0x2000);
        assert!(!e.cart().irq_line(), "mapper {id} after one edge");
        addr(&mut e, 0x1000);
        assert!(e.cart().irq_line(), "mapper {id} after two edges");

        write(&mut e, 0xC002, 0);
        write(&mut e, 0xC001, 0x46);
        write(&mut e, 0xC004, 6);
        write(&mut e, 0xC005, 255);
        write(&mut e, 0xC003, 0);
        for a in [0, 1, 2, 3, 4, 5] {
            addr(&mut e, a);
        }
        set_chr(&mut e, 5, 8);
        chr(&mut e, 5);
        e = restored(&e, &rom);
        assert!(!e.cart().irq_line(), "mapper {id} after one /RD");
        chr(&mut e, 5);
        assert!(e.cart().irq_line(), "mapper {id} repeated /RD");
        e.soft_reset();
        assert!(!e.cart().irq_line(), "mapper {id} stale IRQ");
    }
}

#[test]
fn jy_ciram_read_clocks_irq_but_peek_and_address_set_do_not() {
    for id in [90, 209, 358] {
        let mut e = load(&image(id, 0, 16, 32));
        if id == 209 {
            write(&mut e, 0xd001, 8);
        }
        write(&mut e, 0xc001, 0x46);
        write(&mut e, 0xc004, 7);
        write(&mut e, 0xc005, 255);
        write(&mut e, 0xc003, 0);
        write(&mut e, 0x2006, 0x20);
        write(&mut e, 0x2006, 0);
        e.bus_mut().ppu.commit_pending_v();
        e.bus().peek_nametable(0x2000);
        assert!(!e.cart().irq_line());
        read(&mut e, 0x2007);
        assert!(e.cart().irq_line(), "mapper {id}");
    }
}

#[test]
fn rinco_629_power_clears_the_outer_bank_after_an_odd_number_of_resets() {
    let rom = image(629, 0, 32, 32);
    let mut e = load(&rom);
    write(&mut e, 0xa001, 0x80);
    write(&mut e, 0x6000, 0x30);
    e.soft_reset();
    let mut other = restored(&e, &rom);
    for m in [&mut e, &mut other] {
        assert_eq!((read(m, 0x8000), chr(m, 0)), (28, 128));
        m.reset();
        assert_eq!((read(m, 0x8000), chr(m, 0)), (0, 0));
        m.soft_reset();
        assert_eq!(read(m, 0x8000), 16);
    }
}

#[test]
fn old_bs400_dumps_invert_only_the_reversed_outer_line() {
    for (id, crc, size) in [
        (422, 0x5789_017D, 64),
        (534, 0x871C_FD16, 128),
        (534, 0xB272_4618, 256),
        (534, 0x42A9_219D, 256),
    ] {
        let mut rom = image(id, 0, size, 128);
        rom[9] = (size >> 8) as u8;
        let start = 16 + if id == 422 { size * 16384 } else { 0 };
        let half = if id == 422 { 512 * 1024 } else { size * 8192 };
        rom[start] = 0x52;
        rom[start + half] = 0x9e;
        for tag in [crc, 0] {
            let mut e = board_with_crc(&rom, tag);
            let mut other = board_with_crc(&rom, tag);
            other.load_state(&e.save_state().unwrap()).unwrap();
            for m in [&mut e, &mut other] {
                let mapped = |m: &mut Emulator| {
                    if id == 422 {
                        chr(m, 0)
                    } else {
                        read(m, 0x8000)
                    }
                };
                let inverted = tag != 0;
                let initial_high = id == 422 || size == 256;
                assert_eq!(mapped(m), if initial_high ^ inverted { 0x9e } else { 0x52 });
                write(m, 0x6000, if size == 128 { 0x10 } else { 0x20 });
                assert_eq!(mapped(m), if initial_high ^ inverted { 0x52 } else { 0x9e });
                let raw = if id == 422 {
                    &m.cart().data.chr
                } else {
                    &m.cart().data.prg
                };
                assert_eq!((raw[0], raw[half]), (0x52, 0x9e));
            }
        }
    }
}

#[test]
fn waixing_fixed_and_switchable_chr_ram_preserve_readback_across_80_and_82() {
    let rom = image(195, 0, 32, 32);
    for crc in [0x396A_5F92, 0x9277_7B79, 0x6595_D2D1, 0xDAEA_DE5B] {
        let mut e = board_with_crc(&rom, crc);
        let fixed = crc != 0xDAEA_DE5B;
        let select = |e: &mut Emulator, bank| {
            write(e, 0x8000, 0);
            write(e, 0x8001, bank);
            set_chr(e, 0, 0);
            write(e, 0x8001, 0);
        };
        set_chr(&mut e, 0x20, 0x07);
        select(&mut e, 0x80);
        set_chr(&mut e, 0x20, 0x39);
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        for m in [&mut e, &mut other] {
            assert_eq!(chr(m, 0x20), if fixed { 0x39 } else { 0 });
            select(m, 0x82);
            assert_eq!(chr(m, 0x20), if fixed { 0x39 } else { 7 });
        }
    }
}

#[test]
fn jy_low_prg_window_ignores_outer_bits_above_the_rom_size() {
    for id in [281, 282, 295, 358, 397, 421] {
        let rom = image(id, 0, 32, 16);
        let mut e = load(&rom);
        write(&mut e, 0x8003, 0x0B);
        write(&mut e, 0xD003, 0x30);
        for (mode, expected) in [(0x86, 11), (0x85, 23), (0x84, 47)] {
            write(&mut e, 0xD000, mode);
            let mut copy = restored(&e, &rom);
            for m in [&mut e, &mut copy] {
                let page = read(m, 0x6000);
                assert_eq!(page, read(m, 0xE000), "mapper {id} mode {mode}");
                let mask = if id == 295 { 15 } else { 31 };
                assert_eq!(page, expected & mask);
            }
        }
    }
}

#[test]
fn legacy_dump_signatures_recover_the_low_mapper_and_original_tv_mode() {
    for signature in [
        b"DiskDude!",
        b"demiforce",
        b"DisNi0330",
        b"\xFF\xFF\xFFNi0330",
        b"\x02\x03\x0FNi0330",
    ] {
        let mut rom = image(4, 0, 16, 16);
        rom[6] |= 3;
        rom[7..16].copy_from_slice(signature);
        let mut e = load(&rom);
        assert_eq!(e.cart().data.mapper_number, 4);
        assert!(!e.cart().data.nes2);
        assert_eq!(e.cart().data.console_type, 0);
        assert_eq!(e.cart().data.tv_system, 0);
        assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
        write(&mut e, 0x8000, 6);
        write(&mut e, 0x8001, 12);
        let mut e = restored(&e, &rom);
        assert_eq!(read(&mut e, 0x8000), 12);
        assert_eq!(read(&mut e, 0xE000), 31);
    }

    let mut rom = image(68, 0, 16, 16);
    rom[7] = 0x40;
    rom[9] = 1;
    let e = load(&rom);
    assert_eq!(e.cart().data.mapper_number, 68);
    assert_eq!(e.cart().data.tv_system, 1);
}

#[test]
fn expanded_ines_mmc3_games_boot_and_execute_code_above_the_old_prg_limit() {
    for (mapper, prg, chr) in [
        (74, 33, 32),
        (74, 64, 32),
        (165, 64, 17),
        (195, 64, 0),
        (191, 10, 16),
    ] {
        let mut rom = image(mapper, 0, prg, chr);
        rom[7] &= !8;
        let end = 16 + prg * 16384;
        let bank = if mapper == 191 { 16 } else { 64 };
        let code = [
            0xA9, 6, 0x8D, 0, 0x80, // select R6
            0xA9, bank, 0x8D, 1, 0x80, // select an upper bank
            0xAD, 0, 0x80, 0x85, 0, // copy its marker to zero page
        ];
        rom[end - 4..end - 2].copy_from_slice(&0xE100u16.to_le_bytes());
        rom[end - 0x1F00..][..code.len()].copy_from_slice(&code);
        let mut e = load(&rom);
        assert_eq!(e.cpu().pc, 0xE100, "mapper {mapper}, {prg} banks");
        for _ in 0..4 {
            e.step_cpu();
        }
        let mut e = restored(&e, &rom);
        e.step_cpu();
        e.step_cpu();
        assert_eq!(read(&mut e, 0), bank);
        write(&mut e, 0x8000, 0x47);
        write(&mut e, 0x8001, bank + 1);
        assert_eq!(read(&mut e, 0x8000), (prg * 2 - 2) as u8);
        assert_eq!(read(&mut e, 0xA000), bank + 1);
        assert_eq!(read(&mut e, 0xC000), bank);
        assert_eq!(read(&mut e, 0xE000), (prg * 2 - 1) as u8);
        e.soft_reset();
        assert_eq!(e.cpu().pc, 0xE100);
        e.reset();
        assert_eq!(e.cpu().pc, 0xE100);
    }
}

#[test]
fn rockman5_bilingual_uses_direct_prg_only_in_mmc3_mode() {
    for (nes2, crc, last) in [
        (false, 0x81EB_D060, 63),
        (true, 0x81EB_D060, 31),
        (false, 0, 31),
    ] {
        let mut rom = image(115, 0, 32, 64);
        if !nes2 {
            rom[7] &= !8;
        }
        let start = || board_with_crc(&rom, crc);
        let mut e = start();
        assert_eq!(read(&mut e, 0xE000), last);
        write(&mut e, 0x8000, 6);
        write(&mut e, 0x8001, 34);
        write(&mut e, 0x6000, 0x83);
        assert_eq!(read(&mut e, 0x8000), 6);
        assert_eq!(read(&mut e, 0xE000), 7);
        let mut other = start();
        other.load_state(&e.save_state().unwrap()).unwrap();
        write(&mut other, 0x6000, 0);
        assert_eq!(read(&mut other, 0x8000), 34 & last);
        assert_eq!(read(&mut other, 0xE000), last);
    }
}

#[test]
fn tenchi_reset_vectors_alone_do_not_change_the_board() {
    for prg in [40, 64] {
        let mut rom = image(4, 0, prg, 0);
        rom[6] = 0x43;
        let end = rom.len();
        rom[end - 4..].copy_from_slice(&[0xD8, 0xFF, 0xD6, 0xF0]);
        for flag in [0, 8] {
            rom[7] = flag;
            let e = load(&rom);
            assert_eq!(e.cart().data.mapper_number, 4);
            assert_eq!(e.cart().data.nes2, flag == 8);
        }
    }
}

#[test]
fn stock_mmc3_a001_gates_ram_and_tfrom_ignores_mirror_writes() {
    for sub in [0, 2, 3, 4, 6] {
        let rom = build(Spec {
            mapper: 4,
            submapper: sub,
            prg_banks16k: 16,
            chr_banks8k: 8,
            prg_ram_byte10: 7,
            vertical: true,
            ..Spec::default()
        });
        let mut e = load(&rom);
        write(&mut e, 0x6123, 0x49);
        write(&mut e, 0xbfff, 0xc0);
        write(&mut e, 0x6123, 0x19);
        assert_eq!(read(&mut e, 0x6123), if sub == 6 { 0x19 } else { 0x49 });
        write(&mut e, 0xa001, 0);
        write(&mut e, 0x6123, 0x22);
        write(&mut e, 0xa000, 1);
        let mut e = restored(&e, &rom);
        assert_eq!(
            e.cart().data.mirroring,
            if sub == 2 {
                Mirroring::Vertical
            } else {
                Mirroring::Horizontal
            }
        );
        e.bus_mut().dma_drive_bus(0x6C);
        assert_eq!(read(&mut e, 0x6123), if sub == 6 { 0x22 } else { 0x6C });
        write(&mut e, 0xa001, 0x80);
        assert_eq!(read(&mut e, 0x6123), if sub == 6 { 0x22 } else { 0x49 });
        e.reset();
        assert_eq!(read(&mut e, 0x6123), 0);
        assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
    }
}

#[test]
fn mc_acc_reloads_on_first_falling_edge_and_restores_divider_mid_pulse() {
    let rom = image(4, 3, 16, 8);
    let mut e = load(&rom);
    write(&mut e, 0xc000, 1);
    write(&mut e, 0xc001, 0);
    write(&mut e, 0xe001, 0);
    let clock = |m: &mut Emulator, addr| m.cart_mut().ppu_clock(addr, &Default::default());
    for _ in 0..4 {
        clock(&mut e, 0x1000);
        clock(&mut e, 0);
    }
    clock(&mut e, 0x1000);
    let mut other = restored(&e, &rom);
    for m in [&mut e, &mut other] {
        for _ in 4..8 {
            clock(m, 0);
            clock(m, 0x1000);
            clock(m, 0x1001);
        }
        assert!(!m.cart().irq_line());
        clock(m, 0);
        assert!(m.cart().irq_line());
        write(m, 0xe000, 0);
        write(m, 0xc000, 0);
        write(m, 0xdfff, 0);
        write(m, 0xe001, 1);
        clock(m, 0x1000);
        assert!(!m.cart().irq_line());
        clock(m, 0x2000);
        assert!(m.cart().irq_line());
        m.soft_reset();
        assert!(!m.cart().irq_line());
    }
}

#[test]
fn multicart_extra_irq_clock_tracks_the_visible_game_and_board_mode() {
    use yukines_core::mappers::PpuBusCtx;

    fn irq_sequence(e: &mut Emulator) -> [bool; 3] {
        for (addr, value) in [(0xE000, 0), (0xC000, 2), (0xC001, 0), (0xE001, 0)] {
            write(e, addr, value);
        }
        [237, 238, 239].map(|scanline| {
            let ctx = PpuBusCtx {
                scanline,
                dot: 260,
                render_enabled: true,
                ..Default::default()
            };
            e.cart_mut().ppu_clock(0, &ctx);
            e.cart().irq_line()
        })
    }

    let normal = [false, false, true];
    let extra = [false, true, true];
    for mapper in [505, 572, 620] {
        let mut rom = image(mapper, 0, 32, 32);
        for page in rom[16..16 + 512 * 1024].chunks_exact_mut(8192) {
            page[0x1885..0x1889].copy_from_slice(&[0xA2, 0x08, 0xCA, 0xD0]);
            page[0x1894..0x1898].copy_from_slice(&[0x20, 0xA7, 0xFA, 0xAD]);
        }
        if mapper == 572 {
            // The second game's fixed page differs in just the final byte.
            rom[16 + 0x7F897] ^= 1;
        }
        let mut e = load(&rom);
        let initial = if mapper == 572 { extra } else { normal };
        assert_eq!(irq_sequence(&mut e), initial, "power up {mapper}");

        // 505 enters MMC3 mode, 572 selects the other game, and 620 never
        // enables the extra clock even when the same code is visible.
        write(&mut e, 0x6001, 0);
        let switched = if mapper == 505 { extra } else { normal };
        let mut copy = restored(&e, &rom);
        for machine in [&mut e, &mut copy] {
            assert_eq!(irq_sequence(machine), switched, "switched {mapper}");
            write(machine, 0x6000, 0);
            assert_eq!(irq_sequence(machine), initial, "returned {mapper}");
            write(machine, 0x6001, 0);
            machine.soft_reset();
            assert_eq!(irq_sequence(machine), initial, "reset {mapper}");
        }
    }
}

#[test]
fn mmc3_zero_latch_retriggers_on_sharp_but_not_nec() {
    for (sub, retriggers) in [(0, true), (4, false)] {
        let rom = image(4, sub, 16, 8);
        let mut e = load(&rom);
        write(&mut e, 0xc000, 0);
        write(&mut e, 0xc001, 0);
        write(&mut e, 0xe001, 1);
        e.cart_mut().ppu_clock(0x1000, &Default::default());
        assert!(e.cart().irq_line());
        write(&mut e, 0xe000, 0);
        write(&mut e, 0xe001, 0);
        let mut other = restored(&e, &rom);
        for m in [&mut e, &mut other] {
            for _ in 0..18 {
                m.cart_mut().ppu_clock(0x2000, &Default::default());
            }
            m.cart_mut().ppu_clock(0x1000, &Default::default());
            assert_eq!(m.cart().irq_line(), retriggers);
        }
    }
}

#[test]
fn expansion_peeks_do_not_advance_namco_audio_or_acknowledge_mmc5_irq() {
    let rom = image(19, 0, 16, 16);
    let mut namco = load(&rom);
    write(&mut namco, 0xf800, 0x87);
    write(&mut namco, 0x4800, 0x52);
    write(&mut namco, 0x4800, 0x8a);
    write(&mut namco, 0xf800, 0x87);
    for _ in 0..2 {
        assert_eq!(namco.bus().peek(0x4800), 0x52);
    }
    let mut namco = restored(&namco, &rom);
    assert_eq!(read(&mut namco, 0x4800), 0x52);
    assert_eq!(namco.bus().peek(0x4800), 0x8a);
    assert_eq!(read(&mut namco, 0x4800), 0x8a);

    let rom = image(5, 0, 16, 16);
    let mut mmc5 = load(&rom);
    write(&mut mmc5, 0x5203, 1);
    write(&mut mmc5, 0x5204, 0x80);
    for _ in 0..2 {
        for addr in [0x2000, 0x2000, 0x2000, 0x23c0] {
            mmc5.cart_mut().read_nt(addr, &Default::default());
        }
    }
    for _ in 0..2 {
        assert_eq!(mmc5.bus().peek(0x5204), 0xc0);
        assert!(mmc5.cart().irq_line());
    }
    let mut mmc5 = restored(&mmc5, &rom);
    assert_eq!(read(&mut mmc5, 0x5204), 0xc0);
    assert!(!mmc5.cart().irq_line());
    assert_eq!(mmc5.bus().peek(0x5204), 0x40);
}

#[test]
fn venus_split_chr_blocks_survive_bank_switches_replay_and_power() {
    const BLOCK: usize = 32 * 1024;
    let mut rom = with_trainer(image(562, 1, 16, 12), &[0, 0, 0, 0x60]);
    let banks = &mut rom[16 + 512..];
    for (i, v) in [0, 0x32, 0, 0x34, 0x31, 0, 0x33].into_iter().enumerate() {
        banks[(4 + i) * BLOCK..(5 + i) * BLOCK].fill(v);
    }
    let mut e = load(&rom);
    for _ in 0..2 {
        write(&mut e, 0x4411, 0xc3);
        for (n, page) in [0, 0x24, 0x40, 0x78].into_iter().enumerate() {
            write(&mut e, 0x4400 + n as u16, page);
        }
        e = restored(&e, &rom);
        for n in 0..4 {
            assert_eq!(chr(&mut e, n * 1024), 0x31 + n as u8);
        }
        e.reset();
    }
    // A linear 96 KiB image of identical geometry must stay intact.
    rom[16 + 512 + 9 * BLOCK..16 + 512 + 10 * BLOCK].fill(0x35);
    let mut linear = load(&rom);
    write(&mut linear, 0x4411, 0xc3);
    write(&mut linear, 0x4400, 0x24);
    assert_eq!(chr(&mut linear, 0), 0x35);
    assert_eq!(linear.cart().data.chr.len(), 3 * BLOCK);
}

#[test]
fn fk23_yh_fixed_ram_remains_live_while_standard_fk23_can_disable_it() {
    let rom = image(176, 0, 32, 64);
    for crc in [
        0x5d06_1e04,
        0xd2a4_a9c6,
        0x3597_4f2c,
        0x0f05_c0e6,
        0x80f1_e11e,
        0x5b17_fb27,
        0x0881_169e,
        0x05e4_3745,
        0x31ca_def3,
        0,
    ] {
        let mut e = board_with_crc(&rom, crc);
        write(&mut e, 0x7955, 0x71);
        write(&mut e, 0xa001, 0);
        write(&mut e, 0x7955, 0);
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        if crc != 0 {
            assert_eq!(read(&mut other, 0x7955), 0);
        }
        write(&mut other, 0xa001, 0x80);
        assert_eq!(read(&mut other, 0x7955), if crc == 0 { 0x71 } else { 0 });
    }
}

#[test]
fn fk23_irq_requires_ppu_pulses_and_saves_the_filter_phase() {
    fn ticks(e: &mut Emulator, n: u8) {
        let c = e.cart_mut();
        for _ in 0..n {
            c.mapper.cpu_tick(&mut c.data, &Default::default());
        }
    }
    fn pulse(e: &mut Emulator) {
        e.cart_mut().ppu_clock(0x1000, &Default::default());
        e.cart_mut().ppu_clock(0x0000, &Default::default());
    }
    let rom = image(176, 1, 32, 64);
    let mut e = load(&rom);
    write(&mut e, 0xc000, 1);
    write(&mut e, 0xc001, 0);
    write(&mut e, 0xe001, 0);
    for _ in 0..16 {
        ticks(&mut e, 255);
    }
    assert!(!e.cart().irq_line());
    pulse(&mut e);
    ticks(&mut e, 4);
    let mut e = restored(&e, &rom);
    pulse(&mut e);
    assert!(!e.cart().irq_line());
    ticks(&mut e, 5);
    pulse(&mut e);
    assert!(e.cart().irq_line());
    write(&mut e, 0xe000, 0);
    assert!(!e.cart().irq_line());
}

#[test]
fn vrc6_b003_selects_ram_pattern_pairs_and_individual_nametable_pages() {
    for mapper in [24, 26] {
        let mut rom = image(mapper, 0, 16, 32);
        rom[10] = 7; // 8 KiB of PRG RAM
        let mut e = load(&rom);
        let (e1, e2) = if mapper == 24 {
            (0xe001, 0xe002)
        } else {
            (0xe002, 0xe001)
        };
        write(&mut e, 0xb003, 0xa0);
        write(&mut e, 0x6123, 0x53);
        write(&mut e, 0xb003, 0x20);
        write(&mut e, 0x6123, 0x4a);
        write(&mut e, 0x00, 0x72);
        assert_eq!(read(&mut e, 0x6123), 0x72);
        write(&mut e, 0xb003, 0xa0);
        assert_eq!(read(&mut e, 0x6123), 0x53);

        // Seed the actual CIRAM so switching to CHR and back cannot erase it.
        for (addr, val) in [(0x2015, 0x54), (0x2415, 0x21)] {
            let b = e.bus_mut();
            b.ppu.poke_nametable(&mut b.cart, None, addr, val);
        }
        for (addr, val) in [(0xe000, 9), (e1, 11), (e2, 12), (0xe003, 15)] {
            write(&mut e, addr, val);
        }
        write(&mut e, 0xb003, 0x01);
        for (i, v) in [0x21, 0x21, 0x54, 0x21].into_iter().enumerate() {
            assert_eq!(e.bus().peek_nametable(0x2015 + i as u16 * 1024), v);
        }
        write(&mut e, 0xb003, 0x11);
        let mut e = restored(&e, &rom);
        for (i, v) in [9, 11, 12, 15].into_iter().enumerate() {
            let addr = 0x2000 + i as u16 * 1024;
            assert_eq!(e.bus().peek_nametable(addr), v);
            let b = e.bus_mut();
            b.ppu.poke_nametable(&mut b.cart, None, addr, 0xff);
            assert_eq!(b.peek_nametable(addr), v);
        }
        write(&mut e, 0xb003, 0x22);
        for (i, page) in [0, 1, 2, 3, 8, 9, 10, 11].into_iter().enumerate() {
            assert_eq!(chr(&mut e, i as u16 * 1024), page);
        }
        write(&mut e, 0xb003, 0x20);
        assert_eq!(e.bus().peek_nametable(0x2815), 0x54);
        assert_eq!(e.bus().peek_nametable(0x2c15), 0x21);
    }
}

#[test]
fn vrc6_banked_ram_and_large_chr_wiring_survive_state_restore() {
    let rom = image(24, 0, 16, 0);
    let mut e = load(&rom);
    write(&mut e, 0xd000, 5);
    set_chr(&mut e, 0x0004, 0x51);
    assert_eq!(chr(&mut e, 0x1404), 0x51);
    write(&mut e, 0xd000, 3);
    let mut e = restored(&e, &rom);
    assert_eq!(chr(&mut e, 0x0004), 0);
    assert_eq!(chr(&mut e, 0x1404), 0x51);

    let mut rom = image(26, 0, 16, 64);
    for (i, page) in rom[16 + 16 * 16384..].chunks_exact_mut(1024).enumerate() {
        page[1] = (i >> 8) as u8;
    }
    let mut e = load(&rom);
    write(&mut e, 0xb003, 1);
    write(&mut e, 0xd000, 0x82);
    let mut e = restored(&e, &rom);
    assert_eq!(
        [chr(&mut e, 0), chr(&mut e, 1), chr(&mut e, 0x400)],
        [4, 1, 5]
    );
}

#[test]
fn unrom512_selects_legacy_hv_single_screen_and_shared_four_screen_ram() {
    for sub in [1, 3, 4] {
        let rom = image(30, sub, 32, 0);
        let mut e = load(&rom);
        write(&mut e, 0x8000, 0x85);
        let expected = if sub == 4 { 0 } else { 10 };
        assert_eq!(read(&mut e, 0x8000), expected);
        write(&mut e, 0xc000, 0xe5);
        e.soft_reset();
        e = restored(&e, &rom);
        assert_eq!(read(&mut e, 0x8000), 10);
        assert_eq!(
            e.cart().data.mirroring,
            if sub == 4 {
                Mirroring::Horizontal
            } else {
                Mirroring::Vertical
            }
        );
        e.reset();
        assert_eq!(read(&mut e, 0x8000), 0);
        assert_eq!(e.cart().data.mirroring, Mirroring::Horizontal);
    }

    for flag in [0, 1, 8, 9] {
        let mut rom = image(30, 0, 32, 0);
        rom[6] |= flag | 2;
        rom[11] = 9;
        let mut e = load(&rom);
        write(&mut e, 0xc000, 0x80);
        assert_eq!(
            e.cart().data.mirroring,
            match flag {
                0 => Mirroring::Horizontal,
                1 => Mirroring::Vertical,
                8 => Mirroring::SingleHigh,
                _ => Mirroring::FourScreen,
            }
        );
        assert_eq!(e.cart().mapper.handles_nametables(), flag == 9);
        if flag != 9 {
            continue;
        }
        for page in 0..8 {
            let bus = e.bus_mut();
            bus.ppu
                .poke_nametable(&mut bus.cart, None, 0x2031 + page * 1024, 0x40 + page as u8);
        }
        assert_eq!(chr(&mut e, 0x31), 0);
        write(&mut e, 0xc000, 0x60);
        e = restored(&e, &rom);
        for page in 0..8 {
            let offset = 0x31 + page * 1024;
            assert_eq!(chr(&mut e, offset), 0x40 + page as u8);
            set_chr(&mut e, offset, 0x50 + page as u8);
            assert_eq!(e.bus().peek_nametable(0x2000 + offset), 0x50 + page as u8);
        }
        e.reset();
        assert_eq!(e.bus().peek_nametable(0x3031), 0);
    }
}

#[test]
fn ines_unrom512_defaults_to_32k_and_imports_the_legacy_single_page() {
    use yukines_core::{StateReader, StateWriter};
    let mut rom = image(30, 0, 32, 0);
    rom[7] &= !8;
    rom[16 + 31 * 16384..].fill(0xff);
    let mut e = load(&rom);
    for bank in 0..4 {
        write(&mut e, 0xc100, bank << 5);
        set_chr(&mut e, 0x301, 11 + bank);
    }
    e = restored(&e, &rom);
    let mut state = StateWriter::new();
    e.cart().save_state(&mut state);
    let state = state.into_bytes();
    for bank in 0..4 {
        write(&mut e, 0xc100, bank << 5);
        assert_eq!(chr(&mut e, 0x301), 11 + bank);
    }
    let n = e.cart().data.wram.len() + 8192 + 7;
    let mut old = StateReader::new(&state[..n]);
    e.cart_mut().load_state(&mut old, 13).unwrap();
    assert!(old.is_empty());
    assert_eq!(chr(&mut e, 0x301), 0);
    write(&mut e, 0xc100, 0);
    assert_eq!(chr(&mut e, 0x301), 11);
}

#[test]
fn coolboy_reordered_pages_match_all_banks_of_the_linear_release() {
    for (crc, linear, input) in [
        (0x9259_26BC, 0x5F03_249F, 1),
        (0xB0B1_3DBD, 0x7C31_61F0, 1),
        (0xF834_F634, 0xFA4F_A29E, 0x28),
    ] {
        let mut rom = image(178, 0, 64, 0);
        rom[15] = input;
        let mut reordered = rom.clone();
        // The dump stores four groups of eight pages. The board alternates
        // between the groups before moving to their next page.
        for group in 0..4 {
            for page in 0..8 {
                let src = 16 + (page * 4 + group) * 32768;
                let dst = 16 + (group * 8 + page) * 32768;
                reordered[dst..dst + 32768].copy_from_slice(&rom[src..src + 32768]);
            }
        }
        let mut e = board_with_crc(&reordered, crc);
        let mut reference = board_with_crc(&rom, linear);
        for mode in [1, 3, 5, 7] {
            for bank in 0..64 {
                for m in [&mut e, &mut reference] {
                    write(m, 0x4800, mode);
                    write(m, 0x4802, bank >> 3);
                    write(m, 0x4801, bank & 7);
                }
                for addr in [0x8000, 0xA000, 0xC000, 0xE000] {
                    assert_eq!(read(&mut e, addr), read(&mut reference, addr));
                }
            }
        }
        write(&mut e, 0x4800, 1);
        write(&mut e, 0x4802, 0);
        write(&mut e, 0x4801, 6);
        let mut other = board_with_crc(&reordered, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        assert_eq!(read(&mut other, 0x8000), 12);
        assert_eq!(read(&mut other, 0xC000), 14);
    }
}

#[test]
fn fk23_pattern_upload_survives_game_selection_but_requires_a_ram_chip() {
    use yukines_tests::nes2_spec::{parse_json, synthesize_unif};

    let mut rom = image(176, 0, 32, 32);
    let mut plain = load(&rom);
    write(&mut plain, 0x5FF0, 0x20);
    set_chr(&mut plain, 0x800, 0xDA);
    assert_eq!(chr(&mut plain, 0x800), 2);
    rom[11] = 7;
    let super24 = r#"{"board":"BMC-Super24in1SC03","prg_kb":512,"chr_kb":256}"#;
    let rockman = r#"{"board":"BMC-FK23C","prg_kb":2048,"chr_kb":512}"#;
    for image in [
        rom,
        synthesize_unif(&parse_json(super24).unwrap()).unwrap(),
        synthesize_unif(&parse_json(rockman).unwrap()).unwrap(),
    ] {
        let mut e = load(&image);
        if e.cart().data.from_unif && e.cart().data.prg_ram_size == 0 {
            write(&mut e, 0x6000, 0x45);
            assert_eq!(read(&mut e, 0x6000), 0xFF);
        }
        write(&mut e, 0x5FF0, 0x20);
        for page in 0..8 {
            set_chr(&mut e, page * 1024, 0xA0 + page as u8);
        }
        write(&mut e, 0x5FF0, 0x24);
        write(&mut e, 0x5FF1, 0x10);
        write(&mut e, 0x5FF2, 0x80);
        let mut e = restored(&e, &image);
        for page in 0..8 {
            assert_eq!(chr(&mut e, page * 1024), 0xA0 + page as u8);
        }
        write(&mut e, 0x5FF0, 0x60);
        set_chr(&mut e, 0x800, 0xDA);
        assert_eq!(chr(&mut e, 0x800), 2);
        e.soft_reset();
        assert_eq!(chr(&mut e, 0x800), 2);
        write(&mut e, 0x5FF0, 0x23);
        assert_eq!(chr(&mut e, 0x800), 0xA2);
        e.reset();
        write(&mut e, 0x5FF0, 0x20);
        assert_eq!(chr(&mut e, 0x800), 0);
    }
}

#[test]
fn fs005_pattern_uploads_survive_font_and_background_bank_switches() {
    let mut rom = image(176, 2, 32, 32);
    rom[6] |= 2;
    rom[10] = 0x90;
    rom[11] = 7;
    let mut e = load(&rom);
    write(&mut e, 0xA001, 0xA5);
    for bank in 0..8 {
        let addr = bank * 1024;
        set_chr(&mut e, addr, 0x40 + bank as u8);
    }
    write(&mut e, 0x8000, 1);
    write(&mut e, 0x8001, 8);
    set_chr(&mut e, 0x800, 0xBA);
    assert_eq!(chr(&mut e, 0x800), 8);
    let mut e = restored(&e, &rom);
    write(&mut e, 0x8001, 2);
    write(&mut e, 0xA001, 0xA1);
    for bank in 0..8 {
        assert_eq!(chr(&mut e, bank * 1024), bank as u8);
    }
    e.soft_reset();
    write(&mut e, 0xA001, 0xEC);
    for bank in 0..8 {
        assert_eq!(chr(&mut e, bank * 1024), 0x40 + bank as u8);
    }
    e.reset();
    write(&mut e, 0xA001, 0xEC);
    assert_eq!(chr(&mut e, 0x800), 0);
    write(&mut e, 0xA001, 0x80);
    assert_eq!(chr(&mut e, 0x800), 2);
}

#[test]
fn fs005_banked_battery_ram_identifies_old_headers_without_a_submapper() {
    // Double Moon and Gekitou use different PRG sizes but the same $A001 wiring.
    for (sub, prg, chr, ram, banked) in [
        (0, 64, 0, 0x90, true),
        (0, 32, 0, 0x90, true),
        (0, 64, 0, 0x70, false),
        (0, 64, 32, 0x90, false),
        (1, 64, 0, 0x90, false),
        (2, 64, 0, 0x90, true),
    ] {
        let mut rom = image(176, sub, prg, chr);
        rom[6] |= 2;
        rom[10] = ram;
        let mut e = load(&rom);
        assert_eq!(e.cart().data.submapper, sub);
        write(&mut e, 0xA001, 0xE4);
        write(&mut e, 0x6431, 0x47);
        write(&mut e, 0xA001, 0xE6);
        write(&mut e, 0x6431, 0x9C);
        let mut other = restored(&e, &rom);
        for m in [&mut e, &mut other] {
            assert_eq!(read(m, 0x6431), 0x9C);
            write(m, 0xA001, 0xE4);
            assert_eq!(read(m, 0x6431), if banked { 0x47 } else { 0x9C });
            m.soft_reset();
            write(m, 0xA001, 0xE6);
            assert_eq!(read(m, 0x6431), 0x9C);
        }
    }
}

#[test]
fn ice_challenge_retains_its_mmc5_bank_index_in_undeclared_work_ram() {
    let rom = image(5, 0, 16, 32);
    for (crc, ram) in [(0xE6A5_AF64, true), (0xE6A5_AF65, false)] {
        let mut e = board_with_crc(&rom, crc);
        write(&mut e, 0x5102, 2);
        write(&mut e, 0x5103, 1);
        write(&mut e, 0x5113, 0);
        write(&mut e, 0x606B, 0x13);
        let mut other = board_with_crc(&rom, crc);
        other.load_state(&e.save_state().unwrap()).unwrap();
        write(&mut other, 0x5113, 0);
        assert_eq!(read(&mut other, 0x606B) == 0x13, ram);
    }
}

#[test]
fn s18_seeds_frame_ready_gate_on_power_only_and_pcm_only_drives_d6() {
    let rom = image(178, 0, 32, 0);
    let mut e = board_with_crc(&rom, 0x0ebb_ae77);
    assert_eq!(read(&mut e, 0x7fe), 0xff);
    write(&mut e, 0x7fe, 0x41);
    e.soft_reset();
    assert_eq!(read(&mut e, 0x7fe), 0x41);
    write(&mut e, 0x5800, 0x15);
    let state = e.save_state().unwrap();
    let mut other = board_with_crc(&rom, 0x0ebb_ae77);
    other.load_state(&state).unwrap();
    assert_eq!(read(&mut other, 0x7fe), 0x41);
    write(&mut other, 0, 0x72);
    assert_eq!(other.bus().peek(0x5800), 0x32);
    assert_eq!(read(&mut other, 0x5800), 0x32);
    other.reset();
    assert_eq!(read(&mut other, 0x7fe), 0xff);
    write(&mut other, 0, 0x32);
    assert_eq!(read(&mut other, 0x5800), 0x72);
    for (sub, crc) in [(0, 0x0ebb_ae78), (3, 0x0ebb_ae77)] {
        let mut ordinary = board_with_crc(&image(178, sub, 32, 0), crc);
        assert_eq!(read(&mut ordinary, 0x7fe), 0);
    }
}

#[test]
fn unrom512_extended_single_chr_page_uses_d5_and_d6_for_prg() {
    let mut rom = image(30, 0, 128, 0);
    rom[11] = 7;
    rom[16 + 127 * 16384 + 0x137] = 0xff;
    let mut e = load(&rom);
    set_chr(&mut e, 0x123, 0xd4);
    for bank in [1, 33, 65, 97, 127] {
        write(&mut e, 0xc137, bank);
        assert_eq!(read(&mut e, 0x8000), bank * 2);
        assert_eq!(read(&mut e, 0xc000), 254);
        assert_eq!(chr(&mut e, 0x123), 0xd4);
    }
    e = restored(&e, &rom);
    assert_eq!(read(&mut e, 0x8000), 254);
    e.reset();
    assert_eq!(read(&mut e, 0x8000), 0);
}

#[test]
fn mixed_prg_ram_retains_only_the_battery_socket_after_power_and_disk_load() {
    for mapper in [1, 5, 547] {
        let mut rom = image(mapper, 0, 32, 0);
        rom[6] |= 2;
        rom[10] = 0x77;
        let bank = |e: &mut Emulator, volatile: bool| match mapper {
            // SOROM selects the battery-backed chip when CHR0 D3 is high.
            1 => serial(e, 0xa000, u8::from(!volatile) << 3),
            5 => {
                write(e, 0x5102, 2);
                write(e, 0x5103, 1);
                write(e, 0x5113, u8::from(volatile) << 2);
            }
            _ => write(e, 0xd000, u8::from(volatile) << 3),
        };
        let mut e = load(&rom);
        bank(&mut e, false);
        write(&mut e, 0x6123, 0x43);
        let before = e.cart().battery_bytes();
        bank(&mut e, true);
        write(&mut e, 0x6123, 0xa7);
        assert_eq!(
            e.cart().battery_bytes(),
            before,
            "{mapper} saved scratch RAM"
        );
        e = restored(&e, &rom);
        e.soft_reset();
        bank(&mut e, true);
        assert_eq!(read(&mut e, 0x6123), 0xa7, "soft {mapper}");
        bank(&mut e, false);
        assert_eq!(read(&mut e, 0x6123), 0x43);
        e.reset();
        let mut other = load(&rom);
        other.cart_mut().load_battery_bytes(&before).unwrap();
        for cart in [&mut e, &mut other] {
            bank(cart, true);
            assert_eq!(read(cart, 0x6123), 0, "cold {mapper}");
            bank(cart, false);
            assert_eq!(read(cart, 0x6123), 0x43, "save {mapper}");
            cart.cart_mut().load_battery_bytes(&[0x56; 8192]).unwrap();
            assert_eq!(read(cart, 0x6123), 0x56, "raw {mapper}");
        }
    }
}

#[test]
fn mmc5_mirrors_8k_chips_and_open_sockets_in_each_prg_mode() {
    for (ram, banks) in [
        (0, [None; 8]),
        (
            7,
            [Some(0), Some(0), Some(0), Some(0), None, None, None, None],
        ),
        (
            8,
            [
                Some(0),
                Some(0),
                Some(0),
                Some(0),
                Some(1),
                Some(1),
                Some(1),
                Some(1),
            ],
        ),
        (
            9,
            [Some(0), Some(1), Some(2), Some(3), None, None, None, None],
        ),
        (10, std::array::from_fn(|i| Some(i as u8))),
    ] {
        let mut rom = image(5, 0, 16, 8);
        rom[10] = ram;
        let mut e = load(&rom);
        write(&mut e, 0x5102, 2);
        write(&mut e, 0x5103, 1);
        for (index, page) in banks.iter().enumerate() {
            write(&mut e, 0x5113, index as u8);
            write(&mut e, 0x6167, page.map_or(0xed, |n| 0x30 + n));
        }
        e = restored(&e, &rom);
        for (index, page) in banks.iter().enumerate() {
            let expected = page.map_or(0xac, |n| 0x30 + n);
            for (mode, slot, port) in [
                (3, 0x6000, 0x5113),
                (3, 0x8000, 0x5114),
                (2, 0xc000, 0x5116),
                (1, 0x8000 + (index as u16 & 1) * 8192, 0x5115),
            ] {
                write(&mut e, 0x5100, mode);
                write(&mut e, port, index as u8);
                write(&mut e, 0, 0xac);
                assert_eq!(e.bus().peek(slot + 0x167), expected);
                assert_eq!(
                    read(&mut e, slot + 0x167),
                    expected,
                    "RAM {ram} mode {mode} page {index}"
                );
            }
        }
    }
}

#[test]
fn waixing_expansion_ram_is_volatile_and_independent_from_the_raw_save() {
    for mapper in [195, 198, 199] {
        let mut rom = image(mapper, 0, 32, 0);
        rom[6] |= 2;
        rom[10] = 0x76;
        let mut e = load(&rom);
        e.cart_mut().load_battery_bytes(&[0x63; 8192]).unwrap();
        assert_eq!(read(&mut e, 0x6133), 0x63, "{mapper}");
        write(&mut e, 0x6133, 0x54);
        let battery = e.cart().battery_bytes();
        write(&mut e, 0x5133, 0xa9);
        assert_eq!(e.cart().battery_bytes(), battery);
        e = restored(&e, &rom);
        e.soft_reset();
        assert_eq!(read(&mut e, 0x5133), 0xa9);
        e.reset();
        let mut other = load(&rom);
        other.cart_mut().load_battery_bytes(&battery).unwrap();
        for cart in [&mut e, &mut other] {
            assert_eq!(read(cart, 0x6133), 0x54);
            assert_eq!(read(cart, 0x5133), 0);
        }
    }
}

#[test]
fn raw_save_images_reach_mmc6_banked_ram_eeprom_and_flash() {
    let mut rom = image(4, 1, 16, 8);
    rom[6] |= 2;
    rom[10] = 0x40;
    let mut e = load(&rom);
    let mut raw = [0x68; 1024];
    raw[0x22d] = 0xb7;
    e.cart_mut().load_battery_bytes(&raw).unwrap();
    e.reset();
    write(&mut e, 0x8000, 0x20);
    write(&mut e, 0xa001, 0xf0);
    assert_eq!(read(&mut e, 0x702d), 0x68);
    assert_eq!(read(&mut e, 0x762d), 0xb7);

    let mut rom = image(178, 0, 32, 0);
    rom[6] |= 2;
    rom[10] = 0x70;
    let mut e = load(&rom);
    e.cart_mut().load_battery_bytes(&[0xc4; 8192]).unwrap();
    assert_eq!(read(&mut e, 0x60ac), 0xc4);
    let mut rom = image(164, 0, 32, 0);
    rom[6] |= 2;
    rom[10] = 0x35;
    let mut e = load(&rom);
    e.cart_mut().load_battery_bytes(&[0x4b; 512]).unwrap();
    write(&mut e, 0x6084, 0x32);
    e.soft_reset();
    assert_eq!(read(&mut e, 0x6084), 0x32);
    e.reset();
    assert_eq!(read(&mut e, 0x6084), 0);
    assert_eq!(e.cart().mapper.get_battery_blocks()[0], [0x4b; 512]);

    for mapper in [30, 111, 406, 451, 595] {
        let mut rom = image(mapper, 0, 32, 0);
        rom[6] |= 2;
        let mut e = load(&rom);
        let mut flat = vec![0x9d; 512 * 1024];
        flat[0..4].copy_from_slice(b"PRG!");
        e.cart_mut().load_battery_bytes(&flat).unwrap();
        e = restored(&e, &rom);
        e.reset();
        assert_eq!(read(&mut e, 0x8113), 0x9d, "mapper {mapper}");
    }
}

#[test]
fn jy_disabling_low_prg_releases_the_bus_or_exposes_the_wired_ram() {
    for id in [281, 282, 295, 358, 386, 387, 388, 397, 421] {
        for ram in [false, true] {
            let mut rom = image(id, 0, 32, 8);
            rom[10] = if ram { 7 } else { 0 };
            let mut e = load(&rom);
            write(&mut e, 0x6000, 0x52);
            write(&mut e, 0x8003, 3);
            write(&mut e, 0xD000, 0x82);
            write(&mut e, 0, 0x61);
            assert_eq!(read(&mut e, 0x6000), 3, "mapper {id}");
            e = restored(&e, &rom);
            write(&mut e, 0xD000, 2);
            write(&mut e, 0, 0x61);
            let expected = if ram { 0x52 } else { 0x61 };
            for m in [&mut restored(&e, &rom), &mut e] {
                assert_eq!(m.bus().peek(0x6000), expected, "mapper {id}");
                assert_eq!(read(m, 0x6000), expected, "mapper {id}");
                write(m, 0, 0x37);
                assert_eq!(read(m, 0x7fff), if ram { 0 } else { 0x37 });
                m.reset();
                write(m, 0, 0x99);
                assert_eq!(read(m, 0x6000), if ram { 0 } else { 0x99 });
            }
        }
    }
}

#[test]
fn rt01_short_pattern_rom_is_read_only_in_all_four_windows() {
    let mut rom = image(328, 0, 1, 1);
    rom[5] = 11 << 2; // NES 2.0 exponent encoding, 2 KiB.
    rom[9] = 0xF0;
    rom.truncate(16 + 16384 + 2048);
    rom[16 + 16384 + 0x7ff] = 0x69;
    let mut e = load(&rom);
    for addr in [0x07ff, 0x0fff, 0x17ff, 0x1fff] {
        assert_eq!(chr(&mut e, addr), 0x69);
        set_chr(&mut e, addr, 0x13);
        assert_eq!(chr(&mut e, 0x7ff), 0x69);
        e = restored(&e, &rom);
        assert_eq!(chr(&mut e, addr), 0x69);
    }
}

#[test]
fn sachen_command_latch_keeps_only_the_connected_lines() {
    for id in [137, 138, 139, 141] {
        let rom = image(id, 0, 8, 8);
        let mut e = load(&rom);
        write(&mut e, 0x4100, 0xb9);
        let mut copy = restored(&e, &rom);
        assert!(
            e.save_state().unwrap() == copy.save_state().unwrap(),
            "mapper {id}"
        );
        write(&mut e, 0x4101, 3);
        write(&mut copy, 0x4101, 3);
        for a in (0..0x2000).step_by(1024) {
            assert_eq!(chr(&mut e, a), chr(&mut copy, a), "mapper {id}");
        }
    }
}

#[test]
fn nwc_reloading_two_different_chr_outputs_keeps_the_running_timer() {
    let rom = image(105, 0, 16, 0);
    let mut e = load(&rom);
    serial(&mut e, 0x8000, 28);
    serial(&mut e, 0xa000, 16);
    serial(&mut e, 0xc000, 0);
    let before = e.save_state().unwrap();
    for _ in 0..164 {
        let c = e.cart_mut();
        c.mapper.cpu_tick(&mut c.data, &Default::default());
    }
    let running = e.save_state().unwrap();
    assert!(before != running);
    assert!(restored(&e, &rom).save_state().unwrap() == running);
}

fn check_peeks(e: &mut Emulator, addrs: &[u16]) {
    let before = e.save_state().unwrap();
    for &addr in addrs {
        assert_eq!(e.bus().peek(addr), e.bus().peek(addr));
    }
    assert!(before == e.save_state().unwrap());
    for &addr in addrs {
        let expect = e.bus().peek(addr);
        assert_eq!(expect, read(e, addr), "read ${addr:04x}");
    }
}

#[test]
fn vs_protection_peeks_preserve_read_counters_and_toggle_latches() {
    for hardware in [1, 2, 3] {
        let mut rom = image(99, 0, 2, 1);
        rom[7] |= 1;
        rom[13] = hardware << 4;
        let mut e = load(&rom);
        check_peeks(&mut e, &[0x5600, 0x5e00]);
        for _ in 0..2 {
            let addrs = [0x5e01, 0x5567, 0x5678, 0x578f, 0x54ff, 0x5601];
            check_peeks(&mut e, &addrs.repeat(20));
            e = restored(&e, &rom);
        }
    }
}

#[test]
fn onebus_peeks_observe_gpio_and_soc_registers_without_latching() {
    for (kind, id) in [(7, 256), (9, 256), (10, 496)] {
        let rom = yukines_tests::vt_test_rom(kind, id, 0, &[0x4c, 0, 0xe0]);
        let mut e = load(&rom);
        for value in [0, 0x40, 0xc0] {
            write(&mut e, 0x410d, 0x80);
            write(&mut e, 0x410e, 0x5a);
            write(&mut e, 0x411c, value);
            let addrs = [
                0x4035, 0x4100, 0x410e, 0x410f, 0x4119, 0x412c, 0x412d, 0x4140, 0x4142, 0x4143,
                0x414b, 0x4153, 0x415c, 0x418a, 0x41b9, 0x41e1, 0x6000, 0x7fff, 0x8000,
            ];
            check_peeks(&mut e, &addrs);
            e = restored(&e, &rom);
            check_peeks(&mut e, &addrs);
        }
    }
}

#[test]
fn ej006_cpu_irq_and_mirroring_resume_mid_divider() {
    let mut rom = image(91, 1, 16, 8);
    rom[6] &= !1;
    let mut e = load(&rom);
    assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
    write(&mut e, 0x6004, 0);
    assert_eq!(e.cart().data.mirroring, Mirroring::Horizontal);
    write(&mut e, 0x6006, 11);
    write(&mut e, 0x6007, 0);
    write(&mut e, 0x7003, 0);
    for _ in 0..3 {
        e.bus_mut().tick_cart();
    }
    let mut other = restored(&e, &rom);
    for pair in [&mut e, &mut other] {
        assert_eq!(pair.cart().data.mirroring, Mirroring::Horizontal);
        for _ in 0..20 {
            pair.cart_mut().ppu_clock(
                0x1000,
                &yukines_core::mappers::PpuBusCtx {
                    dot: 320,
                    ..Default::default()
                },
            );
        }
        for _ in 0..5 {
            pair.bus_mut().tick_cart();
        }
        assert!(!pair.cart().irq_line());
        pair.bus_mut().tick_cart();
        assert!(pair.cart().irq_line());
        write(pair, 0x7002, 0);
        assert!(!pair.cart().irq_line());
        write(pair, 0x6005, 1);
        assert_eq!(pair.cart().data.mirroring, Mirroring::Vertical);
        write(pair, 0x6004, 1);
        pair.reset();
        assert_eq!(pair.cart().data.mirroring, Mirroring::Vertical);
        assert!(!pair.cart().irq_line());
    }
}

#[test]
fn hk_sf3_prg_inner_registers_and_two_kib_pattern_windows_do_not_overlap() {
    let mut rom = image(91, 0, 64, 0);
    rom[11] = 9;
    let mut e = load(&rom);
    write(&mut e, 0x8008, 0);
    write(&mut e, 0x7001, 0xf5);
    assert_eq!(read(&mut e, 0xa000), 69);
    write(&mut e, 0x6004, 3);
    set_chr(&mut e, 0x0003, 0x29);
    write(&mut e, 0x6000, 1);
    assert_eq!(chr(&mut e, 0x0003), 0);
    write(&mut e, 0x6001, 3);
    e = restored(&e, &rom);
    assert_eq!(chr(&mut e, 0x0803), 0x29);
    assert_eq!(read(&mut e, 0xa000), 69);
}

#[test]
fn pattern_ram_write_enable_does_not_overwrite_a_rom_chip() {
    for (id, addr, v) in [
        (280, 0x8016, 0),
        (289, 0x6000, 3),
        (310, 0xc001, 0),
        (375, 0x8516, 0),
    ] {
        let rom = image(id, 0, 32, 8);
        let mut e = load(&rom);
        write(&mut e, addr, v);
        let b = chr(&mut e, 0);
        set_chr(&mut e, 0, !b);
        assert_eq!(chr(&mut e, 0), b, "mapper {id}");
        assert_eq!(chr(&mut restored(&e, &rom), 0), b, "mapper {id}");
        e.reset();
        assert_eq!(chr(&mut e, 0), chr(&mut load(&rom), 0));
    }
}

#[test]
fn cprom_and_446_volatile_pattern_memory_survives_only_soft_reset() {
    for id in [13, 446] {
        let rom = image(id, 0, 32, 8);
        let mut e = load(&rom);
        let start = chr(&mut e, 0x21);
        set_chr(&mut e, 0x21, !start);
        e.soft_reset();
        assert_eq!(chr(&mut e, 0x21), !start, "mapper {id}");
        e = restored(&e, &rom);
        assert_eq!(chr(&mut e, 0x21), !start, "mapper {id}");
        e.reset();
        assert_eq!(chr(&mut e, 0x21), start, "mapper {id}");
    }
}

#[test]
fn t227_protection_gate_does_not_replace_prg_address_bits() {
    let mut rom = image(568, 1, 32, 8);
    for page in rom[16..].chunks_exact_mut(8192) {
        page[3] = 0x5a;
    }
    let mut e = load(&rom);
    for powered in [true, false] {
        write(&mut e, 0xa001, 0x80);
        write(&mut e, 0x6040, 0);
        e = restored(&e, &rom);
        write(&mut e, 0, 0x73);
        let expected = if powered { 0x5a } else { 0x73 };
        assert_eq!(e.bus().peek(0xc003), expected);
        assert_eq!(read(&mut e, 0xc003), expected);
        e.soft_reset();
    }
}

#[test]
fn unassigned_468_power_on_retains_the_header_mirror_on_load() {
    let mut rom = image(468, 6, 32, 8);
    rom[6] |= 1;
    let mut e = load(&rom);
    for _ in 0..2 {
        e = restored(&e, &rom);
        assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
        e.reset();
    }
}

#[test]
fn copier_reset_releases_only_the_installed_transfer_guard() {
    let guards: &[(&[u8], u8)] = &[
        (&[0x40, 0x2c, 0xb8, 0x71, 0x30, 0xfa], 0),
        (&[0x40, 0x2c, 0xb8, 0x71, 0x30, 0xfa], 0x7f),
        (&[0x28, 0x40, 0x08, 0x2c, 0xb8, 0x71, 0x30, 0xf8], 0),
        (&[0x68, 0x40, 0x48, 0xad, 0xb8, 0x71, 0xd0, 0xf8], 0),
        (
            &[
                0x40, 0x2c, 0x00, 0x01, 0x30, 0x4e, 0x2c, 0xb8, 0x71, 0x30, 0xf5,
            ],
            0x7f,
        ),
        (&[0x68, 0x40, 0x48, 0x20, 0xa0, 0x71, 0xd0, 0xf8], 0),
    ];
    for (id, sub) in [(6, 1), (8, 0), (12, 1), (561, 1), (562, 1)] {
        for &(code, idle) in guards {
            let mut trainer = [0; 512];
            trainer[0..4].copy_from_slice(&[0x4c, 0x41, 0x70, 0x60]);
            trainer[0x40..0x40 + code.len()].copy_from_slice(code);
            trainer[0x1a0..0x1a8].copy_from_slice(&[0xa5, 4, 0xf0, 4, 0xad, 0xb8, 0x71, 0x60]);
            trainer[0x1b8] = idle;
            let mut rom = image(id, sub, 16, 0);
            rom[10] = 7;
            let rom = with_trainer(rom, &trainer);
            let mut e = load(&rom);
            write(&mut e, 0x71b8, 0x80);
            write(&mut e, 0x71b9, 0x54);
            let mut copy = restored(&e, &rom);
            for m in [&mut e, &mut copy] {
                assert_eq!(read(m, 0x71b8), 0x80, "mapper {id}");
                m.soft_reset();
                assert_eq!(read(m, 0x71b8), idle, "mapper {id}");
                assert_eq!(read(m, 0x71b9), 0x54);
                write(m, 0x71b8, 0x80);
                write(m, 0x7040, 0xea);
                m.soft_reset();
                assert_eq!(read(m, 0x71b8), 0x80, "don't touch replaced code");
                assert_eq!(read(m, 0x7040), 0xea);
                m.reset();
                assert_eq!(read(m, 0x71b8), idle);
                assert_eq!(read(m, 0x71b9), 0);
            }
        }
    }
}

#[test]
fn copier_interrupted_boot_restarts_only_the_unfinished_loader() {
    for (id, sub, entry) in [
        (6, 1, 0x5000),
        (8, 0, 0x5000),
        (12, 1, 0x5000),
        (561, 1, 0x0500),
        (562, 1, 0x0500),
    ] {
        let mut rom = image(id, sub, 16, 0);
        rom[10] = 7;
        for bank in rom[16..].chunks_exact_mut(8192) {
            bank[0x1ffc..0x1ffe].copy_from_slice(&0xe000u16.to_le_bytes());
            bank[..3].copy_from_slice(&[0x4c, 0x00, 0xe0]);
        }
        let rom = with_trainer(rom, &[0, 0, 0, 0xe6, 0x1f, 0x60]);
        let mut e = load(&rom);
        write(&mut e, 0x1f, 0);
        write(&mut e, 0x6345, 0x56);
        e.step_cpu();
        assert_eq!((e.cpu().pc, e.cpu().s), (0x7003, 0xfb));
        write(&mut e, 0x7003, 0);
        let mut other = restored(&e, &rom);
        for c in [&mut e, &mut other] {
            c.soft_reset();
            assert_eq!((c.cpu().pc, c.cpu().s), (entry, 0xf8), "mapper {id}");
            assert_eq!(read(c, 0x7003), 0xe6);
            assert_eq!(read(c, 0x6345), 0x56);
            for _ in 0..6 {
                c.step_cpu();
            }
            assert_eq!(read(c, 0x1f), 1);
            assert_eq!(c.cpu().pc, 0xe000);
            c.soft_reset();
            assert_eq!(c.cpu().pc, 0xe000);
            assert_eq!(read(c, 0x1f), 1);
        }
    }
}

#[test]
fn copier_handoff_restores_prg_only_for_interrupted_trainer_calls() {
    for (id, sub) in [(6, 1), (12, 1), (561, 1), (562, 1)] {
        let mut rom = image(id, sub, 16, 0);
        rom[10] = 7;
        for (i, bank) in rom[16..].chunks_exact_mut(8192).enumerate() {
            bank[0x1ffc..0x1ffe].copy_from_slice(&0xe000u16.to_le_bytes());
            bank[..3].copy_from_slice(&[0x4c, 0x20, 0x70]);
            bank[0x100] = i as u8;
        }
        let mut trainer = [0xea; 512];
        trainer[3] = 0x60;
        trainer[0x20..0x29].copy_from_slice(&[0xb9, 0, 0x80, 0x8d, 7, 0x20, 0xc8, 0xd0, 0xf7]);
        let rom = with_trainer(rom, &trainer);
        let mut e = load(&rom);
        for _ in 0..3 {
            e.step_cpu();
        }
        assert_eq!(e.cpu().pc, 0xe000);
        let expected = read(&mut e, 0x8100);
        let mut game = restored(&e, &rom);
        e.step_cpu();
        assert_eq!(e.cpu().pc, 0x7020);
        for c in [&mut e, &mut game] {
            if id == 12 {
                write(c, 0x4504, 3);
            } else {
                write(c, 0x8000, 12);
            }
            assert_ne!(read(c, 0x8100), expected, "mapper {id}");
            write(c, 0x71fe, 0x67);
        }
        let mut copy = restored(&e, &rom);
        let mut overwritten = restored(&e, &rom);
        write(&mut overwritten, 0x7023, 0xea);
        let selected = read(&mut overwritten, 0x8100);
        overwritten.soft_reset();
        assert_eq!(
            read(&mut overwritten, 0x8100),
            selected,
            "RAM execution alone must not change banks"
        );
        for c in [&mut e, &mut copy] {
            c.soft_reset();
            assert_eq!(read(c, 0x8100), expected, "mapper {id}");
            assert_eq!(read(c, 0x71fe), 0x67);
        }
        let selected = read(&mut game, 0x8100);
        game.soft_reset();
        assert_eq!(read(&mut game, 0x8100), selected);
    }
}

#[test]
fn copier_nmi_guard_follows_the_relocated_handler_and_requires_live_code() {
    for id in [6, 561, 562] {
        let mut rom = image(id, 1, 16, 0);
        rom[10] = 7;
        let mut trainer = [0; 512];
        trainer[..4].copy_from_slice(&[0x4c, 0x41, 0x6d, 0x60]);
        trainer[0x40..0x46].copy_from_slice(&[0x40, 0x2c, 0x49, 0x6e, 0x30, 0xfa]);
        let rom = with_trainer(rom, &trainer);
        let mut e = load(&rom);
        for i in 0..3 {
            e.step_cpu();
            assert_ne!(e.cpu().pc, 0x6d41, "loader step {i}");
        }
        for (i, b) in trainer.iter().enumerate() {
            write(&mut e, 0x6d00 + i as u16, *b);
        }
        write(&mut e, 0x6e49, 0x80);
        write(&mut e, 0x7149, 0x80);
        let mut copy = restored(&e, &rom);
        for c in [&mut e, &mut copy] {
            c.soft_reset();
            assert_eq!(read(c, 0x6e49), 0);
            assert_eq!(read(c, 0x7149), 0x80);
            write(c, 0x6d00, 0xea);
            write(c, 0x6e49, 0x80);
            c.soft_reset();
            assert_eq!(read(c, 0x6e49), 0x80);
        }
    }
}

#[test]
fn copier_prg_nmi_guard_is_released_only_inside_the_copy_loop() {
    for id in [6, 561] {
        let mut rom = image(id, 1, 16, 0);
        rom[10] = 7;
        for bank in rom[16..].chunks_exact_mut(8192) {
            bank[0x1ffa..0x1ffe].copy_from_slice(&[0, 0xfc, 0x50, 0xfd]);
            bank[0x1c00..0x1c03].copy_from_slice(&[0x4c, 0x21, 0xfc]);
            bank[0x1c20..0x1c26].copy_from_slice(&[0x40, 0x2c, 0x13, 0x70, 0x30, 0xfa]);
            bank[0x1d50..0x1d58].copy_from_slice(&[0xb1, 0x50, 0x8d, 7, 0x20, 0xc8, 0xd0, 0xf8]);
        }
        let rom = with_trainer(rom, &[0, 0, 0, 0x60]);
        let mut e = load(&rom);
        for _ in 0..3 {
            e.step_cpu();
        }
        assert_eq!(e.cpu().pc, 0xfd50);
        write(&mut e, 0x7013, 0x80);
        let mut c = restored(&e, &rom);
        c.soft_reset();
        assert_eq!(read(&mut c, 0x7013), 0);
        e.machine.as_mut().unwrap().cpu.pc = 0xfca0;
        e.soft_reset();
        assert_eq!(read(&mut e, 0x7013), 0x80);
    }
}

#[test]
fn copier_partial_chr_cache_discards_only_the_interrupted_replacement() {
    for id in [6, 561, 562] {
        let mut rom = image(id, 1, 16, 0);
        rom[10] = 7;
        for bank in rom[16..].chunks_exact_mut(8192) {
            bank[0x1ffc..0x1ffe].copy_from_slice(&[0x20, 0x70]);
        }
        let mut trainer = [0; 512];
        trainer[..4].copy_from_slice(&[0x4c, 7, 0x70, 0x60]);
        trainer[7..16].copy_from_slice(&[8, 0xcd, 0xa5, 0x70, 0xf0, 0x30, 0x8d, 0xa5, 0x70]);
        trainer[0x20..0x29].copy_from_slice(&[0xb9, 0, 0xb0, 0x8d, 7, 0x20, 0xc8, 0xd0, 0xf7]);
        trainer[0xa5..0xa8].fill(0xff);
        trainer[0xaa..0xae].fill(16);
        trainer[0xae..0xbe].fill(0x80);
        let rom = with_trainer(rom, &trainer);
        let mut e = load(&rom);
        for _ in 0..3 {
            e.step_cpu();
        }
        assert_eq!(e.cpu().pc, 0x7020);
        for (addr, b) in [
            (0x70a5, 0x4f),
            (0x70a8, 3),
            (0x70a9, 3),
            (0x70ad, 15),
            (0x70bd, 3),
            (0x70ab, 5),
            (0x70b3, 1),
        ] {
            write(&mut e, addr, b);
        }
        let mut copy = restored(&e, &rom);
        let mut changed = restored(&e, &rom);
        write(&mut changed, 0x70ad, 14);
        changed.soft_reset();
        assert_eq!(read(&mut changed, 0x70a5), 0x4f);
        for c in [&mut e, &mut copy] {
            c.soft_reset();
            assert_eq!(read(c, 0x70a5), 0xff);
            assert_eq!(read(c, 0x70a9), 0);
            assert_eq!(read(c, 0x70ad), 16);
            assert_eq!(read(c, 0x70bd), 0x80);
            assert_eq!(read(c, 0x70ab), 5);
            assert_eq!(read(c, 0x70b3), 1);
        }
    }
}

#[test]
fn smc_reset_before_first_opcode_preserves_direct_loader_entry() {
    for sub in 0..=3 {
        let mut rom = image(17, sub, 16, 0);
        for bank in rom[16..].chunks_exact_mut(8192) {
            bank[0x1ffc..0x1ffe].copy_from_slice(&[0x34, 0x89]);
        }
        let rom = with_trainer(rom, &[0xea, 0xea]);
        let mut e = load(&rom);
        let mut copy = restored(&e, &rom);
        for c in [&mut e, &mut copy] {
            let entry = c.cpu().pc;
            c.soft_reset();
            assert_eq!(c.cpu().pc, entry);
            c.step_cpu();
            c.soft_reset();
            assert_eq!(c.cpu().pc, 0x8934);
        }
    }
}

#[test]
fn copier_interrupted_bulk_upload_invalidates_the_first_chr_tag() {
    let mut rom = image(12, 1, 16, 0);
    for bank in rom[16..].chunks_exact_mut(8192) {
        bank[0x1ffc..0x1ffe].copy_from_slice(&[0x20, 0x70]);
    }
    let mut trainer = [0; 512];
    trainer[3] = 0x60;
    trainer[0x20..0x29].copy_from_slice(&[0xb9, 0, 0xc0, 0x8d, 7, 0x20, 0xc8, 0xd0, 0xf7]);
    trainer[0x40..0x4b].copy_from_slice(&[
        0xa2, 5, 0xa9, 0xff, 0x9d, 0x37, 0x71, 0xca, 0x10, 0xfa, 0x60,
    ]);
    trainer[0x60..0x63].copy_from_slice(&[0xdd, 0x37, 0x71]);
    let rom = with_trainer(rom, &trainer);
    let mut e = load(&rom);
    for _ in 0..3 {
        e.step_cpu();
    }
    write(&mut e, 0x7137, 0x70);
    write(&mut e, 0x7138, 0x72);
    let mut copy = restored(&e, &rom);
    copy.soft_reset();
    assert_eq!(read(&mut copy, 0x7137), 0xff);
    assert_eq!(read(&mut copy, 0x7138), 0x72);
    write(&mut e, 0x7060, 0xea);
    e.soft_reset();
    assert_eq!(read(&mut e, 0x7137), 0x70);
}

#[test]
fn vs_single_screen_coin_and_service_duration_survive_a_fresh_machine_load() {
    let mut rom = image(99, 0, 2, 2);
    rom[7] |= 1;
    rom[15] = 5;
    let mut e = load(&rom);
    e.set_buttons1(4);
    e.insert_vs_coin(1);
    e.press_vs_service_button();
    e.step_frame();
    let bytes = e.save_state().unwrap();
    let mut copy = restored(&e, &rom);
    for c in [&mut e, &mut copy] {
        for _ in 0..3 {
            c.set_buttons1(4);
            assert_eq!(read(c, 0x4016) & 0x64, 0x64);
            c.step_frame();
        }
        assert_eq!(read(c, 0x4016) & 0x64, 0);
        c.set_buttons1(0);
        c.set_buttons1(4);
        assert_eq!(read(c, 0x4016) & 0x64, 0x20);
    }
    let end = bytes.windows(4).rposition(|w| w == b"VSIN").unwrap();
    copy.load_state(&bytes[..end]).unwrap();
    assert_eq!(read(&mut copy, 0x4016) & 0x64, 0);
    copy.load_state(&bytes[..end + 7]).unwrap();
    assert_eq!(read(&mut copy, 0x4016) & 0x64, 0x64);
}

#[test]
fn vs_secondary_select_edges_do_not_credit_the_primary_or_a_protection_cpu() {
    let mut rom = dual_cabinet();
    let mut e = load(&rom);
    e.set_extra_buttons(4, 0);
    e.step_frame();
    assert_eq!(read(&mut e, 0x4016) & 0x60, 0);
    assert!(e.vs_peer().unwrap().bus.input.vs_coin2);
    let mut copy = restored(&e, &rom);
    for c in [&mut e, &mut copy] {
        for _ in 0..3 {
            c.set_extra_buttons(4, 0);
            assert!(c.bus().input.vs_coin2);
            c.step_frame();
        }
        c.set_extra_buttons(0, 4);
        assert!(!c.bus().input.vs_coin2);
        c.set_extra_buttons(0, 0);
        c.set_extra_buttons(0, 4);
        assert!(c.bus().input.vs_coin2);
        assert!(!c.bus().input.vs_coin);
    }
    rom[13] = 0x60;
    let mut protection = load(&rom);
    assert!(protection.vs_peer().is_some());
    protection.set_extra_buttons(4, 4);
    assert!(!protection.bus().input.vs_coin2);
}

#[test]
fn vs_host_routes_second_cabinet_coin_to_its_own_4016() {
    use yukines_bridge::{FrameInput, HostSession};
    let rom = dual_cabinet();
    let mut session = HostSession::new();
    session.load_bytes(&rom, "dual.nes").unwrap();
    let pad = FrameInput {
        pad: [0, 0, 4, 0],
        ..Default::default()
    };
    session.apply_input(&pad).unwrap();
    session.step_frame().unwrap();
    let mut e = load(&rom);
    e.load_state(&session.save_state().unwrap()).unwrap();
    assert_eq!(read(&mut e, 0x4016) & 0x60, 0);
    assert_eq!(e.vs_peer().unwrap().bus.ram[0x13] & 0x60, 0x40);
}
