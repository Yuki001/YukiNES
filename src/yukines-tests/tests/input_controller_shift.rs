//! Controller shift model regression (P2/T08 gate).

use yukines_core::input::Controller;

#[test]
fn reads_beyond_eight_bits_return_one() {
    let mut pad = Controller::default();
    pad.set_buttons(0x00);
    pad.latch_shift(); // strobe latches the live state into the shift register
    for _ in 0..8 {
        assert_eq!(0, pad.read(0x40) & 1);
        pad.shift_tick(); // the register shifts 2 APU cycles after the read
        pad.shift_tick();
    }
    for _ in 0..8 {
        assert_eq!(1, pad.read(0x40) & 1);
    }
}
