//! Cartridge RAM, serial memory and register decoding on the CPU/PPU buses.

use yukines_core::{ppu::Mirroring, Emulator};
use yukines_tests::synthetic_rom::{build, Spec};

fn machine(spec: Spec) -> Emulator {
    let mut emu = Emulator::new();
    emu.config.auto_patch = false;
    emu.config.auto_save_battery = false;
    emu.config.load_battery_from_disk = false;
    emu.load_rom_from_bytes(&build(spec), "mapper-memory.nes")
        .unwrap();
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
