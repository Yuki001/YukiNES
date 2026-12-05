/// One complete host input snapshot, submitted once per emulated frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameInput {
    pub pad: [u8; 4],
    pub mic_active: bool,
    /// Zapper trigger, Arkanoid button, Oeka click or HyperShot fire.
    pub pointer_trigger: bool,
    pub pointer_x: i32,
    pub pointer_y: i32,
    /// Explicit Family Trainer bits; `0xFFFF` derives them from P1/P2.
    pub family_trainer_bits: u16,
}

impl Default for FrameInput {
    fn default() -> Self {
        Self {
            pad: [0; 4],
            mic_active: false,
            pointer_trigger: false,
            pointer_x: -1,
            pointer_y: -1,
            family_trainer_bits: 0xFFFF,
        }
    }
}
