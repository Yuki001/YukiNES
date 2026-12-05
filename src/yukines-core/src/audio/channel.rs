//! Mixer channel identifiers and expansion-audio calibration constants.

/// Mixer channels. Expansion chips are grouped by chip; individual
/// oscillators inside a chip keep their hardware-relative balance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
#[repr(usize)]
pub enum AudioChannel {
    #[default]
    Pulse1 = 0,
    Pulse2 = 1,
    Triangle = 2,
    Noise = 3,
    Dmc = 4,
    Fds = 5,
    Mmc5 = 6,
    Vrc6 = 7,
    Vrc7 = 8,
    Namco163 = 9,
    Sunsoft5B = 10,
    StudyBox = 11,
    TaikeeAdpcm = 12,
    /// Number of mixer channels (not a real channel).
    Count = 13,
}

impl AudioChannel {
    /// Number of real mixer channels.
    pub const COUNT: usize = 13;

    /// All real channels in mixer order.
    pub const ALL: [AudioChannel; Self::COUNT] = [
        AudioChannel::Pulse1,
        AudioChannel::Pulse2,
        AudioChannel::Triangle,
        AudioChannel::Noise,
        AudioChannel::Dmc,
        AudioChannel::Fds,
        AudioChannel::Mmc5,
        AudioChannel::Vrc6,
        AudioChannel::Vrc7,
        AudioChannel::Namco163,
        AudioChannel::Sunsoft5B,
        AudioChannel::StudyBox,
        AudioChannel::TaikeeAdpcm,
    ];

    /// Index into the mixer gain table.
    #[inline]
    pub fn index(self) -> usize {
        self as usize
    }
}

impl From<usize> for AudioChannel {
    fn from(v: usize) -> Self {
        match v {
            0 => AudioChannel::Pulse1,
            1 => AudioChannel::Pulse2,
            2 => AudioChannel::Triangle,
            3 => AudioChannel::Noise,
            4 => AudioChannel::Dmc,
            5 => AudioChannel::Fds,
            6 => AudioChannel::Mmc5,
            7 => AudioChannel::Vrc6,
            8 => AudioChannel::Vrc7,
            9 => AudioChannel::Namco163,
            10 => AudioChannel::Sunsoft5B,
            11 => AudioChannel::StudyBox,
            12 => AudioChannel::TaikeeAdpcm,
            _ => AudioChannel::Count,
        }
    }
}

/// Hardware-level expansion-audio calibration in the APU mixer's native scale.
///
/// A full-volume expansion pulse is compared by AC RMS/peak-to-peak against one
/// full-volume 2A03 pulse. User volume is applied separately by the APU.
pub mod calibration {
    /// FDS mixer coefficient is 20 in a 5000-unit APU range;
    /// converted to this mixer's doubled native voltage scale.
    pub const FDS_STEP: f32 = 20.0 / 5000.0 * 2.0;
    /// The APU mixer maps its unipolar DAC voltage to a doubled output range.
    pub const APU_PULSE_FULL_SCALE: f32 = 0.2976319;

    /// NESdev/real-cartridge measurements: VRC6 and MMC5 pulse ~= one APU pulse.
    pub const PULSE_STEP: f32 = APU_PULSE_FULL_SCALE / 15.0;

    /// MMC5 PCM uses the APU DMC's approximate transfer at value 127; values
    /// 128..255 provide the documented second half of the 8-bit range.
    pub const MMC5_PCM_STEP: f32 = 0.009342428;

    /// N163 cartridge boards differ substantially. Default is the 6x compromise
    /// used by NSFPlay; NES 2.0 mapper-19 submappers 3/4/5 select measured tiers.
    pub const N163_DEFAULT_STEP: f32 = 0.007936851; // 15.56 dB
    /// Mapper 19 submapper 3 (12.0 dB).
    pub const N163_SUBMAPPER3_STEP: f32 = 0.005266195;
    /// Mapper 19 submapper 4 (16.5 dB).
    pub const N163_SUBMAPPER4_STEP: f32 = 0.008_840_91;
    /// Mapper 19 submapper 5 (18.75 dB).
    pub const N163_SUBMAPPER5_STEP: f32 = 0.011455049;

    /// Gimmick!: volume-register 12 measured 1.3 dB below a full APU pulse.
    /// The DAC table value at volume 12 is 90.
    pub const SUNSOFT5B_STEP: f32 = 0.002847325;

    /// Lagrange Point: Rainwarrior's db_vrc7 test measures about +11 dB RMS.
    /// This coefficient matches that custom test patch with the emu2413 output.
    pub const VRC7_STEP: f32 = 0.000322188;
}
