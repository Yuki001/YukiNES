//! Packet ADPCM used by the VT369 multiplier and the VT1682 streaming codec.

const PACKET_STEPS: [[i16; 16]; 16] = [
    [
        0, 14, 28, 42, 56, 70, 84, 97, -111, -97, -84, -70, -56, -42, -28, -14,
    ],
    [
        0, 13, 26, 39, 52, 65, 78, 91, -104, -91, -78, -65, -52, -39, -26, -13,
    ],
    [
        0, 11, 21, 32, 43, 54, 64, 75, -86, -75, -64, -54, -43, -32, -21, -11,
    ],
    [
        0, 9, 18, 27, 35, 44, 53, 62, -71, -62, -53, -44, -35, -27, -18, -9,
    ],
    [
        0, 7, 13, 20, 27, 34, 40, 47, -54, -47, -40, -34, -27, -20, -13, -7,
    ],
    [
        0, 6, 11, 17, 22, 28, 33, 39, -44, -39, -33, -28, -22, -17, -11, -6,
    ],
    [
        0, 5, 9, 14, 18, 23, 27, 32, -36, -32, -27, -23, -18, -14, -9, -5,
    ],
    [
        0, 4, 8, 11, 15, 19, 23, 26, -30, -26, -23, -19, -15, -11, -8, -4,
    ],
    [
        0, 3, 6, 9, 12, 15, 17, 20, -23, -20, -17, -15, -12, -9, -6, -3,
    ],
    [
        0, 2, 5, 7, 10, 12, 14, 17, -19, -17, -14, -12, -10, -7, -5, -2,
    ],
    [
        0, 2, 4, 6, 8, 10, 12, 14, -16, -14, -12, -10, -8, -6, -4, -2,
    ],
    [0, 2, 3, 5, 6, 8, 10, 11, -13, -11, -10, -8, -6, -5, -3, -2],
    [0, 1, 2, 4, 5, 6, 7, 9, -10, -9, -7, -6, -5, -4, -2, -1],
    [0, 1, 2, 3, 4, 5, 6, 7, -8, -7, -6, -5, -4, -3, -2, -1],
    [0, 1, 2, 3, 3, 4, 5, 6, -7, -6, -5, -4, -3, -3, -2, -1],
    [0, 1, 1, 2, 3, 4, 4, 5, -6, -5, -4, -4, -3, -2, -1, -1],
];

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

pub(super) fn packet(data: &mut [u8; 6]) -> i16 {
    let [lead, frame, volume, last, output, position] = *data;
    let position = position % 48;
    let nibble = (frame >> (4 * (position & 1))) & 15;
    let index = (lead
        .wrapping_sub(u8::from(position >= 24 && lead & 0x40 != 0))
        .wrapping_add(2 * u8::from(position >= 24 && lead & 0x80 != 0)))
        & 15;
    let current = i16::from(output as i8);
    let previous = i16::from(last as i8);
    let predictor = match (lead >> 4) & 3 {
        0 => 0,
        1 => current,
        2 => current * 2 - previous,
        _ => current - (previous >> 1),
    };
    let sample = (predictor + PACKET_STEPS[usize::from(index)][usize::from(nibble)]) as i8;
    data[3] = output;
    data[4] = sample as u8;
    data[5] = position + 1;
    i16::from(sample) * i16::from(volume & 0x7F)
}

pub(super) fn stream(code: u8, output: u8, index: u8) -> (u8, u8) {
    let index = usize::from(index.min(20));
    let magnitude = usize::from(code & 3);
    let step = STREAM_STEPS[magnitude][index];
    let delta = if code & 4 == 0 { step } else { -step };
    let sample = (i16::from(output as i8) + delta).clamp(-128, 127) as i8;
    let next = (index + [0, 0, 3, 5][magnitude]).saturating_sub(1).min(20);
    (sample as u8, next as u8)
}
