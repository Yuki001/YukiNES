//! MMC3 address lines and outer bank wiring.

use yukines_tests::nes2_spec::assert_case_passes;

#[test]
fn m196_a1_select() {
    assert_case_passes("extended/mapper_mmc3_subtypes.json", "m196_a1_select");
}

#[test]
fn m196_a2_select() {
    assert_case_passes("extended/mapper_mmc3_subtypes.json", "m196_a2_select");
}

#[test]
fn m196_mrcm() {
    assert_case_passes("extended/mapper_mmc3_subtypes.json", "m196_mrcm");
}

#[test]
fn m376_nt687_mode() {
    assert_case_passes("extended/mapper_mmc3_subtypes.json", "m376_nt687_mode");
}

#[test]
fn m392_large_menu() {
    assert_case_passes("extended/mapper_mmc3_subtypes.json", "m392_large_menu");
}

#[test]
fn m196_solder_pad_survives_a_fresh_instance() {
    let rom = yukines_tests::synthetic_rom::build(yukines_tests::synthetic_rom::Spec {
        mapper: 196,
        submapper: 3,
        ..Default::default()
    });
    let open = || {
        let mut emu = yukines_core::Emulator::new();
        emu.config.auto_patch = false;
        emu.load_rom_from_bytes(&rom, "mrcm.nes").unwrap();
        emu
    };
    let mut e = open();
    assert!(e.set_dip_switch(0x5a));
    let mut other = open();
    other.load_state(&e.save_state().unwrap()).unwrap();
    assert_eq!(other.bus().peek(0x5fff), 0x5a);
    assert_eq!(other.dip_switch(), 0x5a);
}

#[test]
fn m196_ax5202p_soft_and_irq() {
    assert_case_passes(
        "extended/mapper_mmc3_subtypes.json",
        "m196_ax5202p_soft_and_irq",
    );
}

#[test]
fn ax5202p_keeps_the_pending_reload_and_a12_filter_across_states() {
    use yukines_core::Emulator;
    use yukines_tests::synthetic_rom::{build, Spec};

    for (id, sub, select) in [
        (196, 1, 2),
        (196, 2, 4),
        (196, 3, 2),
        (376, 1, 1),
        (392, 1, 1),
    ] {
        let rom = build(Spec {
            mapper: id,
            submapper: sub,
            prg_banks16k: 8,
            chr_banks8k: 16,
            ..Spec::default()
        });
        let open = || {
            let mut e = Emulator::new();
            e.config.auto_patch = false;
            e.config.auto_save_battery = false;
            e.config.load_battery_from_disk = false;
            e.load_rom_from_bytes(&rom, "ax5202p.nes").unwrap();
            e
        };
        let clock = |e: &mut Emulator, addr| e.cart_mut().ppu_clock(addr, &Default::default());
        let wait = |e: &mut Emulator, cycles| {
            for _ in 0..cycles {
                e.bus_mut().tick_cart();
            }
        };
        let mut e = open();
        e.bus_mut().cpu_write(0xC000, 1, 0);
        e.bus_mut().cpu_write(0xC000 | select, 0, 0);
        e.bus_mut().cpu_write(0xE000 | select, 0, 0);
        // The request has not crossed into the PPU clock domain yet.
        let mut other = open();
        other.load_state(&e.save_state().unwrap()).unwrap();
        clock(&mut other, 0);
        clock(&mut other, 0x1000);
        assert!(!other.cart().irq_line());
        wait(&mut other, 1);
        e.load_state(&other.save_state().unwrap()).unwrap();
        clock(&mut e, 0);
        wait(&mut e, 1);
        clock(&mut e, 0x1000);
        assert!(!e.cart().irq_line());
        clock(&mut e, 0);
        wait(&mut e, 3);
        clock(&mut e, 0x1000);
        assert!(e.cart().irq_line(), "{id}.{sub} missed the qualified edge");
        e.bus_mut().cpu_write(0xE000, 0, 0);
        assert!(!e.cart().irq_line());

        e.bus_mut().cpu_write(0xC000, 0, 0);
        e.bus_mut().cpu_write(0xE000 | select, 0, 0);
        clock(&mut e, 0);
        wait(&mut e, 3);
        clock(&mut e, 0x1000);
        assert!(
            !e.cart().irq_line(),
            "a zero to zero reload is not a transition"
        );
    }
}
