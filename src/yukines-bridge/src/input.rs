use yukines_core::input::KeyboardState;

/// Aim and trigger for a pointer-controlled peripheral.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerInput {
    pub x: i32,
    pub y: i32,
    pub trigger: bool,
}

impl Default for PointerInput {
    fn default() -> Self {
        Self {
            x: -1,
            y: -1,
            trigger: false,
        }
    }
}

/// One complete host input snapshot, submitted once per emulated frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameInput {
    pub pad: [u8; 4],
    /// A, X, L, R in bits 0–3 for ports configured with an SNES controller.
    /// The first eight buttons come from pad (B, Y, Select, Start, directions).
    /// Virtual Boy uses bits 0–5 for right-pad Right/Up, L, R and right-pad Down/Left.
    pub snes_extra: [u8; 2],
    pub mic_active: bool,
    pub keyboard: KeyboardState,
    pub mouse_dx: i32,
    pub mouse_dy: i32,
    pub mouse_left: bool,
    pub mouse_right: bool,
    /// Zapper trigger, Arkanoid button, Oeka click or HyperShot fire.
    pub pointer_trigger: bool,
    pub pointer_x: i32,
    pub pointer_y: i32,
    /// Separate aim and trigger when a second Zapper or Vaus is connected.
    pub pointer2: PointerInput,
    /// Explicit Power Pad or Family Trainer bits; `0xFFFF` derives them from P1/P2.
    pub family_trainer_bits: u16,
}

impl Default for FrameInput {
    fn default() -> Self {
        Self {
            pad: [0; 4],
            snes_extra: [0; 2],
            mic_active: false,
            keyboard: KeyboardState::default(),
            mouse_dx: 0,
            mouse_dy: 0,
            mouse_left: false,
            mouse_right: false,
            pointer_trigger: false,
            pointer_x: -1,
            pointer_y: -1,
            pointer2: PointerInput::default(),
            family_trainer_bits: 0xFFFF,
        }
    }
}
