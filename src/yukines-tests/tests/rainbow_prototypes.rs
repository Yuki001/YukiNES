//! Private Rainbow boards with 512 KiB PRG ROM and 8 KiB CHR RAM.
use yukines_core::Emulator;
use yukines_tests::synthetic_rom::{build, Spec};

fn machine(mapper: u16, ram: u8) -> Emulator {
    let mut rom = build(Spec {
        mapper,
        prg_banks16k: 32,
        chr_banks8k: 0,
        prg_ram_byte10: ram,
        ..Spec::default()
    });
    rom[11] = 7;
    for (i, page) in rom[16..].chunks_exact_mut(4096).enumerate() {
        page[0] = i as u8;
    }
    let mut e = Emulator::new();
    e.config.auto_patch = false;
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.load_rom_from_bytes(&rom, "prototype.nes").unwrap();
    assert_eq!(e.cart().data.mapper_number, mapper);
    e
}

#[test]
fn rainbow_512_and_v13_registers() {
    for case in ["m3870_rainbow_512", "m3872_rainbow_v13"] {
        yukines_tests::nes2_spec::assert_case_passes("extended/rainbow_prototypes.json", case);
    }
}

#[test]
fn rainbow_512_latch_is_independent_of_unrom_512_bus_conflicts() {
    let mut prototype = machine(3870, 0);
    let mut unrom = machine(30, 0);
    for e in [&mut prototype, &mut unrom] {
        e.bus_mut().cpu_write(0xC001, 5, 0); // ROM drives zero here.
    }
    assert_eq!(unrom.bus().peek(0x8000), 0);
    assert_eq!(prototype.bus().peek(0x8000), 20);
    let state = prototype.save_state().unwrap();
    let mut restored = machine(3870, 0);
    restored.load_state(&state).unwrap();
    assert_eq!(restored.bus().peek(0x8000), 20);
    restored.reset();
    assert_eq!(restored.bus().peek(0x8000), 0);
}

#[test]
fn v13_retains_top_pages_and_work_ram_across_load() {
    let mut e = machine(3872, 7);
    let bus = e.bus_mut();
    bus.cpu_write(0x4100, 3, 0);
    bus.cpu_write(0x411E, 9, 0);
    assert_eq!(bus.peek(0xE000), 18);
    bus.cpu_write(0x4100, 4, 0);
    bus.cpu_write(0x411F, 13, 0);
    assert_eq!(bus.peek(0xE000), 9);
    assert_eq!(bus.peek(0xF000), 13);
    bus.cpu_write(0x4100, 2, 0);
    bus.cpu_write(0x411E, 6, 0);
    bus.cpu_write(0x411F, 2, 0);
    bus.cpu_write(0x8012, 0xAB, 0);
    let state = e.save_state().unwrap();
    let mut restored = machine(3872, 7);
    restored.load_state(&state).unwrap();
    let bus = restored.bus_mut();
    assert_eq!(bus.peek(0x8012), 0xAB);
    assert_eq!(bus.peek(0xC000), 12);
    assert_eq!(bus.peek(0xE000), 9);
    assert_eq!(bus.peek(0xF000), 13);
    bus.cpu_write(0x4100, 7, 0);
    assert_eq!(bus.peek(0xE000), 6);
    assert_eq!(bus.peek(0xF000), 2);
    restored.soft_reset();
    assert_eq!(restored.bus().peek(0x8000), 120);
}
