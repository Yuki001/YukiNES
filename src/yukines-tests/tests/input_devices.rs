//! Input subsystem unit tests (P2/T04): joypad shift model, Arkanoid latch,
//! Zapper light detection, expansion-port devices and the Four Score protocol.

use yukines_core::input::{
    Arkanoid, BandaiHyperShot, Controller, ControllerMode, FamilyTrainerMat, InputPorts,
    OekaKidsTablet, Zapper,
};
use yukines_core::rom::CartData;
use yukines_core::savestate::{StateReader, StateWriter};

static BLACK_FB: [u32; 256 * 240] = [0xFF00_0000; 256 * 240];

#[test]
fn controller_shift_model_matches_tricnes() {
    let mut pad = Controller::default();
    pad.set_buttons(0b0000_0001); // A pressed
    pad.latch_shift(); // reverse bits -> 0x80
    assert_eq!(pad.shift_register, 0x80);

    // first read returns the A bit and arms the 2-cycle counter
    assert_eq!(pad.read(0xE0), 0xE1);
    // the register has not shifted yet: consecutive read returns the same bit
    assert_eq!(pad.read(0xE0), 0xE1);
    pad.latch_shift();
    assert_eq!(pad.read(0x00), 0x01);

    // two shift ticks move the register and start feeding 1s
    pad.shift_tick();
    assert_eq!(pad.shift_register, 0x80);
    pad.shift_tick();
    assert_eq!(pad.shift_register, 0x01);
}

#[test]
fn controller_peek_bit_reads_live_state_without_shifting() {
    let mut pad = Controller::default();
    pad.set_buttons(0b1000_0000);
    assert_eq!(pad.peek_bit(7), 1);
    assert_eq!(pad.peek_bit(0), 0);
    assert_eq!(pad.peek_bit(99), 1); // indices clamp to 0..7
    assert_eq!(pad.shift_register, 0, "peek must not touch the shift register");
}

#[test]
fn controller_state_roundtrip_preserves_layout() {
    let mut pad = Controller::default();
    pad.set_buttons(0x5A);
    pad.latch_shift();
    pad.read(0);
    let mut w = StateWriter::new();
    pad.save_state(&mut w);
    let bytes = w.into_bytes();
    // bool + byte + i32 + byte + i32
    assert_eq!(bytes.len(), 1 + 1 + 4 + 1 + 4);

    let mut restored = Controller::default();
    let mut r = StateReader::new(&bytes);
    restored.load_state(&mut r).unwrap();
    assert_eq!(restored.live_state(), 0x5A);
    assert_eq!(restored.shift_register, pad.shift_register);
    assert_eq!(restored.shift_counter, pad.shift_counter);
}

#[test]
fn arkanoid_latches_on_strobe_falling_edge() {
    let mut paddle = Arkanoid::default();
    // initial rdx = ~98
    assert_eq!(paddle.read(0), 0x10);
    paddle.aim_x = 255;
    paddle.button = true;
    paddle.write_strobe(1);
    paddle.write_strobe(0); // falling edge latches
    let first = paddle.read(0xE0);
    // button bit set, upper open-bus bits preserved
    assert_eq!(first & 0x08, 0x08);
    assert_eq!(first & 0xE0, 0xE0);
}

#[test]
fn zapper_detects_only_bright_pixels_above_the_scanline() {
    let zapper = Zapper::new(10, 10, false);
    assert!(!zapper.light_detected(239, &BLACK_FB));
    assert_eq!(zapper.read(0, 239, &BLACK_FB), 0x18);

    let mut fb = BLACK_FB;
    fb[10 * 256 + 10] = 0xFFFF_FFFF;
    assert!(zapper.light_detected(239, &fb));
    assert_eq!(zapper.read(0, 239, &fb), 0x08);

    // a scanline above the aim point has not drawn those pixels yet
    assert!(!zapper.light_detected(5, &fb));
    // out-of-range aim points never detect light
    let off = Zapper::new(-1, 10, false);
    assert!(!off.light_detected(239, &fb));

    let mut triggered = zapper.clone();
    triggered.trigger = true;
    assert_eq!(triggered.read(0, 239, &fb), 0x00);
}

#[test]
fn oeka_tablet_reports_shift_and_strobe_states() {
    let mut tablet = OekaKidsTablet::new();
    assert_eq!(tablet.read_4017(), 0);
    tablet.write(1); // strobe on, shift off
    assert_eq!(tablet.read_4017(), 0x04);
    tablet.write(3); // strobe + shift
    assert_eq!(tablet.read_4017(), 0x08);
}

#[test]
fn family_trainer_side_b_reverses_columns() {
    let mut side_a = FamilyTrainerMat::new(false);
    side_a.set_buttons(0b0000_0001);
    side_a.write(3); // scan the top row only
    assert_eq!(side_a.read_4017(), 0x0E);

    let mut side_b = FamilyTrainerMat::new(true);
    side_b.set_buttons(0b0000_0001);
    side_b.write(3);
    assert_eq!(side_b.read_4017(), 0x1C);
}

#[test]
fn hyper_shot_serialises_pad_bits_and_gun() {
    let mut hyper = BandaiHyperShot::default();
    hyper.set_buttons(0b0000_0001);
    hyper.write(1);
    hyper.write(0);
    // bit 1 carries the pad stream
    assert_eq!(hyper.read_4016(0xE0) & 0xE2, 0xE2);
    hyper.set_aim_x(10);
    hyper.set_aim_y(10);
    hyper.fire = true;
    assert_eq!(hyper.read_4017(239, &BLACK_FB), 0x18);
}

#[test]
fn standard_port_uses_open_bus_upper_bits() {
    let mut inputs = InputPorts::new();
    inputs.set_buttons(0, 0b0000_0001);
    inputs.write_strobe(1); // strobe high latches on the APU GET cycle
    inputs.process_controller_strobe();
    inputs.write_strobe(0);
    let value = inputs.read_4016(0xE0, &CartData::default(), 240, &BLACK_FB);
    assert_eq!(value, 0xE1);
}

#[test]
fn vs_system_masks_controller_to_one_bit_and_adds_coin() {
    let cart = CartData {
        console_type: 1,
        ..CartData::default()
    };
    let mut inputs = InputPorts::new();
    inputs.set_buttons(0, 0b1111_1111);
    inputs.vs_coin = true;
    inputs.write_strobe(1);
    inputs.process_controller_strobe();
    inputs.write_strobe(0);
    let value = inputs.read_4016(0xE0, &cart, 240, &BLACK_FB);
    // Only D0 (shift bit) and D5 (coin) survive; the upper open-bus bits are masked.
    assert_eq!(value & !0x20, 0x01);
    assert_eq!(value & 0x20, 0x20);
}

#[test]
fn four_score_sequence_exposes_signature_and_pads() {
    let mut inputs = InputPorts::new();
    inputs.controller_mode = ControllerMode::FourScore;
    inputs.set_buttons(0, 0b0000_0001);
    inputs.set_buttons(2, 0b0000_0010);

    let mut port1 = Vec::new();
    for _ in 0..25 {
        port1.push(inputs.read_4016(0xE0, &CartData::default(), 240, &BLACK_FB));
    }
    // reads 0..7 = pad 1, 8..15 = pad 3, 16..23 = signature $10, then $01.
    assert_eq!(port1[0], 0xE1);
    assert_eq!(port1[8], 0xE0);
    assert_eq!(port1[9], 0xE1);
    // $10 has its single set bit at index 19 of the sequence.
    assert_eq!(port1[19], 0xE1);
    assert_eq!(port1[24], 0xE1);
    assert_eq!(port1[24] & 0xE0, 0xE0);
}
