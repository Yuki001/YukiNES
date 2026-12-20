//! Bung MFC BIOS and disk adapter.

use yukines_tests::nes2_spec::assert_case_passes;

#[test]
fn m761_bios_ram() {
    assert_case_passes("extended/mapper_761.json", "m761_bios_ram");
}

#[test]
fn m761_counter() {
    assert_case_passes("extended/mapper_761.json", "m761_counter");
}

#[test]
fn m761_empty_drive() {
    assert_case_passes("extended/mapper_761.json", "m761_empty_drive");
}

use yukines_core::Emulator;
use yukines_tests::synthetic_rom::{build, Spec};

fn bios() -> Emulator {
    let rom = build(Spec {
        mapper: 761,
        chr_banks8k: 0,
        ..Spec::default()
    });
    let mut e = Emulator::new();
    e.config.auto_patch = false;
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.load_rom_from_bytes(&rom, "mfc.nes").unwrap();
    e
}

fn command(e: &mut Emulator, bytes: &[u8]) {
    for &value in bytes {
        assert_eq!(e.bus().peek(0x4044) & 0xC0, 0x80);
        e.bus_mut().cpu_write(0x4045, value, 0);
        e.bus_mut().tick_cart();
    }
}

fn fifo(e: &mut Emulator) -> u8 {
    assert_eq!(e.bus().peek(0x4044) & 0xC0, 0xC0);
    let expected = e.bus().peek(0x4045);
    let actual = e.bus_mut().cpu_read(0x4045, 0);
    assert_eq!(expected, actual);
    e.bus_mut().tick_cart();
    actual
}

#[test]
fn disk_irq_and_timer_resume_independently_during_a_sector_read() {
    use yukines_core::mappers::common::floppy::DriveUnit;
    let mut e = bios();
    let mut image = vec![0; 720 * 1024];
    for (i, v) in image[512..1024].iter_mut().enumerate() {
        *v = i as u8;
    }
    let drive = e.cart_mut().mapper.floppy_mut().unwrap();
    assert_eq!(drive.unit(), DriveUnit::A);
    drive.mount(&image, true).unwrap();
    assert_eq!(e.bus().peek(0x4047), 128);
    assert_eq!(e.bus_mut().cpu_read(0x4047, 0), 128);
    assert_eq!(e.bus_mut().cpu_read(0x4047, 0), 0);
    e.bus_mut().cpu_write(0x4042, 0x14, 0);
    e.bus_mut().cpu_write(0x4047, 2, 0);
    command(&mut e, &[0x13, 0, 16, 0]);
    command(&mut e, &[0x46, 0, 0, 0, 2, 2, 2, 27, 0xFF]);
    e.bus_mut().cpu_write(0x404c, 9, 0);
    e.bus_mut().cpu_write(0x4048, 0, 0);
    assert_eq!(e.bus().peek(0x404C), 128);
    assert!(!e.cart().irq_line());
    for i in 0..111 {
        assert_eq!(fifo(&mut e), i);
    }
    let mut other = bios();
    other.load_state(&e.save_state().unwrap()).unwrap();
    for i in 111..512 {
        assert_eq!(other.bus().peek(0x404C), 128);
        assert_eq!(fifo(&mut other), i as u8);
        assert_eq!(other.cart().irq_line(), i >= 255);
    }
    other.bus_mut().cpu_write(0x4049, 0, 0);
    assert!(!other.cart().irq_line());
    for v in [0x40, 128, 0, 0, 0, 2, 2] {
        assert_eq!(fifo(&mut other), v);
    }
    command(&mut other, &[5, 0, 0, 0, 2, 2, 2, 27, 0xFF]);
    assert_eq!(fifo(&mut other), 0x40);
    assert_eq!(fifo(&mut other), 2);
    let drive = other.cart().mapper.floppy().unwrap();
    assert!(drive.write_protected());
    assert!(!drive.dirty());
    assert_eq!(drive.image(), image);
}

#[test]
fn sector_write_can_resume_on_another_machine_and_be_exported() {
    let mut e = bios();
    let image = vec![0; 1440 * 1024];
    e.cart_mut()
        .mapper
        .floppy_mut()
        .unwrap()
        .mount(&image, false)
        .unwrap();
    command(&mut e, &[0x13, 0, 16, 0]);
    command(&mut e, &[5, 0, 0, 0, 1, 2, 1, 27, 255]);
    let sector: [u8; 512] = std::array::from_fn(|i| (i * 19 + 1) as u8);
    command(&mut e, &sector[..99]);
    let mut other = bios();
    other.load_state(&e.save_state().unwrap()).unwrap();
    command(&mut other, &sector[99..]);
    let drive = other.cart_mut().mapper.floppy_mut().unwrap();
    assert!(drive.dirty());
    assert_eq!(&drive.image()[..512], &sector);
    assert_eq!(&drive.image()[512..], &image[512..]);
    let exported = drive.image().to_vec();
    drive.mark_exported(&exported);
    assert!(!drive.dirty());
    drive.insert(false);
    assert!(!drive.inserted());
    assert_eq!(other.bus().peek(0x4047), 128);
    assert_eq!(e.cart().mapper.floppy().unwrap().image()[99], 0);
}
