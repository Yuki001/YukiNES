//! Legacy Sharp MMC3 multicarts and TR1ROM.

use yukines_tests::nes2_spec::assert_case_passes;

#[test]
fn m745_jy014() {
    assert_case_passes("extended/mapper_legacy_mmc3.json", "m745_jy014");
}

#[test]
fn m747_k3022() {
    assert_case_passes("extended/mapper_legacy_mmc3.json", "m747_k3022");
}

#[test]
fn m750_fc53a() {
    assert_case_passes("extended/mapper_legacy_mmc3.json", "m750_fc53a");
}

#[test]
fn m753_diode() {
    assert_case_passes("extended/mapper_legacy_mmc3.json", "m753_diode");
}

#[test]
fn m755_et149() {
    assert_case_passes("extended/mapper_legacy_mmc3.json", "m755_et149");
}

#[test]
fn m757_top_ten() {
    assert_case_passes("extended/mapper_legacy_mmc3.json", "m757_top_ten");
}

#[test]
fn m758_t227() {
    assert_case_passes("extended/mapper_legacy_mmc3.json", "m758_t227");
}

#[test]
fn m760_tr1rom() {
    assert_case_passes("extended/mapper_legacy_mmc3.json", "m760_tr1rom");
}

#[test]
fn m760_irq_a12() {
    assert_case_passes("extended/mapper_legacy_mmc3.json", "m760_irq_a12");
}

#[test]
fn m765_820315c() {
    assert_case_passes("extended/mapper_legacy_mmc3.json", "m765_820315c");
}

#[test]
fn tr1rom_save_mid_a12_filter_restores_extra_window_and_irq_phase() {
    use yukines_core::Emulator;
    use yukines_tests::synthetic_rom::{build, Spec};
    let mut rom = build(Spec {
        mapper: 760,
        prg_banks16k: 16,
        chr_banks8k: 32,
        ..Spec::default()
    });
    rom[14] = 1;
    rom.extend_from_slice(&[0x21; 4096]);
    let open = || {
        let mut emu = Emulator::new();
        emu.config.auto_patch = false;
        emu.config.auto_save_battery = false;
        emu.config.load_battery_from_disk = false;
        emu.load_rom_from_bytes(&rom, "tr1rom.nes").unwrap();
        emu
    };
    let mut src = open();
    for (addr, value) in [(0x5fff, 0xac), (0xc000, 1), (0xc001, 0), (0xe001, 0)] {
        src.bus_mut().cpu_write(addr, value, 0);
    }
    src.cart_mut().ppu_clock(0x1000, &Default::default());
    src.bus_mut().tick_cart();
    let mut dst = open();
    assert_eq!(dst.bus().peek(0x5fff), 0x21);
    dst.load_state(&src.save_state().unwrap()).unwrap();
    assert_eq!(dst.bus().peek(0x5fff), 0xac);
    dst.bus_mut().tick_cart();
    dst.cart_mut().ppu_clock(0x1000, &Default::default());
    assert!(!dst.cart().irq_line());
    for _ in 0..3 {
        dst.bus_mut().tick_cart();
    }
    dst.cart_mut().ppu_clock(0x1000, &Default::default());
    assert!(dst.cart().irq_line());
    dst.reset();
    assert_eq!(dst.bus().peek(0x5fff), 0x21);
    assert!(!dst.cart().irq_line());
}
