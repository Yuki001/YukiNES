//! VRC7 cartridge amplifier, between the six-voice OPLL sum and the APU mixer.
use super::opll::Opll;
use crate::Machine;

/// Post-filter calibration for the full-feedback db_vrc7 patch (+11.3 dB RMS).
pub const BOARD_STEP: f32 = 0.000_294_754;

/// Advance one native 49,716 Hz sample. The held output is also the one-pole
/// memory, so a legacy unfiltered sample is a valid initial condition.
pub fn filter(previous: i32, input: i16) -> i32 {
    // A full sine peaks near 2048. Two voices flatten the negative crest
    // first, three flatten both. The knee has unit slope at the join and
    // approaches the rail asymptotically, without a hard discontinuity.
    let x = f64::from(input);
    let knee = if x < 0.0 { 3584.0 } else { 4608.0 };
    let over = x.abs() - knee;
    let clipped = if over > 0.0 {
        (knee + 512.0 * over / (512.0 + over)).copysign(x)
    } else {
        x
    };
    // Estimated 6 kHz RC pole, alpha = 1 - exp(-2*pi*6000/49716).
    let last = f64::from(previous);
    (last + 0.531_532_86 * (clipped - last)).round() as i32
}

pub(crate) fn clock(opll: &mut Opll, timer: &mut f64, held: &mut i32, machine: Machine) {
    let period = machine.cpu_rate() / 49_716.0;
    *timer += 1.0;
    if *timer >= period {
        *timer -= period;
        *held = filter(*held, opll.calc());
    }
}
