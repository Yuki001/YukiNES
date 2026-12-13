#![allow(non_snake_case)]

//! MMC3 / MMC6 ROM suites (P4/T11): the three blargg `mmc3` carts, the
//! alternate-die `mmc3_alt` set, the `mmc3_irq_tests` set and the
//! expected-fail guard for the rev-B IRQ quirk.

use yukines_core::Emulator;
use yukines_tests::{blargg, console, testrom_path};

fn assert_revision_a(emu: &mut Emulator) {
    let core = emu.machine.as_mut().expect("machine loaded");
    let mapper = &mut core.bus.cart.mapper;
    mapper.set_mmc6_mode(true);
}

fn mmc3_test(name: &str) {
    blargg::assert_pass(&testrom_path(&format!("mmc3/{name}.nes")), 1000);
}

#[test]
fn test_passes__name_1_clocking() {
    mmc3_test("1-clocking");
}

#[test]
fn test_passes__name_2_details() {
    mmc3_test("2-details");
}

#[test]
fn test_passes__name_3_a12_clocking() {
    mmc3_test("3-A12_clocking");
}

#[test]
fn test_passes__name_4_scanline_timing() {
    mmc3_test("4-scanline_timing");
}

#[test]
fn test_passes__name_5_mmc3() {
    mmc3_test("5-MMC3");
}

#[test]
fn mmc6_rev_a_passes_in_mmc6_mode() {
    // 6-MMC6 tests the alternate MMC6 / MMC3-rev-A IRQ behaviour, which is
    // mutually exclusive with rev-B. With nes20db upgrading the ROM to real
    // MMC6 hardware (submapper 1), $6000-$6FFF is unmapped so the result is
    // read from the PPU nametable console.
    let rom = testrom_path("mmc3/6-MMC6.nes");
    let text = yukines_tests::aprnes::run(&rom, 1000, |_, _| {}, assert_revision_a).console;
    let lower = text.to_lowercase();
    assert!(
        lower.contains("passed") && !lower.contains("failed"),
        "6-MMC6: console=\n{text}"
    );
}

fn mmc3_test2(name: &str) {
    blargg::assert_pass(&testrom_path(&format!("mmc3_alt/{name}.nes")), 1000);
}

#[test]
fn mmc3_test2__name_mmc3t2_1_clocking() {
    mmc3_test2("mmc3t2_1-clocking");
}

#[test]
fn mmc3_test2__name_mmc3t2_2_details() {
    mmc3_test2("mmc3t2_2-details");
}

#[test]
fn mmc3_test2__name_mmc3t2_3_a12_clocking() {
    mmc3_test2("mmc3t2_3-A12_clocking");
}

#[test]
fn mmc3_test2__name_mmc3t2_4_scanline_timing() {
    mmc3_test2("mmc3t2_4-scanline_timing");
}

#[test]
fn mmc3_test2__name_mmc3t2_5_mmc3() {
    mmc3_test2("mmc3t2_5-MMC3");
}

#[test]
fn mmc3_alt_uses_cartridge_revision_without_a_manual_override() {
    // The cartridge database selects mapper 4.4 (NEC). A natural zero
    // counter reload must not retrigger the IRQ on this die.
    mmc3_test2("6-MMC3_alt");
}

#[test]
fn mmc3_alt_expected_fail_on_rev_b() {
    // 6-MMC3_alt expects the ALTERNATE MMC3 die revision (some MMC3B chips,
    // e.g. Crystalis): reload-to-0 after a natural 0 must NOT set IRQ.
    // Standard rev B (like Super Mario Bros. 3) DOES set IRQ there, so this
    // ROM must fail #2 on a rev-B machine.
    let result = blargg::run(
        &testrom_path("mmc3_alt/6-MMC3_alt.nes"),
        1000,
        blargg::MAX_WALL_SECS,
        |emu| {
            assert_eq!(emu.cart().data.submapper, 4);
            emu.cart_mut().mapper.set_mmc6_mode(false);
        },
    );
    assert_eq!(2, result.code);
    assert!(
        result.message.contains("reloading to 0"),
        "message was {:?}",
        result.message
    );
}

fn mmc3_irq_test(name: &str, revision_a: bool) {
    let rom = testrom_path(&format!("mmc3_irq_tests/{name}.nes"));
    let text = yukines_tests::aprnes::run(
        &rom,
        1200,
        |_, _| {},
        |emu| {
            if revision_a {
                assert_revision_a(emu);
            }
        },
    )
    .console;
    let lower = text.to_lowercase();
    assert!(
        (lower.contains("passed") || lower.contains("all tests complete"))
            && !lower.contains("failed"),
        "{name}: console=\n{text}"
    );
}

#[test]
fn mmc3_irq_test_passes__name_1_clocking_revisiona_false() {
    mmc3_irq_test("1.Clocking", false);
}

#[test]
fn mmc3_irq_test_passes__name_2_details_revisiona_false() {
    mmc3_irq_test("2.Details", false);
}

#[test]
fn mmc3_irq_test_passes__name_3_a12_clocking_revisiona_false() {
    mmc3_irq_test("3.A12_clocking", false);
}

#[test]
fn mmc3_irq_test_passes__name_4_scanline_timing_revisiona_false() {
    mmc3_irq_test("4.Scanline_timing", false);
}

#[test]
fn mmc3_irq_test_passes__name_5_mmc3_rev_a_revisiona_true() {
    mmc3_irq_test("5.MMC3_rev_A", true);
}

#[test]
fn mmc3_irq_test_passes__name_6_mmc3_rev_b_revisiona_false() {
    mmc3_irq_test("6.MMC3_rev_B", false);
}

// Keep the console helper referenced for documentation of the protocol used by
// `mmc3_irq_tests`.
#[allow(dead_code)]
fn _console_protocol_is_shared(emu: &Emulator) -> String {
    console::read_console(emu)
}
