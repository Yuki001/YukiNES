//! Cartridge RAM, serial memory and register decoding on the CPU/PPU buses.

use yukines_core::{
    ppu::Mirroring, savestate::CURRENT_STATE_VERSION, Emulator, StateReader, StateWriter,
};
use yukines_tests::synthetic_rom::{build, Spec};

fn machine(spec: Spec) -> Emulator {
    load_image(&build(spec), "mapper-memory.nes")
}

fn load_image(bytes: &[u8], path: &str) -> Emulator {
    let mut emu = Emulator::new();
    emu.config.auto_patch = false;
    emu.config.auto_save_battery = false;
    emu.config.load_battery_from_disk = false;
    emu.load_rom_from_bytes(bytes, path).unwrap();
    emu
}

fn write(e: &mut Emulator, addr: u16, value: u8) {
    e.bus_mut().cpu_write(addr, value, 10);
}

fn read(e: &mut Emulator, addr: u16) -> u8 {
    e.bus_mut().cpu_read(addr, 0)
}

fn microwire(e: &mut Emulator, command: u32, bits: usize) {
    for i in (0..bits).rev() {
        let data = ((command >> i) & 1) as u8;
        for pins in [4 | data, 6 | data, 4 | data] {
            write(e, 0x5200, pins);
        }
    }
    write(e, 0x5200, 0);
}

#[test]
fn yancheng_power_cycle_retains_cells_and_clears_write_enable() {
    for prg_banks16k in [32, 64] {
        let board = || {
            machine(Spec {
                mapper: 558,
                prg_banks16k,
                battery: true,
                prg_ram_byte10: 0x30,
                ..Spec::default()
            })
        };
        let mut e = board();
        write(&mut e, 0x5300, 7);
        microwire(&mut e, 0x9ff, 12); // EWEN
        microwire(&mut e, 0xa005a, 20); // WRITE address 0
        assert_eq!(e.cart().mapper.get_battery_blocks()[0][0], 0x5a);
        let state = e.save_state().unwrap();
        microwire(&mut e, 0x800, 12); // EWDS
        microwire(&mut e, 0xbffa5, 20); // WRITE address 511
        assert_eq!(e.cart().mapper.get_battery_blocks()[0][511], 0);
        // Save states restore the serial interface, including EWEN.
        e.load_state(&state).unwrap();
        microwire(&mut e, 0xbffa5, 20);
        assert_eq!(e.cart().mapper.get_battery_blocks()[0][511], 0xa5);
        e.soft_reset();
        assert_eq!(e.cart().mapper.get_battery_blocks()[0][0], 0x5a);
        e.reset();
        write(&mut e, 0x5300, 7);
        microwire(&mut e, 0xa00fe, 20);
        assert_eq!(e.cart().mapper.get_battery_blocks()[0][0], 0x5a);
        let mut fresh = board();
        fresh
            .cart_mut()
            .load_battery_bytes(&e.cart().battery_bytes())
            .unwrap();
        fresh.reset();
        assert_eq!(fresh.cart().mapper.get_battery_blocks()[0][0], 0x5a);
    }
}

#[test]
fn sango_battery_ram_is_visible_to_cpu_debugger_and_new_cartridge() {
    for mapper in [330, 559] {
        let board = || {
            machine(Spec {
                mapper,
                prg_banks16k: 16,
                chr_banks8k: 32,
                battery: true,
                prg_ram_byte10: 0x70,
                ..Spec::default()
            })
        };
        let mut e = board();
        let cells = [
            (0x6000, 0x18),
            (0x6f41, 0xf0),
            (0x6f3f, 0x80),
            (0x7fff, 0x27),
        ];
        for (addr, value) in cells {
            write(&mut e, addr, value);
            assert_eq!(read(&mut e, addr), value, "mapper {mapper}");
            assert_eq!(e.bus().peek(addr), value);
        }
        let state = e.save_state().unwrap();
        write(&mut e, 0x6f41, 0);
        e.load_state(&state).unwrap();
        let mut fresh = board();
        fresh
            .cart_mut()
            .load_battery_bytes(&e.cart().battery_bytes())
            .unwrap();
        fresh.reset();
        for (addr, value) in cells {
            assert_eq!(read(&mut fresh, addr), value);
        }
    }
}

#[test]
fn sango_last_registers_decode_all_ten_low_address_bits_as_mirrors() {
    let mut e = machine(Spec {
        mapper: 330,
        prg_banks16k: 16,
        chr_banks8k: 32,
        ..Spec::default()
    });
    write(&mut e, 0xc000, 1);
    for (offset, value) in [(0, 1), (1, 2), (0x3ff, 3)] {
        write(&mut e, 0xf000 + offset, value);
        write(&mut e, 0xb800 + offset, value);
        write(&mut e, 0xd800 + offset, value);
        assert_eq!(read(&mut e, 0xc000), value);
        assert_eq!(e.cart_mut().ppu_read(0x1c00, &Default::default()), value);
        e.cart_mut().write_nt(0x2c00, value);
        assert_eq!(
            e.cart_mut().read_nt(0x2000, &Default::default()) == value,
            value & 1 != 0
        );
    }
}

#[test]
fn lz93d50_ignores_low_window_and_idle_clocks() {
    for (mapper, submapper, prg_ram_byte10) in [(16, 5, 0x20), (159, 0, 0x10)] {
        let board = || {
            machine(Spec {
                mapper,
                submapper,
                prg_banks16k: 16,
                battery: true,
                prg_ram_byte10,
                ..Spec::default()
            })
        };
        let mut e = board();
        write(&mut e, 0x8008, 3);
        write(&mut e, 0x6008, 4);
        assert_eq!(read(&mut e, 0x8000), 6);
        let mut blocks = e.cart().mapper.get_battery_blocks();
        blocks[0][0] = 0x35;
        e.cart_mut().mapper.set_battery_blocks(&blocks);
        for _ in 0..8 {
            write(&mut e, 0x800d, 0x40);
            write(&mut e, 0x800d, 0x60);
        }
        let state = e.save_state().unwrap();
        e.load_state(&state).unwrap();
        let mut fresh = board();
        fresh
            .cart_mut()
            .load_battery_bytes(&e.cart().battery_bytes())
            .unwrap();
        assert_eq!(fresh.cart().mapper.get_battery_blocks(), blocks);
    }
}

#[test]
fn sunsoft_3r_bus_conflicts_gate_chr_ram() {
    let mut e = machine(Spec {
        mapper: 93,
        prg_banks16k: 8,
        chr_banks8k: 0,
        ..Spec::default()
    });
    let fixed = 7 * 16384;
    e.cart_mut().data.prg[fixed + 1] = 0xff;
    e.cart_mut().data.prg[fixed + 2] = 0x20;
    write(&mut e, 0xc001, 0x51);
    assert_eq!(read(&mut e, 0x8000), 10);
    e.cart_mut().ppu_write(0x142, 0x47, &Default::default());
    write(&mut e, 0xc002, 0x71);
    assert_eq!(read(&mut e, 0x8000), 4);
    let state = e.save_state().unwrap();
    write(&mut e, 0xc001, 1);
    e.load_state(&state).unwrap();
    e.cart_mut().ppu_write(0x142, 0x53, &Default::default());
    assert_eq!(e.cart_mut().ppu_read(0x142, &Default::default()), 0x42);
    write(&mut e, 0xc001, 1);
    assert_eq!(e.cart_mut().ppu_read(0x142, &Default::default()), 0x47);
}

#[test]
fn hes_ntd8_mirroring_and_banks_only_change_on_decoded_writes() {
    let mut e = machine(Spec {
        mapper: 113,
        prg_banks16k: 16,
        chr_banks8k: 16,
        ..Spec::default()
    });
    write(&mut e, 0x4120, 0xd8);
    let state = e.save_state().unwrap();
    write(&mut e, 0x5fff, 0x08);
    assert_eq!(e.cart().data.mirroring, Mirroring::Horizontal);
    assert_eq!(read(&mut e, 0x8000), 4);
    e.load_state(&state).unwrap();
    for addr in [0x4200, 0x5e00, 0x6000, 0x6100, 0x7fff, 0x8000] {
        write(&mut e, addr, 0x08);
        assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
        assert_eq!(read(&mut e, 0x8000), 12);
        assert_eq!(e.cart_mut().ppu_read(0, &Default::default()), 64);
    }
}

fn check_reset_games(mut e: Emulator, modes: &[Mirroring]) {
    let check = |e: &mut Emulator, slot: usize| {
        let bus = e.bus_mut();
        assert_eq!(bus.peek(0x8000), bus.cart.data.prg[slot * 32768]);
        assert_eq!(bus.cart.ppu_read(0, &Default::default()), (slot * 8) as u8);
        assert_eq!(bus.cart.data.mirroring, modes[slot]);

        let addresses = [0x2011, 0x2411, 0x2811, 0x2c11];
        for (addr, value) in addresses.into_iter().zip([1, 2, 3, 4]) {
            bus.ppu.poke_nametable(&mut bus.cart, None, addr, value);
        }
        let expected = match modes[slot] {
            Mirroring::Horizontal => [2, 2, 4, 4],
            Mirroring::Vertical => [3, 4, 3, 4],
            Mirroring::SingleLow | Mirroring::SingleHigh => [4; 4],
            Mirroring::FourScreen => [1, 2, 3, 4],
        };
        assert_eq!(
            addresses.map(|addr| bus.ppu.peek_nametable(&bus.cart, None, addr)),
            expected,
            "game {slot}"
        );
    };
    check(&mut e, 0);
    e.soft_reset();
    check(&mut e, 1);
    let state = e.save_state().unwrap();
    for slot in 2..=modes.len() {
        e.soft_reset();
        check(&mut e, slot % modes.len());
    }
    e.load_state(&state).unwrap();
    check(&mut e, 1);
    e.soft_reset();
    check(&mut e, 2 % modes.len());
    e.soft_reset();
    e.reset();
    check(&mut e, 0);
}

fn mapper352(submapper: u8, vertical: bool) -> Emulator {
    machine(Spec {
        mapper: 352,
        submapper,
        vertical,
        prg_banks16k: 8,
        chr_banks8k: 4,
        ..Spec::default()
    })
}

#[test]
fn mapper352_only_submapper_zero_switches_mirroring_with_the_game() {
    use Mirroring::{Horizontal as H, Vertical as V};
    for (vertical, fixed) in [(false, H), (true, V)] {
        check_reset_games(mapper352(0, vertical), &[H, V, H, V]);
        check_reset_games(mapper352(1, vertical), &[fixed; 4]);
    }
}

#[test]
fn unif_ks106c_switches_soft_mirroring_without_affecting_resetnrom() {
    use yukines_tests::nes2_spec::{parse_json, synthesize_unif};
    use Mirroring::{FourScreen, Horizontal as H, SingleHigh, SingleLow, Vertical as V};
    let board = |name: &str, mode: &str| {
        let spec = parse_json(&format!(
            r#"{{"board":"{name}","mirroring":"{mode}","prg_kb":128,"chr_kb":32}}"#
        ))
        .unwrap();
        load_image(&synthesize_unif(&spec).unwrap(), "mapper-memory.unf")
    };
    for mode in ["H", "V", "mapper_controlled"] {
        check_reset_games(board("BMC-KS106C", mode), &[H, V, H, V]);
    }
    for (mode, fixed) in [("0", SingleLow), ("1", SingleHigh), ("4", FourScreen)] {
        check_reset_games(board("BMC-KS106C", mode), &[fixed; 4]);
    }
    check_reset_games(board("BMC-RESETNROM-XIN1", "V"), &[V, V]);
}

#[test]
fn mapper352_legacy_page_table_uses_the_saved_game_for_mirroring() {
    let mut e = mapper352(0, false);
    e.soft_reset();
    let mut w = StateWriter::new();
    e.cart().mapper.save_state(&mut w);
    let mut legacy = w.into_bytes();
    legacy[1] = 0; // The old page table kept the header's horizontal flag in slot 1.
    e.reset();
    let cart = e.cart_mut();
    cart.mapper
        .load_state(
            &mut cart.data,
            &mut StateReader::new(&legacy),
            CURRENT_STATE_VERSION,
        )
        .unwrap();
    assert_eq!(cart.data.mirroring, Mirroring::Vertical);
    assert_eq!(e.bus().peek(0x8000), 4);
}

fn mapper519() -> Emulator {
    machine(Spec {
        mapper: 519,
        prg_banks16k: 8,
        chr_banks8k: 16,
        ..Spec::default()
    })
}

#[test]
fn mapper519_scratch_decodes_four_nibbles_independently_of_the_bank_lock() {
    let mut e = mapper519();
    for (addr, value) in (0x5800..).zip([0xa5, 0x3c, 0xe7, 0xb2]) {
        write(&mut e, addr, value);
    }
    for addr in [0x4800, 0x5000, 0x57ff, 0x6000] {
        write(&mut e, addr, 0xff);
        e.bus_mut().dma_drive_bus(0xd1);
        assert_eq!(e.bus().peek(addr), 0xd1);
        assert_eq!(read(&mut e, addr), 0xd1);
    }
    for addr in 0x5800..=0x5fff {
        let expected = [5, 12, 7, 2][usize::from(addr & 3)];
        e.bus_mut().dma_drive_bus(0x5f);
        assert_eq!(e.bus().peek(addr), expected);
        assert_eq!(read(&mut e, addr), expected);
    }
    write(&mut e, 0x8102, 4); // Select and lock the second 32 KiB game.
    write(&mut e, 0x5ff8, 0x6d);
    write(&mut e, 0x8000, 1);
    assert_eq!(read(&mut e, 0x8000), 4);
    assert_eq!(e.cart_mut().ppu_read(0, &Default::default()), 40);
    let cells = |e: &mut Emulator| [0x5800, 0x5ffd, 0x5802, 0x5fff].map(|addr| read(e, addr));
    assert_eq!(cells(&mut e), [13, 12, 7, 2]);
    let state = e.save_state().unwrap();
    e.soft_reset();
    assert_eq!(cells(&mut e), [13, 12, 7, 2]);
    e.reset();
    assert_eq!(cells(&mut e), [0; 4]);
    e.load_state(&state).unwrap();
    assert_eq!(cells(&mut e), [13, 12, 7, 2]);
    assert_eq!(read(&mut e, 0x8000), 4);
}

#[test]
fn mapper519_legacy_state_clears_scratch_without_consuming_peripheral_data() {
    let mut e = mapper519();
    let mut w = StateWriter::new();
    e.cart().save_state(&mut w);
    let mut legacy = w.into_bytes();
    assert!(legacy.ends_with(b"S519\0\0\0\0"));
    legacy.truncate(legacy.len() - 8);
    legacy.extend_from_slice(&[0x42; 16]);
    for addr in 0x5800..=0x5803 {
        write(&mut e, addr, 0xaf);
    }
    let mut r = StateReader::new(&legacy);
    e.cart_mut()
        .load_state(&mut r, CURRENT_STATE_VERSION)
        .unwrap();
    assert_eq!(r.remaining(), 16);
    for addr in 0x5800..=0x5803 {
        assert_eq!(read(&mut e, addr), 0);
    }
}
