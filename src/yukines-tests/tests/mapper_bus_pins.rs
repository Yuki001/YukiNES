//! Register decoding, floating data pins and nametable wiring.

use yukines_core::{ppu::Mirroring, Emulator};
use yukines_tests::synthetic_rom::{build, Spec};

fn board(mapper: u16, chr_banks8k: usize) -> Emulator {
    let mut e = Emulator::new();
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.config.auto_patch = false;
    let rom = build(Spec {
        mapper,
        prg_banks16k: 8,
        chr_banks8k,
        ..Spec::default()
    });
    e.load_rom_from_bytes(&rom, "pins.nes").unwrap();
    e
}

fn write(e: &mut Emulator, addr: u16, data: u8) {
    e.bus_mut().cpu_write(addr, data, 0);
}

fn check_read(e: &mut Emulator, addr: u16, bus: u8, expected: u8) {
    e.bus_mut().dma_drive_bus(bus);
    assert_eq!(
        e.bus().peek(addr),
        expected,
        "peek ${addr:04x}, DB={bus:02x}"
    );
    assert_eq!(e.bus().open_bus, bus);
    assert_eq!(
        e.bus_mut().cpu_read(addr, 0),
        expected,
        "read ${addr:04x}, DB={bus:02x}"
    );
}

#[test]
fn techline_dip_drives_only_d0_to_d2_in_the_5000_window() {
    let mut e = board(351, 8);
    assert!(e.set_dip_switch(0xdd));
    let state = e.save_state().unwrap();
    let mut e = board(351, 8);
    e.load_state(&state).unwrap();
    for bus in [0, 0x41, 0x8a, 0xff] {
        for addr in [0x4020, 0x4025, 0x4fff, 0x6000, 0x7fff] {
            check_read(&mut e, addr, bus, bus);
        }
        for addr in [0x5000, 0x5432, 0x5fff] {
            check_read(&mut e, addr, bus, (bus & 0xf8) | 5);
        }
    }
}

#[test]
fn multicart_empty_ram_sockets_float_in_each_mode() {
    for id in [445, 556] {
        let mut e = board(id, 8);
        for vrc in [false, true] {
            if id == 445 {
                write(&mut e, 0x5003, if vrc { 0x10 } else { 0 });
            } else {
                for byte in [0, 0, if vrc { 0x8f } else { 15 }, 0] {
                    write(&mut e, 0x5000, byte);
                }
            }
            for addr in [0x6000, 0x67ab, 0x7fff] {
                write(&mut e, addr, 0x64);
                check_read(&mut e, addr, 0x25, 0x25);
                check_read(&mut e, addr, 0xbc, 0xbc);
            }
        }
    }
}

#[test]
fn txc_reads_ignore_command_select_and_preserve_unconnected_pins() {
    for (mapper, mask, data) in [
        (36, 0x30, 0x20),
        (132, 0x0f, 0x0b),
        (136, 0x3f, 0x15),
        (147, 0xff, 0x8d),
        (172, 0x3f, 0x28),
        (173, 0x0f, 0x03),
    ] {
        let mut e = board(mapper, 8);
        write(&mut e, 0x4101, 0);
        write(&mut e, 0x4102, data);
        write(&mut e, 0x4100, 0);
        let state = e.save_state().unwrap();
        let mut restored = board(mapper, 8);
        restored.load_state(&state).unwrap();
        for bus in [0x00, 0x41, 0x84, 0xff] {
            for addr in [0x4100, 0x4101, 0x4102, 0x4103, 0x5fff] {
                check_read(&mut restored, addr, bus, (bus & !mask) | data);
            }
            for addr in [0x4020, 0x4200, 0x5eff, 0x6100, 0x7fef] {
                check_read(&mut restored, addr, bus, bus);
            }
        }
    }
}

#[test]
fn txc_unselected_writes_do_not_change_increment_mode() {
    // Each board connects a different CPU data pin to the mode input.
    for (mapper, bit) in [
        (36, 0x10),
        (132, 1),
        (136, 1),
        (147, 4),
        (172, 0x20),
        (173, 1),
    ] {
        let mut e = board(mapper, 8);
        write(&mut e, 0x4101, 0);
        write(&mut e, 0x4103, bit);
        write(&mut e, 0x4200, 0);
        write(&mut e, 0x4100, 0);
        check_read(&mut e, 0x4100, 0, bit);
        write(&mut e, 0x4103, 0);
        write(&mut e, 0x6003, bit);
        write(&mut e, 0x4100, 0);
        check_read(&mut e, 0x4100, 0, 0);
    }
}

#[test]
fn txc_173_only_cpu_reads_clock_y_and_restore_the_same_chr_page() {
    let mut e = board(173, 8);
    write(&mut e, 0x4102, 3);
    write(&mut e, 0x4100, 0);
    write(&mut e, 0x8000, 0);
    let chr = |e: &mut Emulator| e.cart_mut().ppu_read(0, &Default::default());
    assert_eq!(chr(&mut e), 7 * 8);
    check_read(&mut e, 0x4100, 0x41, 0x43);
    assert_eq!(chr(&mut e), 7 * 8);
    let state = e.save_state().unwrap();
    write(&mut e, 0x4101, 1);
    assert_eq!(chr(&mut e), 5 * 8);
    e.bus_mut().dma_drive_bus(0x41);
    assert_eq!(e.bus().peek(0x4103), 0x4b);
    assert_eq!(chr(&mut e), 5 * 8);
    check_read(&mut e, 0x4200, 0x41, 0x41);
    assert_eq!(chr(&mut e), 5 * 8);
    check_read(&mut e, 0x4103, 0x41, 0x4b);
    assert_eq!(chr(&mut e), 7 * 8);
    e.reset();
    e.load_state(&state).unwrap();
    assert_eq!(chr(&mut e), 7 * 8);
}

#[test]
fn txc_173_y_controls_program_pin_on_small_eprom_only() {
    for chr_banks in [0, 1] {
        let mut e = board(173, chr_banks);
        e.cart_mut().data.chr[0x45] = 0xed;
        let chr = |e: &mut Emulator| e.cart_mut().ppu_read(0x45, &Default::default());
        write(&mut e, 0x4101, 0);
        assert_eq!(chr(&mut e), 0xed);
        write(&mut e, 0x4101, 1);
        let state = e.save_state().unwrap();
        let disabled = if chr_banks == 0 { 0xed } else { 0x45 };
        assert_eq!(chr(&mut e), disabled);
        check_read(&mut e, 0x4100, 0x41, 0x48);
        assert_eq!(chr(&mut e), 0xed);
        e.load_state(&state).unwrap();
        assert_eq!(chr(&mut e), disabled);
    }
}

#[test]
fn txc_172_invert_controls_mirroring_from_power_on() {
    let mut e = board(172, 8);
    assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
    write(&mut e, 0x4101, 0);
    assert_eq!(e.cart().data.mirroring, Mirroring::Horizontal);
    e.reset();
    assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
}

#[test]
fn protection_boards_drive_only_their_connected_bits() {
    let mut tca = board(143, 1);
    let mut latch = board(170, 1);
    for bus in [0, 0x41, 0x8a, 0xff] {
        for offset in 0..64 {
            check_read(
                &mut tca,
                0x5fc0 | offset,
                bus,
                (bus & 0xc0) | (63 - offset as u8),
            );
        }
        check_read(&mut tca, 0x4200, bus, bus);
        write(&mut latch, 0x7000, 0xbf);
        check_read(&mut latch, 0x7777, bus, bus & 0x7f);
        write(&mut latch, 0x6502, 0x40);
        check_read(&mut latch, 0x7001, bus, bus | 0x80);
        check_read(&mut latch, 0x7776, bus, bus);
    }
    let state = latch.save_state().unwrap();
    latch.reset();
    check_read(&mut latch, 0x7777, 0x77, 0x77);
    latch.load_state(&state).unwrap();
    check_read(&mut latch, 0x7777, 0x77, 0xf7);
}

#[test]
fn sachen_register_readback_and_d2_pad_after_reset() {
    for mapper in [150, 243] {
        let mut e = board(mapper, 8);
        for reset in [false, true] {
            if reset {
                e.soft_reset();
            }
            let mask = if mapper == 150 && reset { 3 } else { 7 };
            for reg in 0..=7 {
                write(&mut e, 0x4100, reg);
                write(&mut e, 0x7fff, reg ^ 5);
                for bus in [0x00, 0x84, 0xff] {
                    let expected = (bus & !mask) | ((reg ^ 5) & mask);
                    check_read(&mut e, 0x4101, bus, expected);
                    check_read(&mut e, 0x6103, bus, expected);
                    check_read(&mut e, 0x6102, bus, bus);
                    check_read(&mut e, 0x6201, bus, bus);
                }
            }
        }
    }
}

#[test]
fn sachen_r7_switches_physical_nametable_pages_across_state_restore() {
    for mapper in [150, 243] {
        let mut e = board(mapper, 8);
        write(&mut e, 0x4100, 7);
        write(&mut e, 0x4101, 4);
        let b = e.bus_mut();
        b.ppu.poke_nametable(&mut b.cart, None, 0x2013, 0xa0);
        b.ppu.poke_nametable(&mut b.cart, None, 0x2413, 0xa1);
        for (mode, pages) in [
            (0, [0, 0, 0, 1]),
            (2, [0, 0, 1, 1]),
            (4, [0, 1, 0, 1]),
            (6, [1, 1, 1, 1]),
        ] {
            write(&mut e, 0x4101, mode);
            let state = e.save_state().unwrap();
            let mut fresh = board(mapper, 8);
            fresh.load_state(&state).unwrap();
            for (addr, page) in [0x2013, 0x2413, 0x2813, 0x2c13].into_iter().zip(pages) {
                assert_eq!(fresh.bus().peek_nametable(addr), 0xa0 + page);
            }
        }
    }
}
