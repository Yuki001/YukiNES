//! Multicart address decoding and state restoration under the legacy IDs.
use yukines_core::Emulator;
use yukines_tests::nes2_spec::assert_case_passes;
use yukines_tests::synthetic_rom::{build, Spec};

const CASES: &str = "extended/mapper_731_739.json";

#[test]
fn m731_et156() {
    assert_case_passes(CASES, "m731_et156");
}

#[test]
fn m732_w03() {
    assert_case_passes(CASES, "m732_w03");
}

#[test]
fn m733_k3054() {
    assert_case_passes(CASES, "m733_k3054");
}

#[test]
fn m734_fe011() {
    assert_case_passes(CASES, "m734_fe011");
}

#[test]
fn m735_y2() {
    assert_case_passes(CASES, "m735_y2");
}

#[test]
fn m736_ga009() {
    assert_case_passes(CASES, "m736_ga009");
}

#[test]
fn m737_k3011() {
    assert_case_passes(CASES, "m737_k3011");
}

#[test]
fn m738_gn16() {
    assert_case_passes(CASES, "m738_gn16");
}

#[test]
fn m739_hc004() {
    assert_case_passes(CASES, "m739_hc004");
}

fn machine(id: u16) -> Emulator {
    let rom = build(Spec {
        mapper: id,
        prg_banks16k: 64,
        chr_banks8k: 64,
        ..Spec::default()
    });
    let mut e = Emulator::new();
    e.config.auto_patch = false;
    e.load_rom_from_bytes(&rom, "multicart.nes").unwrap();
    e
}

#[test]
fn m737_restores_a_partial_mmc1_write_in_the_selected_game() {
    let mut e = machine(737);
    e.bus_mut().cpu_write(0x6038, 0, 0);
    for (i, bit) in [1, 0, 1, 0, 0].into_iter().enumerate() {
        if i == 2 {
            let saved = e.save_state().unwrap();
            e = machine(737);
            e.load_state(&saved).unwrap();
        }
        e.bus_mut().cpu_write(0xe000, bit, 0);
        e.bus_mut().tick_cart();
        e.bus_mut().tick_cart();
    }
    assert_eq!(e.bus().peek(0x8000), (24 + 5) * 2);
    assert_eq!(e.bus().peek(0xc000), 31 * 2);
}

#[test]
fn legacy_mmc3_restores_the_irq_count_and_resets_both_latches() {
    for id in [733, 735, 736, 738] {
        let mut e = machine(id);
        let initial = [0x8000, 0xc000].map(|a| e.bus().peek(a));
        for (addr, value) in [
            (0x6023, 0),
            (0x8000, 6),
            (0x8001, 9),
            (0xc000, 1),
            (0xc001, 0),
            (0xe001, 0),
            (0x2001, 0x18),
        ] {
            e.bus_mut().cpu_write(addr, value, 0);
        }
        for _ in 0..341 {
            e.bus_mut().tick_ppu();
        }
        assert!(!e.cart().irq_line());
        let saved = e.save_state().unwrap();
        let mut restored = machine(id);
        restored.load_state(&saved).unwrap();
        assert_eq!(e.bus().peek(0x8000), restored.bus().peek(0x8000));
        for _ in 0..341 {
            restored.bus_mut().tick_ppu();
        }
        assert!(restored.cart().irq_line(), "mapper {id}");
        restored.soft_reset();
        assert!(!restored.cart().irq_line());
        assert_eq!([0x8000, 0xc000].map(|a| restored.bus().peek(a)), initial);
    }
}
