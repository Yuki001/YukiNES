//! VT1682 three-bit adaptive differential PCM. State is independent per voice.
//! Audio firmware can keep the two state bytes in shared RAM between packets.

const STREAM_STEPS: [[i16; 21]; 4] = [
    [
        0, 1, 1, 1, 1, 1, 2, 2, 2, 3, 3, 4, 5, 5, 6, 7, 8, 10, 11, 13, 15,
    ],
    [
        1, 3, 3, 3, 4, 4, 6, 6, 7, 9, 10, 12, 15, 16, 19, 22, 25, 30, 34, 40, 46,
    ],
    [
        3, 5, 5, 6, 7, 8, 10, 11, 13, 16, 18, 21, 25, 28, 32, 38, 43, 51, 58, 68, 78,
    ],
    [
        4, 7, 7, 8, 10, 11, 14, 15, 18, 22, 25, 29, 35, 39, 45, 53, 60, 71, 81, 95, 109,
    ],
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Adpcm {
    sample: i8,
    index: u8,
}

impl Adpcm {
    pub fn from_state(sample: u8, index: u8) -> Self {
        Self {
            sample: sample as i8,
            index: index.min(20),
        }
    }

    pub fn state(self) -> (u8, u8) {
        (self.sample as u8, self.index)
    }

    /// Decode the low three bits, saturating the signed DAC output.
    pub fn decode(&mut self, code: u8) -> i8 {
        let magnitude = usize::from(code & 3);
        let step = STREAM_STEPS[magnitude][usize::from(self.index)];
        let delta = if code & 4 == 0 { step } else { -step };
        self.sample = (i16::from(self.sample) + delta).clamp(-128, 127) as i8;
        self.index = (self.index + [0, 0, 3, 5][magnitude])
            .saturating_sub(1)
            .min(20);
        self.sample
    }

    /// Consume packed little-endian codes, retaining the predictor for
    /// the next group. Bit 63 is outside the 21-sample payload.
    pub fn decode_packet(&mut self, packet: [u8; 8]) -> [i8; 21] {
        let mut bits = u64::from_le_bytes(packet);
        std::array::from_fn(|_| {
            let sample = self.decode(bits as u8);
            bits >>= 3;
            sample
        })
    }
}
