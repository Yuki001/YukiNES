//! Discrete and VRC legacy boards.

use yukines_tests::nes2_spec::assert_case_passes;

#[test]
fn m740_n80() {
    assert_case_passes("extended/mapper_legacy_latches.json", "m740_n80");
}

#[test]
fn m741_9052() {
    assert_case_passes("extended/mapper_legacy_latches.json", "m741_9052");
}

#[test]
fn m742_fc40() {
    assert_case_passes("extended/mapper_legacy_latches.json", "m742_fc40");
}

#[test]
fn m743_hn02() {
    assert_case_passes("extended/mapper_legacy_latches.json", "m743_hn02");
}

#[test]
fn m744_et81() {
    assert_case_passes("extended/mapper_legacy_latches.json", "m744_et81");
}

#[test]
fn m746_et82() {
    assert_case_passes("extended/mapper_legacy_latches.json", "m746_et82");
}

#[test]
fn m748_k3069() {
    assert_case_passes("extended/mapper_legacy_latches.json", "m748_k3069");
}

#[test]
fn m749_st32() {
    assert_case_passes("extended/mapper_legacy_latches.json", "m749_st32");
}

#[test]
fn m751_t215() {
    assert_case_passes("extended/mapper_legacy_latches.json", "m751_t215");
}

#[test]
fn m756_rocky_serial() {
    assert_case_passes("extended/mapper_legacy_latches.json", "m756_rocky_serial");
}

#[test]
fn m759_5068() {
    assert_case_passes("extended/mapper_legacy_latches.json", "m759_5068");
}

#[test]
fn m763_bsn032() {
    assert_case_passes("extended/mapper_legacy_latches.json", "m763_bsn032");
}

#[test]
fn m764_43236() {
    assert_case_passes("extended/mapper_legacy_latches.json", "m764_43236");
}

#[test]
fn rocky_restores_the_shift_register_and_clock_level_mid_command() {
    use yukines_core::Emulator;
    use yukines_tests::synthetic_rom::{build, Spec};
    let rom = build(Spec {
        mapper: 756,
        prg_banks16k: 8,
        chr_banks8k: 0,
        ..Spec::default()
    });
    let open = || {
        let mut e = Emulator::new();
        e.config.auto_patch = false;
        e.config.auto_save_battery = false;
        e.config.load_battery_from_disk = false;
        e.load_rom_from_bytes(&rom, "rocky.nes").unwrap();
        e
    };
    let mut e = open();
    e.bus_mut().cpu_write(0xC000, 5, 0);
    let mut other = open();
    other.load_state(&e.save_state().unwrap()).unwrap();
    // 16 KiB banks contain two adjacent 8 KiB tags.
    for (v, bank) in [(4, 4), (0, 4), (4, 2), (1, 2), (5, 5)] {
        other.bus_mut().cpu_write(0xC000, v, 0);
        assert_eq!(other.bus().peek(0x8000), bank * 2);
        assert_eq!(other.bus().peek(0xC000), 14);
    }
    other.soft_reset();
    other.bus_mut().cpu_write(0xC000, 5, 0);
    assert_eq!(other.bus().peek(0x8000), 0);
    other.reset();
    other.bus_mut().cpu_write(0xC000, 5, 0);
    assert_eq!(other.bus().peek(0x8000), 8);
}
