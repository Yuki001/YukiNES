//! YM2413 (OPLL) / VRC7 FM synthesis.
//!
//! YM2413 (OPLL) / VRC7 FM synthesizer based on emu2413 v1.5.9 (MIT license,
//! <https://github.com/digital-sound-antiques/emu2413>).
//! (`src/extra/emu2413`). Mono output only; the internal rate converter is
//! omitted in practice because the chip always runs at its native rate
//! (`clk/72` = 49716 Hz), which disables the converter hardware too.
//!
//! Derived lookup tables are initialized per instance on construction.
//! constructor. Mutable globals are forbidden here, so the four derived tables
//! (`fullsin`, `halfsin`, `tll`, `rks`) live in [`Tables`] and are built once
//! per chip instance; the fixed data tables are `const`.

use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

/// YM2413 chip type.
pub const TONE_2413: i32 = 0;
/// VRC7 chip type (no rhythm mode, VRC7 patches).
pub const TONE_VRC7: i32 = 1;
/// YMF281B chip type.
pub const TONE_281B: i32 = 2;

const DP_BITS: i32 = 19;
const DP_WIDTH: u32 = 1 << DP_BITS;
const PG_BITS: i32 = 10;
const PG_WIDTH: u32 = 1 << PG_BITS;
const DP_BASE_BITS: i32 = DP_BITS - PG_BITS;

const EG_BITS: i32 = 7;
const EG_MUTE: i32 = (1 << EG_BITS) - 1;
const EG_MAX: i32 = EG_MUTE - 4;
const DAMPER_RATE: i32 = 12;

const TL_BITS: i32 = 6;

const EG_ATTACK: i32 = 0;
const EG_DECAY: i32 = 1;
const EG_SUSTAIN: i32 = 2;
const EG_RELEASE: i32 = 3;
const EG_DAMP: i32 = 4;

const SLOT_BD1: usize = 12;
const SLOT_HH: usize = 14;
const SLOT_SD: usize = 15;
const SLOT_TOM: usize = 16;
const SLOT_CYM: usize = 17;

const UPDATE_WS: i32 = 1;
const UPDATE_TLL: i32 = 2;
const UPDATE_RKS: i32 = 4;
const UPDATE_EG: i32 = 8;
const UPDATE_ALL: i32 = 255;

const MASK_HH: u32 = 1 << 9;
const MASK_CYM: u32 = 1 << 10;
const MASK_TOM: u32 = 1 << 11;
const MASK_SD: u32 = 1 << 12;
const MASK_BD: u32 = 1 << 13;

/// Instrument patch (modulator/carrier parameters).
#[derive(Clone, Copy, Debug, Default)]
pub struct Patch {
    pub tl: u32,
    pub fb: u32,
    pub eg: u32,
    pub ml: u32,
    pub ar: u32,
    pub dr: u32,
    pub sl: u32,
    pub rr: u32,
    pub kr: u32,
    pub kl: u32,
    pub am: u32,
    pub pm: u32,
    pub ws: u32,
}

/// One operator slot.
#[derive(Clone, Debug)]
struct Slot {
    number: i32,
    /// bit0: 0 = modulator, 1 = carrier; bit1: single-slot (rhythm) mode.
    slot_type: i32,
    patch: Patch,
    output: [i32; 2],
    /// 0 = full sine, 1 = half sine.
    wave_table: usize,
    pg_phase: u32,
    pg_out: u32,
    pg_keep: bool,
    blk_fnum: i32,
    fnum: i32,
    blk: i32,
    eg_state: i32,
    volume: i32,
    key_flag: bool,
    sus_flag: bool,
    tll: i32,
    rks: i32,
    eg_rate_h: i32,
    eg_rate_l: i32,
    eg_shift: i32,
    eg_out: u32,
    update_requests: i32,
}

impl Default for Slot {
    fn default() -> Self {
        Slot {
            number: 0,
            slot_type: 0,
            patch: Patch::default(),
            output: [0; 2],
            wave_table: 0,
            pg_phase: 0,
            pg_out: 0,
            pg_keep: false,
            blk_fnum: 0,
            fnum: 0,
            blk: 0,
            eg_state: EG_RELEASE,
            volume: 0,
            key_flag: false,
            sus_flag: false,
            tll: 0,
            rks: 0,
            eg_rate_h: 0,
            eg_rate_l: 0,
            eg_shift: 0,
            eg_out: EG_MUTE as u32,
            update_requests: 0,
        }
    }
}

const PM_TABLE: [[i8; 8]; 8] = [
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 1, 0, 0, 0, -1, 0],
    [0, 1, 2, 1, 0, -1, -2, -1],
    [0, 1, 3, 1, 0, -1, -3, -1],
    [0, 2, 4, 2, 0, -2, -4, -2],
    [0, 2, 5, 2, 0, -2, -5, -2],
    [0, 3, 6, 3, 0, -3, -6, -3],
    [0, 3, 7, 3, 0, -3, -7, -3],
];

const AM_TABLE: [u8; 210] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3,
    3, 4, 4, 4, 4, 4, 4, 4, 4, 5, 5, 5, 5, 5, 5, 5, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7, 7, 7, 7, 7, 7,
    7, 7, 8, 8, 8, 8, 8, 8, 8, 8, 9, 9, 9, 9, 9, 9, 9, 9, 10, 10, 10, 10, 10, 10, 10, 10, 11, 11,
    11, 11, 11, 11, 11, 11, 12, 12, 12, 12, 12, 12, 12, 12, 13, 13, 13, 12, 12, 12, 12, 12, 12, 12,
    12, 11, 11, 11, 11, 11, 11, 11, 11, 10, 10, 10, 10, 10, 10, 10, 10, 9, 9, 9, 9, 9, 9, 9, 9, 8,
    8, 8, 8, 8, 8, 8, 8, 7, 7, 7, 7, 7, 7, 7, 7, 6, 6, 6, 6, 6, 6, 6, 6, 5, 5, 5, 5, 5, 5, 5, 5,
    4, 4, 4, 4, 4, 4, 4, 4, 3, 3, 3, 3, 3, 3, 3, 3, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1,
    1, 0, 0, 0, 0, 0, 0, 0,
];

const EG_STEP_TABLES: [[u8; 8]; 4] = [
    [0, 1, 0, 1, 0, 1, 0, 1],
    [0, 1, 0, 1, 1, 1, 0, 1],
    [0, 1, 1, 1, 0, 1, 1, 1],
    [0, 1, 1, 1, 1, 1, 1, 1],
];

const ML_TABLE: [u32; 16] = [1, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 20, 24, 24, 30, 30];

const KL_TABLE: [f64; 16] = [
    0.000 * 2.0,
    9.000 * 2.0,
    12.000 * 2.0,
    13.875 * 2.0,
    15.000 * 2.0,
    16.125 * 2.0,
    16.875 * 2.0,
    17.625 * 2.0,
    18.000 * 2.0,
    18.750 * 2.0,
    19.125 * 2.0,
    19.500 * 2.0,
    19.875 * 2.0,
    20.250 * 2.0,
    20.625 * 2.0,
    21.000 * 2.0,
];

// ------------------------------------------------------------------
// Fixed data tables
// ------------------------------------------------------------------

const DEFAULT_INST: [[[u8; 8]; 19]; 3] = [
  [
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x71, 0x61, 0x1e, 0x17, 0xd0, 0x78, 0x00, 0x17],
    [0x13, 0x41, 0x1a, 0x0d, 0xd8, 0xf7, 0x23, 0x13],
    [0x13, 0x01, 0x99, 0x00, 0xf2, 0xc4, 0x21, 0x23],
    [0x11, 0x61, 0x0e, 0x07, 0x8d, 0x64, 0x70, 0x27],
    [0x32, 0x21, 0x1e, 0x06, 0xe1, 0x76, 0x01, 0x28],
    [0x31, 0x22, 0x16, 0x05, 0xe0, 0x71, 0x00, 0x18],
    [0x21, 0x61, 0x1d, 0x07, 0x82, 0x81, 0x11, 0x07],
    [0x33, 0x21, 0x2d, 0x13, 0xb0, 0x70, 0x00, 0x07],
    [0x61, 0x61, 0x1b, 0x06, 0x64, 0x65, 0x10, 0x17],
    [0x41, 0x61, 0x0b, 0x18, 0x85, 0xf0, 0x81, 0x07],
    [0x33, 0x01, 0x83, 0x11, 0xea, 0xef, 0x10, 0x04],
    [0x17, 0xc1, 0x24, 0x07, 0xf8, 0xf8, 0x22, 0x12],
    [0x61, 0x50, 0x0c, 0x05, 0xd2, 0xf5, 0x40, 0x42],
    [0x01, 0x01, 0x55, 0x03, 0xe9, 0x90, 0x03, 0x02],
    [0x41, 0x41, 0x89, 0x03, 0xf1, 0xe4, 0xc0, 0x13],
    [0x01, 0x01, 0x18, 0x0f, 0xdf, 0xf8, 0x6a, 0x6d],
    [0x01, 0x01, 0x00, 0x00, 0xc8, 0xd8, 0xa7, 0x68],
    [0x05, 0x01, 0x00, 0x00, 0xf8, 0xaa, 0x59, 0x55],
  ],
  [
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x03, 0x21, 0x05, 0x06, 0xe8, 0x81, 0x42, 0x27],
    [0x13, 0x41, 0x14, 0x0d, 0xd8, 0xf6, 0x23, 0x12],
    [0x11, 0x11, 0x08, 0x08, 0xfa, 0xb2, 0x20, 0x12],
    [0x31, 0x61, 0x0c, 0x07, 0xa8, 0x64, 0x61, 0x27],
    [0x32, 0x21, 0x1e, 0x06, 0xe1, 0x76, 0x01, 0x28],
    [0x02, 0x01, 0x06, 0x00, 0xa3, 0xe2, 0xf4, 0xf4],
    [0x21, 0x61, 0x1d, 0x07, 0x82, 0x81, 0x11, 0x07],
    [0x23, 0x21, 0x22, 0x17, 0xa2, 0x72, 0x01, 0x17],
    [0x35, 0x11, 0x25, 0x00, 0x40, 0x73, 0x72, 0x01],
    [0xb5, 0x01, 0x0f, 0x0F, 0xa8, 0xa5, 0x51, 0x02],
    [0x17, 0xc1, 0x24, 0x07, 0xf8, 0xf8, 0x22, 0x12],
    [0x71, 0x23, 0x11, 0x06, 0x65, 0x74, 0x18, 0x16],
    [0x01, 0x02, 0xd3, 0x05, 0xc9, 0x95, 0x03, 0x02],
    [0x61, 0x63, 0x0c, 0x00, 0x94, 0xC0, 0x33, 0xf6],
    [0x21, 0x72, 0x0d, 0x00, 0xc1, 0xd5, 0x56, 0x06],
    [0x01, 0x01, 0x18, 0x0f, 0xdf, 0xf8, 0x6a, 0x6d],
    [0x01, 0x01, 0x00, 0x00, 0xc8, 0xd8, 0xa7, 0x68],
    [0x05, 0x01, 0x00, 0x00, 0xf8, 0xaa, 0x59, 0x55],
  ],
  [
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x62, 0x21, 0x1a, 0x07, 0xf0, 0x6f, 0x00, 0x16],
    [0x40, 0x10, 0x45, 0x00, 0xf6, 0x83, 0x73, 0x63],
    [0x13, 0x01, 0x99, 0x00, 0xf2, 0xc3, 0x21, 0x23],
    [0x01, 0x61, 0x0b, 0x0f, 0xf9, 0x64, 0x70, 0x17],
    [0x32, 0x21, 0x1e, 0x06, 0xe1, 0x76, 0x01, 0x28],
    [0x60, 0x01, 0x82, 0x0e, 0xf9, 0x61, 0x20, 0x27],
    [0x21, 0x61, 0x1c, 0x07, 0x84, 0x81, 0x11, 0x07],
    [0x37, 0x32, 0xc9, 0x01, 0x66, 0x64, 0x40, 0x28],
    [0x01, 0x21, 0x07, 0x03, 0xa5, 0x71, 0x51, 0x07],
    [0x06, 0x01, 0x5e, 0x07, 0xf3, 0xf3, 0xf6, 0x13],
    [0x00, 0x00, 0x18, 0x06, 0xf5, 0xf3, 0x20, 0x23],
    [0x17, 0xc1, 0x24, 0x07, 0xf8, 0xf8, 0x22, 0x12],
    [0x35, 0x64, 0x00, 0x00, 0xff, 0xf3, 0x77, 0xf5],
    [0x11, 0x31, 0x00, 0x07, 0xdd, 0xf3, 0xff, 0xfb],
    [0x3a, 0x21, 0x00, 0x07, 0x80, 0x84, 0x0f, 0xf5],
    [0x01, 0x01, 0x18, 0x0f, 0xdf, 0xf8, 0x6a, 0x6d],
    [0x01, 0x01, 0x00, 0x00, 0xc8, 0xd8, 0xa7, 0x68],
    [0x05, 0x01, 0x00, 0x00, 0xf8, 0xaa, 0x59, 0x55],
  ],
];


// exp_table[x] = round((exp2((double)x / 256.0) - 1) * 1024)
const EXP_TABLE: [u16; 256] = [
    0, 3, 6, 8, 11, 14, 17, 20, 22, 25, 28, 31, 34, 37, 40, 42,
    45, 48, 51, 54, 57, 60, 63, 66, 69, 72, 75, 78, 81, 84, 87, 90,
    93, 96, 99, 102, 105, 108, 111, 114, 117, 120, 123, 126, 130, 133, 136, 139,
    142, 145, 148, 152, 155, 158, 161, 164, 168, 171, 174, 177, 181, 184, 187, 190,
    194, 197, 200, 204, 207, 210, 214, 217, 220, 224, 227, 231, 234, 237, 241, 244,
    248, 251, 255, 258, 262, 265, 268, 272, 276, 279, 283, 286, 290, 293, 297, 300,
    304, 308, 311, 315, 318, 322, 326, 329, 333, 337, 340, 344, 348, 352, 355, 359,
    363, 367, 370, 374, 378, 382, 385, 389, 393, 397, 401, 405, 409, 412, 416, 420,
    424, 428, 432, 436, 440, 444, 448, 452, 456, 460, 464, 468, 472, 476, 480, 484,
    488, 492, 496, 501, 505, 509, 513, 517, 521, 526, 530, 534, 538, 542, 547, 551,
    555, 560, 564, 568, 572, 577, 581, 585, 590, 594, 599, 603, 607, 612, 616, 621,
    625, 630, 634, 639, 643, 648, 652, 657, 661, 666, 670, 675, 680, 684, 689, 693,
    698, 703, 708, 712, 717, 722, 726, 731, 736, 741, 745, 750, 755, 760, 765, 770,
    774, 779, 784, 789, 794, 799, 804, 809, 814, 819, 824, 829, 834, 839, 844, 849,
    854, 859, 864, 869, 874, 880, 885, 890, 895, 900, 906, 911, 916, 921, 927, 932,
    937, 942, 948, 953, 959, 964, 969, 975, 980, 986, 991, 996, 1002, 1007, 1013, 1018,
];


// Quarter sine in the log domain; full/half tables are derived in `Tables`.
const QUARTER_SINE: [u16; 256] = [
    2137, 1731, 1543, 1419, 1326, 1252, 1190, 1137, 1091, 1050, 1013, 979, 949, 920, 894, 869,
    846, 825, 804, 785, 767, 749, 732, 717, 701, 687, 672, 659, 646, 633, 621, 609,
    598, 587, 576, 566, 556, 546, 536, 527, 518, 509, 501, 492, 484, 476, 468, 461,
    453, 446, 439, 432, 425, 418, 411, 405, 399, 392, 386, 380, 375, 369, 363, 358,
    352, 347, 341, 336, 331, 326, 321, 316, 311, 307, 302, 297, 293, 289, 284, 280,
    276, 271, 267, 263, 259, 255, 251, 248, 244, 240, 236, 233, 229, 226, 222, 219,
    215, 212, 209, 205, 202, 199, 196, 193, 190, 187, 184, 181, 178, 175, 172, 169,
    167, 164, 161, 159, 156, 153, 151, 148, 146, 143, 141, 138, 136, 134, 131, 129,
    127, 125, 122, 120, 118, 116, 114, 112, 110, 108, 106, 104, 102, 100, 98, 96,
    94, 92, 91, 89, 87, 85, 83, 82, 80, 78, 77, 75, 74, 72, 70, 69,
    67, 66, 64, 63, 62, 60, 59, 57, 56, 55, 53, 52, 51, 49, 48, 47,
    46, 45, 43, 42, 41, 40, 39, 38, 37, 36, 35, 34, 33, 32, 31, 30,
    29, 28, 27, 26, 25, 24, 23, 23, 22, 21, 20, 20, 19, 18, 17, 17,
    16, 15, 15, 14, 13, 13, 12, 12, 11, 10, 10, 9, 9, 8, 8, 7,
    7, 7, 6, 6, 5, 5, 5, 4, 4, 4, 3, 3, 3, 2, 2, 2,
    2, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0,
];


// ------------------------------------------------------------------
// Per-instance derived tables
// ------------------------------------------------------------------

struct Tables {
    fullsin: Vec<u16>,
    halfsin: Vec<u16>,
    /// `[((block << 4) | (fnum >> 5)) * 64 + tl] * 4 + kl`.
    tll: Vec<u32>,
    /// `((block << 1) | fnum8) * 2 + kr`.
    rks: Vec<i32>,
    /// Default patches per chip type: `[type * 19 + num]` -> (modulator, carrier).
    default_patch: Vec<[Patch; 2]>,
}

fn dump_to_patch(inst: &[[[u8; 8]; 19]; 3], chip_type: usize, num: usize) -> [Patch; 2] {
    decode_patch(&inst[chip_type % 3][num])
}

fn decode_patch(d: &[u8]) -> [Patch; 2] {
    let mut m = Patch::default();
    let mut c = Patch::default();
    m.am = u32::from(d[0] >> 7) & 1;
    c.am = u32::from(d[1] >> 7) & 1;
    m.pm = u32::from(d[0] >> 6) & 1;
    c.pm = u32::from(d[1] >> 6) & 1;
    m.eg = u32::from(d[0] >> 5) & 1;
    c.eg = u32::from(d[1] >> 5) & 1;
    m.kr = u32::from(d[0] >> 4) & 1;
    c.kr = u32::from(d[1] >> 4) & 1;
    m.ml = u32::from(d[0]) & 15;
    c.ml = u32::from(d[1]) & 15;
    m.kl = u32::from(d[2] >> 6) & 3;
    c.kl = u32::from(d[3] >> 6) & 3;
    m.tl = u32::from(d[2]) & 63;
    c.tl = 0;
    m.fb = u32::from(d[3]) & 7;
    c.fb = 0;
    m.ws = u32::from(d[3] >> 3) & 1;
    c.ws = u32::from(d[3] >> 4) & 1;
    m.ar = u32::from(d[4] >> 4) & 15;
    c.ar = u32::from(d[5] >> 4) & 15;
    m.dr = u32::from(d[4]) & 15;
    c.dr = u32::from(d[5]) & 15;
    m.sl = u32::from(d[6] >> 4) & 15;
    c.sl = u32::from(d[7] >> 4) & 15;
    m.rr = u32::from(d[6]) & 15;
    c.rr = u32::from(d[7]) & 15;
    [m, c]
}

impl Tables {
    fn build() -> Tables {
        // quarter sine in log domain, mirrored to full/half wave
        let mut fullsin = vec![0u16; PG_WIDTH as usize];
        let mut halfsin = vec![0u16; PG_WIDTH as usize];
        for x in 0..(PG_WIDTH / 4) as usize {
            fullsin[x] = QUARTER_SINE[x];
            fullsin[(PG_WIDTH / 4) as usize + x] = QUARTER_SINE[(PG_WIDTH / 4) as usize - x - 1];
        }
        for x in 0..(PG_WIDTH / 2) as usize {
            fullsin[(PG_WIDTH / 2) as usize + x] = 0x8000 | fullsin[x];
        }
        let half = (PG_WIDTH / 2) as usize;
        halfsin[..half].copy_from_slice(&fullsin[..half]);
        halfsin[half..].fill(0xfff);

        // TLL
        let mut tll = vec![0u32; 8 * 16 * (1usize << TL_BITS) * 4];
        for (fnum, kl_base) in KL_TABLE.iter().enumerate() {
            for block in 0..8usize {
                for tl in 0..(1usize << TL_BITS) {
                    for kl in 0..4usize {
                        let index =
                            (((block << 4) | fnum) * (1usize << TL_BITS) + tl) * 4 + kl;
                        if kl == 0 {
                            tll[index] = (tl as u32) << 1;
                        } else {
                            let tmp = kl_base - 6.0 * (7 - block) as f64;
                            tll[index] = if tmp <= 0.0 {
                                (tl as u32) << 1
                            } else {
                                ((((tmp as i32) >> (3 - kl)) as f64) / 0.375) as u32
                                    + ((tl as u32) << 1)
                            };
                        }
                    }
                }
            }
        }

        // RKS
        let mut rks = vec![0i32; 8 * 2 * 2];
        for block in 0..8usize {
            for fnum8 in 0..2usize {
                rks[((block << 1) | fnum8) * 2 + 1] = (block << 1) as i32 + fnum8 as i32;
                rks[((block << 1) | fnum8) * 2] = (block >> 1) as i32;
            }
        }

        // default patches
        let mut default_patch = vec![[Patch::default(); 2]; 19 * 3];
        for t in 0..3usize {
            for n in 0..19usize {
                default_patch[t * 19 + n] = dump_to_patch(&DEFAULT_INST, t, n);
            }
        }

        Tables {
            fullsin,
            halfsin,
            tll,
            rks,
            default_patch,
        }
    }

    fn wave(&self, kind: usize, index: u32) -> u16 {
        if kind == 0 {
            self.fullsin[index as usize]
        } else {
            self.halfsin[index as usize]
        }
    }
}

// ------------------------------------------------------------------
// Chip
// ------------------------------------------------------------------

/// YM2413 (OPLL) / VRC7 FM chip.
pub struct Opll {
    clk: u32,
    rate: u32,
    chip_type: i32,

    adr: u8,
    inp_step: f64,
    out_step: f64,
    out_time: f64,

    reg: [u8; 0x40],
    test_flag: u8,
    slot_key_status: u32,
    rhythm_mode: u8,

    eg_counter: u32,
    pm_phase: u32,
    am_phase: i32,
    lfo_am: u8,

    noise: u32,
    short_noise: u8,

    patch_number: [i32; 9],
    slots: Vec<Slot>,
    patch: Vec<Patch>,

    mask: u32,

    ch_out: [i16; 14],
    mix_out: i16,

    tables: Tables,
}

impl Default for Opll {
    fn default() -> Self {
        Opll::new(3579545, 49716, TONE_VRC7)
    }
}

impl Opll {
    /// Creates a chip; standard NTSC defaults are `clk = 3579545`, `rate = 49716`,
    /// `chipType = ToneVrc7`.
    pub fn new(clk: u32, rate: u32, chip_type: i32) -> Opll {
        let tables = Tables::build();
        let mut chip = Opll {
            clk,
            rate,
            chip_type: 0,
            adr: 0,
            inp_step: 0.0,
            out_step: 0.0,
            out_time: 0.0,
            reg: [0; 0x40],
            test_flag: 0,
            slot_key_status: 0,
            rhythm_mode: 0,
            eg_counter: 0,
            pm_phase: 0,
            am_phase: 0,
            lfo_am: 0,
            noise: 1,
            short_noise: 0,
            patch_number: [0; 9],
            slots: vec![Slot::default(); 18],
            patch: vec![Patch::default(); 19 * 2],
            mask: 0,
            ch_out: [0; 14],
            mix_out: 0,
            tables,
        };
        chip.reset();
        chip.chip_type = chip_type;
        chip.reset_patch(chip_type);
        chip
    }

    /// Creates a chip with standard NTSC defaults.
    pub fn new_default() -> Opll {
        Opll::default()
    }

    /// Load complete eight-byte FM instruments from an NSFe VRC7 bank.
    pub(crate) fn set_instrument_bank(&mut self, data: &[u8]) {
        for (pair, bytes) in self.patch.chunks_exact_mut(2).zip(data.chunks_exact(8)) {
            pair.copy_from_slice(&decode_patch(bytes));
        }
    }

    fn reset_patch(&mut self, chip_type: i32) {
        let t = (chip_type % 3) as usize;
        for n in 0..19 {
            let pair = self.tables.default_patch[t * 19 + n];
            self.patch[n * 2] = pair[0];
            self.patch[n * 2 + 1] = pair[1];
        }
    }

    fn reset_slot(&mut self, i: usize) {
        let slot = &mut self.slots[i];
        slot.number = i as i32;
        slot.slot_type = (i % 2) as i32;
        slot.pg_keep = false;
        slot.wave_table = 0;
        slot.pg_phase = 0;
        slot.output = [0; 2];
        slot.eg_state = EG_RELEASE;
        slot.eg_shift = 0;
        slot.rks = 0;
        slot.tll = 0;
        slot.key_flag = false;
        slot.sus_flag = false;
        slot.blk_fnum = 0;
        slot.blk = 0;
        slot.fnum = 0;
        slot.volume = 0;
        slot.pg_out = 0;
        slot.eg_out = EG_MUTE as u32;
        slot.patch = Patch::default();
        slot.update_requests = 0;
    }

    fn get_parameter_rate(&self, i: usize) -> i32 {
        let slot = &self.slots[i];
        if (slot.slot_type & 1) == 0 && !slot.key_flag {
            return 0;
        }
        match slot.eg_state {
            EG_ATTACK => slot.patch.ar as i32,
            EG_DECAY => slot.patch.dr as i32,
            EG_SUSTAIN => {
                if slot.patch.eg != 0 {
                    0
                } else {
                    slot.patch.rr as i32
                }
            }
            EG_RELEASE => {
                if slot.sus_flag {
                    5
                } else if slot.patch.eg != 0 {
                    slot.patch.rr as i32
                } else {
                    7
                }
            }
            EG_DAMP => DAMPER_RATE,
            _ => 0,
        }
    }

    fn commit_slot_update(&mut self, i: usize) {
        // Instrument zero is the shared custom user patch on both VRC7 and
        // YM2413. A live register edit also affects operators that have not
        // reselected their instrument since reset. (Rhythm slots use patches
        // 16..=18 when rhythm mode is active, so patch_number == 0 only matches
        // melodic slots.)
        if self.patch_number[i >> 1] == 0 {
            self.slots[i].patch = self.patch[i & 1];
        }
        let requests = self.slots[i].update_requests;
        if (requests & UPDATE_WS) != 0 {
            self.slots[i].wave_table = self.slots[i].patch.ws as usize;
        }

        if (requests & UPDATE_TLL) != 0 {
            let slot = &self.slots[i];
            let tl = if (slot.slot_type & 1) == 0 {
                slot.patch.tl
            } else {
                slot.volume as u32
            };
            let index = ((((slot.blk_fnum >> 5) as usize) * (1usize << TL_BITS))
                + tl as usize)
                * 4
                + slot.patch.kl as usize;
            self.slots[i].tll = self.tables.tll[index] as i32;
        }

        if (requests & UPDATE_RKS) != 0 {
            let slot = &self.slots[i];
            let index = ((slot.blk_fnum >> 8) as usize) * 2 + slot.patch.kr as usize;
            self.slots[i].rks = self.tables.rks[index];
        }

        if (requests & (UPDATE_RKS | UPDATE_EG)) != 0 {
            let p_rate = self.get_parameter_rate(i);
            if p_rate == 0 {
                let slot = &mut self.slots[i];
                slot.eg_shift = 0;
                slot.eg_rate_h = 0;
                slot.eg_rate_l = 0;
                slot.update_requests = 0;
                return;
            }
            let rks = self.slots[i].rks;
            let eg_state = self.slots[i].eg_state;
            let slot = &mut self.slots[i];
            slot.eg_rate_h = i32::min(15, p_rate + (rks >> 2));
            slot.eg_rate_l = rks & 3;
            slot.eg_shift = if eg_state == EG_ATTACK {
                if 0 < slot.eg_rate_h && slot.eg_rate_h < 12 {
                    13 - slot.eg_rate_h
                } else {
                    0
                }
            } else if slot.eg_rate_h < 13 {
                13 - slot.eg_rate_h
            } else {
                0
            };
        }

        self.slots[i].update_requests = 0;
    }

    fn slot_on(&mut self, i: usize) {
        self.slots[i].key_flag = true;
        self.slots[i].eg_state = EG_DAMP;
        self.slots[i].update_requests |= UPDATE_EG;
    }

    fn slot_off(&mut self, i: usize) {
        self.slots[i].key_flag = false;
        if (self.slots[i].slot_type & 1) != 0 {
            self.slots[i].eg_state = EG_RELEASE;
            self.slots[i].update_requests |= UPDATE_EG;
        }
    }

    fn update_key_status(&mut self) {
        let r14 = self.reg[0x0e];
        let rhythm_mode = (r14 >> 5) & 1;
        let mut new_status = 0u32;

        for ch in 0..9usize {
            if (self.reg[0x20 + ch] & 0x10) != 0 {
                new_status |= 3u32 << (ch * 2);
            }
        }

        if rhythm_mode != 0 {
            if (r14 & 0x10) != 0 {
                new_status |= 3u32 << SLOT_BD1;
            }
            if (r14 & 0x01) != 0 {
                new_status |= 1u32 << SLOT_HH;
            }
            if (r14 & 0x08) != 0 {
                new_status |= 1u32 << SLOT_SD;
            }
            if (r14 & 0x04) != 0 {
                new_status |= 1u32 << SLOT_TOM;
            }
            if (r14 & 0x02) != 0 {
                new_status |= 1u32 << SLOT_CYM;
            }
        }

        let updated = self.slot_key_status ^ new_status;
        if updated != 0 {
            for i in 0..18usize {
                if ((updated >> i) & 1) != 0 {
                    if ((new_status >> i) & 1) != 0 {
                        self.slot_on(i);
                    } else {
                        self.slot_off(i);
                    }
                }
            }
        }
        self.slot_key_status = new_status;
    }

    fn set_patch(&mut self, ch: usize, num: usize) {
        self.patch_number[ch] = num as i32;
        self.slots[ch << 1].patch = self.patch[num * 2];
        self.slots[(ch << 1) | 1].patch = self.patch[num * 2 + 1];
        self.slots[ch << 1].update_requests |= UPDATE_ALL;
        self.slots[(ch << 1) | 1].update_requests |= UPDATE_ALL;
    }

    fn set_sus_flag(&mut self, ch: usize, flag: bool) {
        self.slots[(ch << 1) | 1].sus_flag = flag;
        self.slots[(ch << 1) | 1].update_requests |= UPDATE_EG;
        if (self.slots[ch << 1].slot_type & 1) != 0 {
            self.slots[ch << 1].sus_flag = flag;
            self.slots[ch << 1].update_requests |= UPDATE_EG;
        }
    }

    fn set_volume(&mut self, ch: usize, volume: i32) {
        self.slots[(ch << 1) | 1].volume = volume;
        self.slots[(ch << 1) | 1].update_requests |= UPDATE_TLL;
    }

    fn set_slot_volume(&mut self, i: usize, volume: i32) {
        self.slots[i].volume = volume;
        self.slots[i].update_requests |= UPDATE_TLL;
    }

    fn set_fnumber(&mut self, ch: usize, fnum: i32) {
        let car = (ch << 1) | 1;
        let m = ch << 1;
        self.slots[car].fnum = fnum;
        self.slots[car].blk_fnum = (self.slots[car].blk_fnum & 0xe00) | (fnum & 0x1ff);
        self.slots[m].fnum = fnum;
        self.slots[m].blk_fnum = (self.slots[m].blk_fnum & 0xe00) | (fnum & 0x1ff);
        self.slots[car].update_requests |= UPDATE_EG | UPDATE_RKS | UPDATE_TLL;
        self.slots[m].update_requests |= UPDATE_EG | UPDATE_RKS | UPDATE_TLL;
    }

    fn set_block(&mut self, ch: usize, blk: i32) {
        let car = (ch << 1) | 1;
        let m = ch << 1;
        self.slots[car].blk = blk;
        self.slots[car].blk_fnum = ((blk & 7) << 9) | (self.slots[car].blk_fnum & 0x1ff);
        self.slots[m].blk = blk;
        self.slots[m].blk_fnum = ((blk & 7) << 9) | (self.slots[m].blk_fnum & 0x1ff);
        self.slots[car].update_requests |= UPDATE_EG | UPDATE_RKS | UPDATE_TLL;
        self.slots[m].update_requests |= UPDATE_EG | UPDATE_RKS | UPDATE_TLL;
    }

    fn update_rhythm_mode(&mut self) {
        let new_mode = (self.reg[0x0e] >> 5) & 1;
        if self.rhythm_mode != new_mode {
            if new_mode != 0 {
                self.slots[SLOT_HH].slot_type = 3;
                self.slots[SLOT_HH].pg_keep = true;
                self.slots[SLOT_SD].slot_type = 3;
                self.slots[SLOT_TOM].slot_type = 3;
                self.slots[SLOT_CYM].slot_type = 3;
                self.slots[SLOT_CYM].pg_keep = true;
                self.set_patch(6, 16);
                self.set_patch(7, 17);
                self.set_patch(8, 18);
                let hh = ((self.reg[0x37] >> 4) & 15) as i32;
                self.set_slot_volume(SLOT_HH, hh << 2);
                let tom = ((self.reg[0x38] >> 4) & 15) as i32;
                self.set_slot_volume(SLOT_TOM, tom << 2);
            } else {
                self.slots[SLOT_HH].slot_type = 0;
                self.slots[SLOT_HH].pg_keep = false;
                self.slots[SLOT_SD].slot_type = 1;
                self.slots[SLOT_TOM].slot_type = 0;
                self.slots[SLOT_CYM].slot_type = 1;
                self.slots[SLOT_CYM].pg_keep = false;
                let p6 = (self.reg[0x36] >> 4) as usize;
                self.set_patch(6, p6);
                let p7 = (self.reg[0x37] >> 4) as usize;
                self.set_patch(7, p7);
                let p8 = (self.reg[0x38] >> 4) as usize;
                self.set_patch(8, p8);
            }
        }
        self.rhythm_mode = new_mode;
    }

    fn update_am_pm(&mut self) {
        if (self.test_flag & 2) != 0 {
            self.pm_phase = 0;
            self.am_phase = 0;
        } else {
            let fast = self.test_flag & 8 != 0;
            self.pm_phase = self.pm_phase.wrapping_add(if fast { 1024 } else { 1 });
            self.am_phase = self.am_phase.wrapping_add(if fast { 64 } else { 1 });
        }
        self.lfo_am = AM_TABLE[(self.am_phase >> 6).rem_euclid(AM_TABLE.len() as i32) as usize];
    }

    fn update_noise(&mut self, cycle: i32) {
        for _ in 0..cycle {
            if (self.noise & 1) != 0 {
                self.noise ^= 0x800200;
            }
            self.noise >>= 1;
        }
    }

    fn update_short_noise(&mut self) {
        let pg_hh = self.slots[SLOT_HH].pg_out;
        let pg_cym = self.slots[SLOT_CYM].pg_out;

        let h_bit2 = (pg_hh >> (PG_BITS - 8)) & 1;
        let h_bit7 = (pg_hh >> (PG_BITS - 3)) & 1;
        let h_bit3 = (pg_hh >> (PG_BITS - 7)) & 1;
        let c_bit3 = (pg_cym >> (PG_BITS - 7)) & 1;
        let c_bit5 = (pg_cym >> (PG_BITS - 5)) & 1;

        self.short_noise = ((h_bit2 ^ h_bit7) | (h_bit3 ^ c_bit5) | (c_bit3 ^ c_bit5)) as u8;
    }

    fn calc_phase(&mut self, i: usize, pm_phase: i32, reset: bool) {
        let slot = &self.slots[i];
        let pm = if slot.patch.pm != 0 {
            i32::from(PM_TABLE[((slot.fnum >> 6) & 7) as usize][((pm_phase >> 10) & 7) as usize])
        } else {
            0
        };
        let fnum = slot.fnum;
        let blk = slot.blk;
        let ml = ML_TABLE[slot.patch.ml as usize] as i32;
        let slot = &mut self.slots[i];
        if reset {
            slot.pg_phase = 0;
        }
        // Wrapping 32-bit signed arithmetic.
        let delta = ((fnum & 0x1ff)
            .wrapping_mul(2)
            .wrapping_add(pm)
            .wrapping_mul(ml))
        .wrapping_shl(blk as u32)
            >> 2;
        slot.pg_phase = slot.pg_phase.wrapping_add(delta as u32) & (DP_WIDTH - 1);
        slot.pg_out = slot.pg_phase >> DP_BASE_BITS;
    }

    fn lookup_attack_step(slot: &Slot, counter: u16) -> u8 {
        match slot.eg_rate_h {
            12 => {
                let index = (counter & 0xc) >> 1;
                4 - EG_STEP_TABLES[slot.eg_rate_l as usize][index as usize]
            }
            13 => {
                let index = (counter & 0xc) >> 1;
                3 - EG_STEP_TABLES[slot.eg_rate_l as usize][index as usize]
            }
            14 => {
                let index = (counter & 0xc) >> 1;
                2 - EG_STEP_TABLES[slot.eg_rate_l as usize][index as usize]
            }
            0 | 15 => 0,
            _ => {
                let index = (counter as i32) >> slot.eg_shift;
                if EG_STEP_TABLES[slot.eg_rate_l as usize][(index & 7) as usize] != 0 {
                    4
                } else {
                    0
                }
            }
        }
    }

    fn lookup_decay_step(slot: &Slot, counter: u16) -> u8 {
        match slot.eg_rate_h {
            0 => 0,
            13 => {
                let index = ((counter & 0xc) >> 1) | (counter & 1);
                EG_STEP_TABLES[slot.eg_rate_l as usize][index as usize]
            }
            14 => {
                let index = (counter & 0xc) >> 1;
                EG_STEP_TABLES[slot.eg_rate_l as usize][index as usize] + 1
            }
            15 => 2,
            _ => {
                let index = (counter as i32) >> slot.eg_shift;
                EG_STEP_TABLES[slot.eg_rate_l as usize][(index & 7) as usize]
            }
        }
    }

    fn start_envelope(slot: &mut Slot) {
        if i32::min(15, slot.patch.ar as i32 + (slot.rks >> 2)) == 15 {
            slot.eg_state = EG_DECAY;
            slot.eg_out = 0;
        } else {
            slot.eg_state = EG_ATTACK;
        }
        slot.update_requests |= UPDATE_EG;
    }

    fn calc_envelope(
        slots: &mut [Slot],
        i: usize,
        buddy: Option<usize>,
        eg_counter: u16,
        test: bool,
    ) {
        let mask = ((1u32 << slots[i].eg_shift) - 1) as u16;
        let eg_state = slots[i].eg_state;

        if eg_state == EG_ATTACK {
            if slots[i].eg_out > 0
                && slots[i].eg_rate_h > 0
                && (eg_counter & mask & !3u16) == 0
            {
                let s = Self::lookup_attack_step(&slots[i], eg_counter);
                if s > 0 {
                    let eg_out = slots[i].eg_out as i32;
                    slots[i].eg_out = i32::max(0, eg_out - (eg_out >> s) - 1) as u32;
                }
            }
        } else if slots[i].eg_rate_h > 0 && (eg_counter & mask) == 0 {
            let step = Self::lookup_decay_step(&slots[i], eg_counter);
            slots[i].eg_out = u32::min(EG_MUTE as u32, slots[i].eg_out + u32::from(step));
        }

        match slots[i].eg_state {
            EG_DAMP => {
                if slots[i].eg_out >= EG_MAX as u32 && (eg_counter & mask) == 0 {
                    Self::start_envelope(&mut slots[i]);
                    if (slots[i].slot_type & 1) != 0 {
                        if !slots[i].pg_keep {
                            slots[i].pg_phase = 0;
                        }
                        if let Some(b) = buddy {
                            if !slots[b].pg_keep {
                                slots[b].pg_phase = 0;
                            }
                        }
                    }
                }
            }
            EG_ATTACK => {
                if slots[i].eg_out == 0 {
                    slots[i].eg_state = EG_DECAY;
                    slots[i].update_requests |= UPDATE_EG;
                }
            }
            EG_DECAY => {
                if (slots[i].eg_out >> 3) == slots[i].patch.sl {
                    slots[i].eg_state = EG_SUSTAIN;
                    slots[i].update_requests |= UPDATE_EG;
                }
            }
            _ => {}
        }

        if test {
            slots[i].eg_out = 0;
        }
    }

    fn update_slots(&mut self) {
        self.eg_counter = self.eg_counter.wrapping_add(1);
        let test = (self.test_flag & 1) != 0;
        let reset_phase = (self.test_flag & 4) != 0;
        let pm_phase = self.pm_phase as i32;
        for i in 0..18usize {
            if self.slots[i].update_requests != 0 {
                self.commit_slot_update(i);
            }
            let buddy = if self.slots[i].slot_type == 0 {
                if i + 1 < 18 {
                    Some(i + 1)
                } else {
                    None
                }
            } else if self.slots[i].slot_type == 1 && i > 0 {
                Some(i - 1)
            } else {
                None
            };
            let eg_counter = (self.eg_counter & 0xFFFF) as u16;
            Self::calc_envelope(&mut self.slots, i, buddy, eg_counter, test);
            self.calc_phase(i, pm_phase, reset_phase);
        }
    }

    fn lookup_exp_table(i: i32) -> i32 {
        let t = i32::from(EXP_TABLE[((i & 0xff) ^ 0xff) as usize]) + 1024;
        let res = t >> ((i & 0x7f00) >> 8);
        (if (i & 0x8000) != 0 { !res } else { res }) << 1
    }

    fn to_linear(&self, h: u16, i: usize, am: i32) -> i32 {
        let slot = &self.slots[i];
        if slot.eg_out > EG_MAX as u32 {
            return 0;
        }
        let att = i32::min(EG_MUTE, slot.eg_out as i32 + slot.tll + am) << 4;
        Self::lookup_exp_table((i32::from(h) + att) & 0xFFFF)
    }

    fn calc_slot_car(&mut self, ch: usize, fm: i32) -> i32 {
        let i = (ch << 1) | 1;
        let am = if self.slots[i].patch.am != 0 {
            i32::from(self.lfo_am)
        } else {
            0
        };
        self.slots[i].output[1] = self.slots[i].output[0];
        let index = (self.slots[i].pg_out as i32)
            .wrapping_add(2 * (fm >> 1)) as u32
            & (PG_WIDTH - 1);
        let h = self.tables.wave(self.slots[i].wave_table, index);
        let out = self.to_linear(h, i, am);
        self.slots[i].output[0] = out;
        out
    }

    fn calc_slot_mod(&mut self, ch: usize) -> i32 {
        let i = ch << 1;
        let fb = self.slots[i].patch.fb;
        let fm = if fb > 0 {
            (self.slots[i].output[1] + self.slots[i].output[0]) >> (9 - fb as i32)
        } else {
            0
        };
        let am = if self.slots[i].patch.am != 0 {
            i32::from(self.lfo_am)
        } else {
            0
        };
        self.slots[i].output[1] = self.slots[i].output[0];
        let index = (self.slots[i].pg_out as i32).wrapping_add(fm) as u32 & (PG_WIDTH - 1);
        let h = self.tables.wave(self.slots[i].wave_table, index);
        let out = self.to_linear(h, i, am);
        self.slots[i].output[0] = out;
        out
    }

    fn calc_slot_tom(&mut self) -> i32 {
        let i = 8 << 1;
        let index = self.slots[i].pg_out;
        let h = self.tables.wave(self.slots[i].wave_table, index);
        self.to_linear(h, i, 0)
    }

    fn calc_slot_snare(&mut self) -> i32 {
        let i = (7 << 1) | 1;
        let noise = (self.noise & 1) != 0;
        let phase = if ((self.slots[i].pg_out >> (PG_BITS - 2)) & 1) != 0 {
            if noise {
                0x300
            } else {
                0x200
            }
        } else if noise {
            0x0
        } else {
            0x100
        };
        let h = self.tables.wave(self.slots[i].wave_table, phase);
        self.to_linear(h, i, 0)
    }

    fn calc_slot_cym(&mut self) -> i32 {
        let i = (8 << 1) | 1;
        let phase = if self.short_noise != 0 { 0x300 } else { 0x100 };
        let h = self.tables.wave(self.slots[i].wave_table, phase);
        self.to_linear(h, i, 0)
    }

    fn calc_slot_hat(&mut self) -> i32 {
        let i = 7 << 1;
        let noise = (self.noise & 1) != 0;
        let phase = if self.short_noise != 0 {
            if noise {
                0x2d0
            } else {
                0x234
            }
        } else if noise {
            0x34
        } else {
            0xd0
        };
        let h = self.tables.wave(self.slots[i].wave_table, phase);
        self.to_linear(h, i, 0)
    }

    fn update_output(&mut self) {
        self.update_am_pm();
        self.update_short_noise();
        self.update_slots();

        for i in 0..6usize {
            if (self.mask & (1u32 << i)) == 0 {
                let fm = self.calc_slot_mod(i);
                let car = self.calc_slot_car(i, fm);
                self.ch_out[i] = (-car >> 1) as i16;
            }
        }

        if self.rhythm_mode == 0 {
            if (self.mask & (1u32 << 6)) == 0 {
                let fm = self.calc_slot_mod(6);
                let car = self.calc_slot_car(6, fm);
                self.ch_out[6] = (-car >> 1) as i16;
            }
        } else if (self.mask & MASK_BD) == 0 {
            let fm = self.calc_slot_mod(6);
            self.ch_out[9] = self.calc_slot_car(6, fm) as i16;
        }
        self.update_noise(14);

        if self.rhythm_mode == 0 {
            if (self.mask & (1u32 << 7)) == 0 {
                let fm = self.calc_slot_mod(7);
                let car = self.calc_slot_car(7, fm);
                self.ch_out[7] = (-car >> 1) as i16;
            }
        } else {
            if (self.mask & MASK_HH) == 0 {
                self.ch_out[10] = self.calc_slot_hat() as i16;
            }
            if (self.mask & MASK_SD) == 0 {
                self.ch_out[11] = self.calc_slot_snare() as i16;
            }
        }
        self.update_noise(2);

        if self.rhythm_mode == 0 {
            if (self.mask & (1u32 << 8)) == 0 {
                let fm = self.calc_slot_mod(8);
                let car = self.calc_slot_car(8, fm);
                self.ch_out[8] = (-car >> 1) as i16;
            }
        } else {
            if (self.mask & MASK_TOM) == 0 {
                self.ch_out[12] = self.calc_slot_tom() as i16;
            }
            if (self.mask & MASK_CYM) == 0 {
                self.ch_out[13] = self.calc_slot_cym() as i16;
            }
        }
        self.update_noise(2);
    }

    fn mix_output(&mut self) {
        let mut out_sum = 0i32;
        for i in 0..14 {
            out_sum += i32::from(self.ch_out[i]);
        }
        self.mix_out = out_sum as i16;
    }

    /// Resets the chip to its power-on state.
    pub fn reset(&mut self) {
        self.adr = 0;
        self.pm_phase = 0;
        self.am_phase = 0;
        self.noise = 1;
        self.mask = 0;
        self.rhythm_mode = 0;
        self.slot_key_status = 0;
        self.eg_counter = 0;

        self.reset_rate_conversion_params();

        for i in 0..18 {
            self.reset_slot(i);
        }
        for i in 0..9 {
            self.set_patch(i, 0);
        }
        for i in 0..0x40u32 {
            self.write_reg(i, 0);
        }
        self.ch_out = [0; 14];
    }

    fn reset_rate_conversion_params(&mut self) {
        let f_out = f64::from(self.rate);
        let f_inp = f64::from(self.clk) / 72.0;
        self.out_time = 0.0;
        self.out_step = f_inp;
        self.inp_step = f_out;
    }

    /// Sets the output sample rate.
    pub fn set_rate(&mut self, rate: u32) {
        self.rate = rate;
        self.reset_rate_conversion_params();
    }

    /// Re-applies every patch and requests a full refresh.
    pub fn force_refresh(&mut self) {
        for i in 0..9 {
            let n = self.patch_number[i] as usize;
            self.set_patch(i, n);
        }
        for slot in &mut self.slots {
            slot.update_requests |= UPDATE_ALL;
        }
    }

    /// Writes through the two-port (`$9010`/`$9030`) register interface.
    pub fn write_io(&mut self, adr: u32, val: u8) {
        if (adr & 1) != 0 {
            self.write_reg(u32::from(self.adr), val);
        } else {
            self.adr = val;
        }
    }

    /// Writes one register (`$00-$3F`).
    pub fn write_reg(&mut self, mut reg: u32, data: u8) {
        if reg >= 0x40 {
            return;
        }

        // mirror registers
        if (0x19..=0x1f).contains(&reg) || (0x29..=0x2f).contains(&reg) || (0x39..=0x3f).contains(&reg)
        {
            reg -= 9;
        }

        self.reg[reg as usize] = data;

        match reg {
            0x00 => {
                self.patch[0].am = u32::from(data >> 7) & 1;
                self.patch[0].pm = u32::from(data >> 6) & 1;
                self.patch[0].eg = u32::from(data >> 5) & 1;
                self.patch[0].kr = u32::from(data >> 4) & 1;
                self.patch[0].ml = u32::from(data) & 15;
                for i in 0..9 {
                    if self.patch_number[i] == 0 {
                        self.slots[i << 1].update_requests |= UPDATE_RKS | UPDATE_EG;
                    }
                }
            }
            0x01 => {
                self.patch[1].am = u32::from(data >> 7) & 1;
                self.patch[1].pm = u32::from(data >> 6) & 1;
                self.patch[1].eg = u32::from(data >> 5) & 1;
                self.patch[1].kr = u32::from(data >> 4) & 1;
                self.patch[1].ml = u32::from(data) & 15;
                for i in 0..9 {
                    if self.patch_number[i] == 0 {
                        self.slots[(i << 1) | 1].update_requests |= UPDATE_RKS | UPDATE_EG;
                    }
                }
            }
            0x02 => {
                self.patch[0].kl = u32::from(data >> 6) & 3;
                self.patch[0].tl = u32::from(data) & 63;
                for i in 0..9 {
                    if self.patch_number[i] == 0 {
                        self.slots[i << 1].update_requests |= UPDATE_TLL;
                    }
                }
            }
            0x03 => {
                self.patch[1].kl = u32::from(data >> 6) & 3;
                self.patch[1].ws = u32::from(data >> 4) & 1;
                self.patch[0].ws = u32::from(data >> 3) & 1;
                self.patch[0].fb = u32::from(data) & 7;
                for i in 0..9 {
                    if self.patch_number[i] == 0 {
                        self.slots[i << 1].update_requests |= UPDATE_WS;
                        self.slots[(i << 1) | 1].update_requests |= UPDATE_WS | UPDATE_TLL;
                    }
                }
            }
            0x04 => {
                self.patch[0].ar = u32::from(data >> 4) & 15;
                self.patch[0].dr = u32::from(data) & 15;
                for i in 0..9 {
                    if self.patch_number[i] == 0 {
                        self.slots[i << 1].update_requests |= UPDATE_EG;
                    }
                }
            }
            0x05 => {
                self.patch[1].ar = u32::from(data >> 4) & 15;
                self.patch[1].dr = u32::from(data) & 15;
                for i in 0..9 {
                    if self.patch_number[i] == 0 {
                        self.slots[(i << 1) | 1].update_requests |= UPDATE_EG;
                    }
                }
            }
            0x06 => {
                self.patch[0].sl = u32::from(data >> 4) & 15;
                self.patch[0].rr = u32::from(data) & 15;
                for i in 0..9 {
                    if self.patch_number[i] == 0 {
                        self.slots[i << 1].update_requests |= UPDATE_EG;
                    }
                }
            }
            0x07 => {
                self.patch[1].sl = u32::from(data >> 4) & 15;
                self.patch[1].rr = u32::from(data) & 15;
                for i in 0..9 {
                    if self.patch_number[i] == 0 {
                        self.slots[(i << 1) | 1].update_requests |= UPDATE_EG;
                    }
                }
            }
            0x0e => {
                if self.chip_type == TONE_VRC7 {
                    return; // VRC7 has no rhythm mode
                }
                self.update_rhythm_mode();
                self.update_key_status();
            }
            0x0f => self.test_flag = data,
            0x10..=0x18 => {
                let ch = (reg - 0x10) as usize;
                let fnum = i32::from(data) + (i32::from(self.reg[0x20 + ch] & 1) << 8);
                self.set_fnumber(ch, fnum);
            }
            0x20..=0x28 => {
                let ch = (reg - 0x20) as usize;
                let fnum = (i32::from(data & 1) << 8) + i32::from(self.reg[0x10 + ch]);
                self.set_fnumber(ch, fnum);
                self.set_block(ch, i32::from((data >> 1) & 7));
                self.set_sus_flag(ch, (data & 0x20) != 0);
                self.update_key_status();
            }
            0x30..=0x38 => {
                if (self.reg[0x0e] & 32) != 0 && reg >= 0x36 {
                    match reg {
                        0x37 => {
                            let v = i32::from((data >> 4) & 15) << 2;
                            self.set_slot_volume(7 << 1, v);
                        }
                        0x38 => {
                            let v = i32::from((data >> 4) & 15) << 2;
                            self.set_slot_volume(8 << 1, v);
                        }
                        _ => {}
                    }
                } else {
                    let num = ((data >> 4) & 15) as usize;
                    self.set_patch((reg - 0x30) as usize, num);
                }
                let ch = (reg - 0x30) as usize;
                let v = i32::from(data & 15) << 2;
                self.set_volume(ch, v);
            }
            _ => {}
        }
    }

    /// Calculates one mono output sample at the native rate (`clk/72`).
    pub fn calc(&mut self) -> i16 {
        while self.out_step > self.out_time {
            self.out_time += self.inp_step;
            self.update_output();
            self.mix_output();
        }
        self.out_time -= self.out_step;
        self.mix_out
    }

    /// Sets the channel mask, returning the previous value.
    pub fn set_mask(&mut self, mask: u32) -> u32 {
        let ret = self.mask;
        self.mask = mask;
        ret
    }

    /// Serializes the chip in canonical save-state order.
    pub fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.adr);
        w.write_f64(self.inp_step);
        w.write_f64(self.out_step);
        w.write_f64(self.out_time);
        w.write_bytes(&self.reg);
        w.write_u8(self.test_flag);
        w.write_u32(self.slot_key_status);
        w.write_u8(self.rhythm_mode);
        w.write_u32(self.eg_counter);
        w.write_u32(self.pm_phase);
        w.write_i32(self.am_phase);
        w.write_u8(self.lfo_am);
        w.write_u32(self.noise);
        w.write_u8(self.short_noise);
        for n in self.patch_number {
            w.write_i32(n);
        }
        for s in &self.slots {
            w.write_i32(s.number);
            w.write_i32(s.slot_type);
            w.write_i32(s.output[0]);
            w.write_i32(s.output[1]);
            w.write_u32(s.pg_phase);
            w.write_u32(s.pg_out);
            w.write_bool(s.pg_keep);
            w.write_i32(s.blk_fnum);
            w.write_i32(s.fnum);
            w.write_i32(s.blk);
            w.write_i32(s.eg_state);
            w.write_i32(s.volume);
            w.write_bool(s.key_flag);
            w.write_bool(s.sus_flag);
            w.write_i32(s.tll);
            w.write_i32(s.rks);
            w.write_i32(s.eg_rate_h);
            w.write_i32(s.eg_rate_l);
            w.write_i32(s.eg_shift);
            w.write_u32(s.eg_out);
        }
        for p in &self.patch {
            w.write_u32(p.tl);
            w.write_u32(p.fb);
            w.write_u32(p.eg);
            w.write_u32(p.ml);
            w.write_u32(p.ar);
            w.write_u32(p.dr);
            w.write_u32(p.sl);
            w.write_u32(p.rr);
            w.write_u32(p.kr);
            w.write_u32(p.kl);
            w.write_u32(p.am);
            w.write_u32(p.pm);
            w.write_u32(p.ws);
        }
        w.write_u32(self.mask);
        w.write_i16(self.mix_out);
    }

    /// Restores the state written by [`Opll::save_state`].
    pub fn load_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        // The two conversion steps are fixed by the chip clock and output
        // rate. Only the residual time varies between samples.
        let adr = r.read_u8()?;
        let inp_step = r.read_f64()?;
        let out_step = r.read_f64()?;
        let out_time = r.read_f64()?;
        if self.rate == 0
            || inp_step != f64::from(self.rate)
            || out_step != f64::from(self.clk) / 72.0
            || !(0.0..=inp_step).contains(&out_time)
        {
            return Err(EmuError::corrupt_state("Invalid OPLL sample clock"));
        }
        let mut reg = [0; 0x40];
        r.read_into(&mut reg)?;
        let test_flag = r.read_u8()?;
        let slot_key_status = r.read_u32()?;
        let rhythm_mode = r.read_u8()?;
        let eg_counter = r.read_u32()?;
        let pm_phase = r.read_u32()?;
        let am_phase = r.read_i32()?;
        let lfo_am = r.read_u8()?;
        let noise = r.read_u32()?;
        let short_noise = r.read_u8()?;
        let mut patch_number = [0; 9];
        for n in &mut patch_number {
            *n = r.read_i32()?;
            if *n as usize >= self.patch.len() / 2 {
                return Err(EmuError::corrupt_state("Invalid OPLL instrument index"));
            }
        }
        let mut slots: [Slot; 18] = std::array::from_fn(|_| Slot::default());
        for s in &mut slots {
            s.number = r.read_i32()?;
            s.slot_type = r.read_i32()?;
            s.output[0] = r.read_i32()?;
            s.output[1] = r.read_i32()?;
            s.pg_phase = r.read_u32()?;
            s.pg_out = r.read_u32()?;
            s.pg_keep = r.read_bool()?;
            s.blk_fnum = r.read_i32()?;
            s.fnum = r.read_i32()?;
            s.blk = r.read_i32()?;
            s.eg_state = r.read_i32()?;
            s.volume = r.read_i32()?;
            s.key_flag = r.read_bool()?;
            s.sus_flag = r.read_bool()?;
            s.tll = r.read_i32()?;
            s.rks = r.read_i32()?;
            s.eg_rate_h = r.read_i32()?;
            s.eg_rate_l = r.read_i32()?;
            s.eg_shift = r.read_i32()?;
            s.eg_out = r.read_u32()?;
            if !(0..=0xfff).contains(&s.blk_fnum)
                || !(0..=0x1ff).contains(&s.fnum)
                || !(0..=7).contains(&s.blk)
                || !(0..1 << TL_BITS).contains(&s.volume)
                || !(EG_ATTACK..=EG_DAMP).contains(&s.eg_state)
                || s.eg_out > EG_MUTE as u32
                || s.pg_phase >= DP_WIDTH
                || s.pg_out >= PG_WIDTH
                || s.output.iter().any(|&v| i16::try_from(v).is_err())
            {
                return Err(EmuError::corrupt_state("Invalid OPLL operator"));
            }
        }
        let mut patch = [Patch::default(); 19 * 2];
        for p in &mut patch {
            p.tl = r.read_u32()?;
            p.fb = r.read_u32()?;
            p.eg = r.read_u32()?;
            p.ml = r.read_u32()?;
            p.ar = r.read_u32()?;
            p.dr = r.read_u32()?;
            p.sl = r.read_u32()?;
            p.rr = r.read_u32()?;
            p.kr = r.read_u32()?;
            p.kl = r.read_u32()?;
            p.am = r.read_u32()?;
            p.pm = r.read_u32()?;
            p.ws = r.read_u32()?;
            if p.tl >= 1 << TL_BITS
                || p.fb > 7
                || p.kl > 3
                || (p.ml | p.ar | p.dr | p.sl | p.rr) > 15
                || (p.eg | p.kr | p.am | p.pm | p.ws) > 1
            {
                return Err(EmuError::corrupt_state("Invalid OPLL instrument"));
            }
        }
        let mask = r.read_u32()?;
        let mix_out = r.read_i16()?;
        self.adr = adr;
        self.out_time = out_time;
        self.reg = reg;
        self.test_flag = test_flag;
        self.slot_key_status = slot_key_status;
        self.rhythm_mode = rhythm_mode;
        self.eg_counter = eg_counter;
        self.pm_phase = pm_phase;
        self.am_phase = am_phase;
        self.lfo_am = lfo_am;
        self.noise = noise;
        self.short_noise = short_noise;
        self.patch_number = patch_number;
        self.slots.clone_from_slice(&slots);
        self.patch.copy_from_slice(&patch);
        self.mask = mask;
        self.mix_out = mix_out;
        self.force_refresh();
        Ok(())
    }
}
