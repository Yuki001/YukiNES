//! Namco board memory and interrupt regressions.
use yukines_core::{mappers::registry::create_mapper, ppu::Mirroring, Emulator};
use yukines_tests::synthetic_rom::{build, Spec};

fn load(mapper: u16, submapper: u8, ram: u8) -> Emulator {
    load_image(&build(Spec {
        mapper,
        submapper,
        prg_banks16k: 8,
        prg_ram_byte10: ram,
        battery: ram & 0xf0 != 0,
        vertical: true,
        ..Spec::default()
    }))
}

fn load_image(rom: &[u8]) -> Emulator {
    let mut e = Emulator::new();
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.config.auto_patch = false;
    e.load_rom_from_bytes(rom, "namco.nes").unwrap();
    e
}

fn write(e: &mut Emulator, addr: u16, value: u8) {
    e.bus_mut().cpu_write(addr, value, 0);
}

fn read(e: &mut Emulator, addr: u16) -> u8 {
    e.bus_mut().cpu_read(addr, 0)
}

#[test]
fn n175_mirrors_small_battery_ram_and_protects_only_writes() {
    let mut e = load(210, 1, 0x50);
    let mut raw = vec![0; 2048];
    raw[0x790] = 0x5a;
    e.cart_mut().load_battery_bytes(&raw).unwrap();
    write(&mut e, 0x7f90, 0x11);
    assert_eq!(read(&mut e, 0x6790), 0x5a);

    write(&mut e, 0xc000, 1);
    write(&mut e, 0x7800, 0x56);
    write(&mut e, 0x7f90, 0xc0);
    for base in [0x6000, 0x6800, 0x7000, 0x7800] {
        assert_eq!(read(&mut e, base), 0x56);
        assert_eq!(e.bus().peek(base + 0x790), 0xc0);
    }
    let state = e.save_state().unwrap();
    let mut restored = load(210, 1, 0x50);
    restored.load_state(&state).unwrap();
    write(&mut restored, 0xc800, 0);
    write(&mut restored, 0xf800, 0);
    write(&mut restored, 0x6800, 0x77);
    write(&mut restored, 0xc7ff, 2);
    write(&mut restored, 0x6000, 0x88);
    assert_eq!(read(&mut restored, 0x7800), 0x77);

    let battery = restored.cart().battery_bytes();
    raw[0] = 0x77;
    raw[0x790] = 0xc0;
    assert_eq!(&battery[12..], raw.as_slice());
    let mut fresh = load(210, 1, 0x50);
    fresh.cart_mut().load_battery_bytes(&battery).unwrap();
    fresh.soft_reset();
    assert_eq!(read(&mut fresh, 0x7f90), 0xc0);
    fresh.reset();
    write(&mut fresh, 0x7800, 0);
    assert_eq!(read(&mut fresh, 0x6000), 0x77);
    assert_eq!(fresh.cart().battery_bytes(), battery);

    // Earlier NSV1 dumps included a second block for nonexistent audio RAM.
    let mut legacy = battery.clone();
    legacy[4..8].copy_from_slice(&2u32.to_le_bytes());
    legacy.extend_from_slice(&128u32.to_le_bytes());
    legacy.extend_from_slice(&[0xa5; 128]);
    let mut fresh = load(210, 1, 0x50);
    fresh.cart_mut().load_battery_bytes(&legacy).unwrap();
    assert_eq!(fresh.cart().battery_bytes(), battery);
}

#[test]
fn n175_respects_fixed_mirroring_and_installed_ram_size() {
    for submapper in [0, 1] {
        let mut e = load(210, submapper, 0x70);
        write(&mut e, 0xc7ff, 1);
        for bank in 0..4 {
            write(&mut e, 0xe000, (bank << 6) | 5);
            assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
            assert_eq!(read(&mut e, 0x8000), 5);
            write(&mut e, 0x6000 + u16::from(bank) * 0x800, bank + 1);
        }
        for bank in 0..4 {
            assert_eq!(read(&mut e, 0x6000 + u16::from(bank) * 0x800), bank + 1);
        }
    }
    let mut e = load(210, 1, 0);
    write(&mut e, 0xe000, 0xc0);
    assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
    write(&mut e, 0xc000, 1);
    write(&mut e, 0x6000, 0x42);
    assert_eq!(read(&mut e, 0x6000), 0xff);

    let mut legacy = load_image(&build(Spec {
        mapper: 210,
        nes2: false,
        battery: true,
        ..Spec::default()
    }));
    write(&mut legacy, 0xe000, 0x40);
    assert_eq!(legacy.cart().data.mirroring, Mirroring::Horizontal);
    write(&mut legacy, 0xc000, 1);
    write(&mut legacy, 0x6000, 0x77);
    assert_eq!(read(&mut legacy, 0x6000), 0x77);
}

#[test]
fn n340_mirroring_survives_state_load_and_handles_legacy_dream_master_header() {
    for submapper in [0, 1, 2] {
        let mut e = load(210, submapper, 0);
        if submapper == 1 {
            let cart = e.cart_mut();
            cart.data.rom_crc32 = 0xbd52_3011;
            cart.mapper = create_mapper(&mut cart.data).unwrap();
        }
        let initial = e.save_state().unwrap();
        for (bits, mode) in [
            (0x00, Mirroring::SingleLow),
            (0x40, Mirroring::Vertical),
            (0x80, Mirroring::SingleHigh),
            (0xc0, Mirroring::Horizontal),
        ] {
            write(&mut e, 0xe7ff, bits | 7);
            assert_eq!(read(&mut e, 0x8000), 7);
            assert_eq!(e.cart().data.mirroring, mode);
            let state = e.save_state().unwrap();
            write(&mut e, 0xe000, bits ^ 0x80);
            e.load_state(&state).unwrap();
            assert_eq!(e.cart().data.mirroring, mode);
        }
        e.load_state(&initial).unwrap();
        assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
    }
}

#[test]
fn n163_protected_windows_remain_readable() {
    for mapper in [19, 532] {
        let mut e = load(mapper, 0, 7);
        for page in 0..4 {
            let addr = 0x6000 + page * 0x800;
            write(&mut e, 0xf800, 0x40);
            write(&mut e, addr, 0x5a);
            write(&mut e, 0xf800, 0x40 | (1 << page));
            write(&mut e, addr, 0x99);
            assert_eq!(read(&mut e, addr), 0x5a);
            let other = addr ^ 0x800;
            write(&mut e, other, 0x22);
            assert_eq!(e.bus().peek(other), 0x22);
            write(&mut e, 0xf800, 0x80);
            write(&mut e, other, 0x33);
            assert_eq!(read(&mut e, other), 0x22);
        }
    }
}

#[test]
fn n163_irq_saturates_and_rearms_with_a_low_byte_write() {
    for mapper in [19, 532] {
        let mut e = load(mapper, 0, 7);
        write(&mut e, 0x5800, 0x80);
        assert_eq!(read(&mut e, 0x5800), 0x80);
        write(&mut e, 0x5000, 0xfe);
        write(&mut e, 0x5800, 0xff);
        e.bus_mut().tick_cart();
        assert!(e.cart().irq_line());
        let mut restored = load(mapper, 0, 7);
        restored.load_state(&e.save_state().unwrap()).unwrap();
        restored.bus_mut().tick_cart();
        assert_eq!(read(&mut restored, 0x5000), 0xff);
        assert_eq!(restored.bus().peek(0x5800), 0xff);
        assert!(restored.cart().irq_line());
        write(&mut restored, 0x5000, 0xfe);
        assert!(!restored.cart().irq_line());
        restored.bus_mut().tick_cart();
        assert!(restored.cart().irq_line());
        write(&mut restored, 0x5800, 0x7f);
        write(&mut restored, 0x5000, 0xfe);
        restored.bus_mut().tick_cart();
        assert_eq!(read(&mut restored, 0x5000), 0xfe);
        assert!(!restored.cart().irq_line());
    }
}
