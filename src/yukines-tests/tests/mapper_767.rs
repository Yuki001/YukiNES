//! Ling Tong and the fixed conversion test layout.

use yukines_tests::nes2_spec::assert_case_passes;

#[test]
fn m767_ling_tong() {
    assert_case_passes("extended/mapper_767.json", "m767_ling_tong");
}

#[test]
fn m767_ling_tong_mixed_chr() {
    assert_case_passes("extended/mapper_767.json", "m767_ling_tong_mixed_chr");
}

#[test]
fn m767_fds_test() {
    assert_case_passes("extended/mapper_767.json", "m767_fds_test");
}

#[test]
fn m767_fds_chr_ram() {
    assert_case_passes("extended/mapper_767.json", "m767_fds_chr_ram");
}

#[test]
fn split_chr_follows_real_nametable_fetches_and_survives_state_reload() {
    use yukines_core::Emulator;
    use yukines_tests::synthetic_rom::{build, Spec};
    let mut rom = build(Spec {
        mapper: 767,
        prg_banks16k: 2,
        chr_banks8k: 0,
        prg_ram_byte10: 10,
        ..Spec::default()
    });
    rom[11] = 9;
    let create = || {
        let mut emu = Emulator::new();
        emu.config.auto_patch = false;
        emu.config.auto_save_battery = false;
        emu.config.load_battery_from_disk = false;
        emu.load_rom_from_bytes(&rom, "lingtong.nes").unwrap();
        emu
    };
    let fetch = |emu: &mut Emulator, addr: u16| {
        for _ in 0..8 {
            emu.bus_mut().tick_ppu();
        }
        emu.bus_mut().cpu_write(0x2006, (addr >> 8) as u8, 1);
        emu.bus_mut().cpu_write(0x2006, addr as u8, 2);
        emu.bus_mut().ppu.commit_pending_v();
        let _ = emu.bus_mut().cpu_read(0x2007, 3);
    };
    let read = |emu: &mut Emulator| emu.cart_mut().ppu_read(0x1456, &Default::default());
    let mut e = create();
    for i in 0..4 {
        e.bus_mut().cpu_write(0x5388, i, 0);
        e.cart_mut()
            .ppu_write(0x1456, 0xA0 + i, &Default::default());
    }
    e.bus_mut().cpu_write(0x5300, 0x80, 0);
    let _ = e.bus().peek_nametable(0x2000);
    assert_eq!(read(&mut e), 0xA3);
    fetch(&mut e, 0x2101);
    assert_eq!(read(&mut e), 0xA3);
    for i in [3u16, 1, 0, 2] {
        fetch(&mut e, 0x2400 + i * 256);
        assert_eq!(read(&mut e), 0xA0 + i as u8);
    }
    let mut restored = create();
    restored.load_state(&e.save_state().unwrap()).unwrap();
    assert_eq!(read(&mut restored), 0xA2);
    assert_eq!(restored.bus().peek(0x5388), 3);
    restored
        .cart_mut()
        .ppu_write(0x1456, 0xCC, &Default::default());
    assert_eq!(read(&mut restored), 0xCC);
    fetch(&mut restored, 0x2200);
    assert_eq!(read(&mut restored), 0xA2);
    restored.bus_mut().cpu_write(0x5300, 0, 0);
    assert_eq!(read(&mut restored), 0xCC);
    fetch(&mut restored, 0x2200);
    assert_eq!(read(&mut restored), 0xCC);
}
