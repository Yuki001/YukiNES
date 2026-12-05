#![allow(non_snake_case)]

//! Additional hardware accuracy ROM suites: APU mixer, read_joy3, cpu_test5,
//! vbl_nmi_timing and the PPU read buffer test.

use yukines_tests::{aprnes, blargg, testrom_path};

fn mixer(name: &str) {
    // Asserts the `$6000` test protocol status code is 0.
    blargg::assert_pass(&testrom_path(&format!("apu_mixer/{name}.nes")), 3000);
}

#[test]
fn mixer_test_completes_successfully__name_dmc() {
    mixer("dmc");
}

#[test]
fn mixer_test_completes_successfully__name_noise() {
    mixer("noise");
}

#[test]
fn mixer_test_completes_successfully__name_square() {
    mixer("square");
}

#[test]
fn mixer_test_completes_successfully__name_triangle() {
    mixer("triangle");
}

#[test]
fn comprehensive_read_buffer_test_passes() {
    blargg::assert_pass(&testrom_path("ppu_read_buffer/test_ppu_read_buffer.nes"), 3600);
}

#[test]
fn aggregate_instruction_test_passes__name_cpu_maxframes_1400() {
    aprnes::assert_passed(&testrom_path("cpu_test5/cpu.nes"), 1400);
}

#[test]
fn aggregate_instruction_test_passes__name_official_maxframes_1000() {
    aprnes::assert_passed(&testrom_path("cpu_test5/official.nes"), 1000);
}

fn vbl_nmi_timing(name: &str) {
    aprnes::assert_passed(&testrom_path(&format!("vbl_nmi_timing/{name}.nes")), 1200);
}

#[test]
fn timing_test_passes__name_1_frame_basics() {
    vbl_nmi_timing("1.frame_basics");
}

#[test]
fn timing_test_passes__name_2_vbl_timing() {
    vbl_nmi_timing("2.vbl_timing");
}

#[test]
fn timing_test_passes__name_3_even_odd_frames() {
    vbl_nmi_timing("3.even_odd_frames");
}

#[test]
fn timing_test_passes__name_4_vbl_clear_timing() {
    vbl_nmi_timing("4.vbl_clear_timing");
}

#[test]
fn timing_test_passes__name_5_nmi_suppression() {
    vbl_nmi_timing("5.nmi_suppression");
}

#[test]
fn timing_test_passes__name_6_nmi_disable() {
    vbl_nmi_timing("6.nmi_disable");
}

#[test]
fn timing_test_passes__name_7_nmi_timing() {
    vbl_nmi_timing("7.nmi_timing");
}

#[test]
fn error_counter_stays_at_zero__name_count_errors() {
    let outcome = aprnes::run(&testrom_path("read_joy3/count_errors.nes"), 600, |_, _| {}, |_| {});
    assert_eq!(0, outcome.emulator.bus().peek(0x00F0));
}

#[test]
fn error_counter_stays_at_zero__name_count_errors_fast() {
    let outcome = aprnes::run(
        &testrom_path("read_joy3/count_errors_fast.nes"),
        600,
        |_, _| {},
        |_| {},
    );
    assert_eq!(0, outcome.emulator.bus().peek(0x00F0));
}

#[test]
fn thorough_test_passes() {
    aprnes::assert_passed(&testrom_path("read_joy3/thorough_test.nes"), 1200);
}

#[test]
fn timed_buttons_pass() {
    // one button pressed every two frames for 16 frames
    let events: [(i32, u8); 8] = [
        ((2.0 * 60.0988) as i32, 0x01),
        ((4.0 * 60.0988) as i32, 0x02),
        ((6.0 * 60.0988) as i32, 0x04),
        ((8.0 * 60.0988) as i32, 0x08),
        ((10.0 * 60.0988) as i32, 0x10),
        ((12.0 * 60.0988) as i32, 0x20),
        ((14.0 * 60.0988) as i32, 0x40),
        ((16.0 * 60.0988) as i32, 0x80),
    ];
    let outcome = aprnes::run(
        &testrom_path("read_joy3/test_buttons.nes"),
        1500,
        |emu, frame| {
            let mut buttons = 0u8;
            for (event_frame, button) in events {
                if frame >= event_frame && frame < event_frame + 2 {
                    buttons |= button;
                }
            }
            emu.set_buttons1(buttons);
        },
        |_| {},
    );
    assert!(
        outcome.console.contains("Passed"),
        "test_buttons console=\n{}",
        outcome.console
    );
}
