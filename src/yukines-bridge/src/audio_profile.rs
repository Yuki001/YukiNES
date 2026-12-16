//! Console output characteristics shared by playback hosts.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    pub label: &'static str,
    pub cutoff: u32,
    pub expansion_percent: u16,
}

// Approximate output paths. Zero cutoff bypasses the extra low-pass stage.
pub const PROFILES: [Profile; 5] = [
    Profile {
        label: "default",
        cutoff: 0,
        expansion_percent: 100,
    },
    Profile {
        label: "rf",
        cutoff: 3183,
        expansion_percent: 75,
    },
    Profile {
        label: "rp2a03g",
        cutoff: 4800,
        expansion_percent: 80,
    },
    Profile {
        label: "av",
        cutoff: 15392,
        expansion_percent: 133,
    },
    Profile {
        label: "twin",
        cutoff: 10000,
        expansion_percent: 80,
    },
];

/// Coefficient of a one-pole low-pass filter at the host sample rate.
pub fn low_pass(hz: f32, rate: f32) -> f32 {
    1.0 - (-std::f32::consts::TAU * hz / rate).exp()
}
