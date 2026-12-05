//! Machine region/timing mode and the clock constants
//! that follow from it.

/// Region/timing mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Machine {
    /// NTSC: 1.7897725 MHz CPU, 3.0 PPU/CPU, 262 scanlines, 60.0988 fps.
    #[default]
    Ntsc,
    /// PAL: 1.662607 MHz CPU, 3.2 PPU/CPU, 312 scanlines, PAL APU tables, 50.007 fps.
    Pal,
    /// Dendy: 1.7734475 MHz CPU, 3.0 PPU/CPU, 312 scanlines (vblank NMI at 291),
    /// NTSC APU tables, 50.007 fps.
    Dendy,
}

/// NTSC CPU clock in Hz (1789772.5).
pub const NTSC_CPU_RATE: f64 = 1_789_772.5;
/// PAL CPU clock in Hz (1662607).
pub const PAL_CPU_RATE: f64 = 1_662_607.0;
/// Dendy CPU clock in Hz (1773447.5).
pub const DENDY_CPU_RATE: f64 = 1_773_447.5;

/// NTSC frame rate.
pub const NTSC_FPS: f64 = 60.0988;
/// PAL/Dendy frame rate.
pub const PAL_FPS: f64 = 50.007;

impl Machine {
    /// CPU clock rate in Hz.
    #[inline]
    pub fn cpu_rate(self) -> f64 {
        match self {
            Machine::Ntsc => NTSC_CPU_RATE,
            Machine::Pal => PAL_CPU_RATE,
            Machine::Dendy => DENDY_CPU_RATE,
        }
    }

    /// PPU dots per CPU cycle numerator/denominator: 3/1 for NTSC and Dendy,
    /// 16/5 (= 3.2) for PAL.
    #[inline]
    pub fn dots_per_cpu_cycle(self) -> (u32, u32) {
        match self {
            Machine::Pal => (16, 5),
            _ => (3, 1),
        }
    }

    /// Scanlines per frame: 262 for NTSC, 312 for PAL and Dendy.
    #[inline]
    pub fn scanlines(self) -> u32 {
        match self {
            Machine::Ntsc => 262,
            _ => 312,
        }
    }

    /// Nominal frame rate.
    #[inline]
    pub fn frame_rate(self) -> f64 {
        match self {
            Machine::Ntsc => NTSC_FPS,
            _ => PAL_FPS,
        }
    }

    /// True for PAL timing (the only 3.2 dots/cycle machine).
    #[inline]
    pub fn is_pal(self) -> bool {
        matches!(self, Machine::Pal)
    }
}
