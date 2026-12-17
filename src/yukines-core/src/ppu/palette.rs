//! NES master palette (64 colors) and colour-emphasis handling.
//!
//! Palette state is owned per PPU instance rather than stored in a process-global static.
//! data race under parallel tests. Here the active palette is an instance value
//! owned by `Ppu`; the preset tables are immutable constants.

pub mod pally;

use crate::error::{EmuError, EmuResult};

/// Number of base palette entries (no emphasis).
pub const PALETTE_LEN: usize = 64;
/// Size of a standard 64-color `.pal` file (64 RGB triplets).
pub const PAL_FILE_LEN: usize = PALETTE_LEN * 3;
/// Number of entries in a full 512-color palette (8 emphasis banks × 64 colors).
pub const FULL_PALETTE_LEN: usize = PALETTE_LEN * 8;
/// Size of a full 512-color `.pal` file (512 RGB triplets).
pub const FULL_PAL_FILE_LEN: usize = FULL_PALETTE_LEN * 3;

/// YukiNES default palette (2C02-like), `0xRRGGBB` values.
pub const DEFAULT: [u32; PALETTE_LEN] = [
    0x666666, 0x002A88, 0x1412A7, 0x3B00A4, 0x5C007E, 0x6E0040, 0x6C0600, 0x561D00, 0x333500,
    0x0B4800, 0x005200, 0x004F08, 0x00404D, 0x000000, 0x000000, 0x000000, 0xADADAD, 0x155FD9,
    0x4240FF, 0x7527FE, 0xA01ACC, 0xB71E7B, 0xB53120, 0x994E00, 0x6B6D00, 0x388700, 0x0C9300,
    0x008F32, 0x007C8D, 0x000000, 0x000000, 0x000000, 0xFFFEFF, 0x64B0FF, 0x9290FF, 0xC676FF,
    0xF36AFF, 0xFE6ECC, 0xFE8170, 0xEA9E22, 0xBCBE00, 0x88D800, 0x5CE430, 0x45E082, 0x48CDDE,
    0x4F4F4F, 0x000000, 0x000000, 0xFFFEFF, 0xC0DFFF, 0xD3D2FF, 0xE8C8FF, 0xFBC2FF, 0xFEC4EA,
    0xFECCC5, 0xF7D8A5, 0xE4E594, 0xCFEF96, 0xBDF4AB, 0xB3F3CC, 0xB5EBF2, 0xB8B8B8, 0x000000,
    0x000000,
];

/// Sony CXA2025AS US.
pub const SONY_CXA2025: [u32; PALETTE_LEN] = [
    0x808080, 0x0000BB, 0x3700BF, 0x8400A6, 0xBB006A, 0xB7001E, 0xB30000, 0x912600, 0x7B2B00,
    0x003E00, 0x00480D, 0x003C22, 0x002F66, 0x000000, 0x050505, 0x050505, 0xC8C8C8, 0x0059FF,
    0x443CFF, 0xB733CC, 0xFF33AA, 0xFF375E, 0xFF371A, 0xD54B00, 0xC46200, 0x3C7B00, 0x1E8415,
    0x009566, 0x0084C4, 0x111111, 0x090909, 0x090909, 0xFFFFFF, 0x0095FF, 0x6F84FF, 0xD56FFF,
    0xFF77CC, 0xFF6F99, 0xFF7B59, 0xFF915F, 0xFFA233, 0xA6BF00, 0x51D96A, 0x4DD5AE, 0x00D9FF,
    0x666666, 0x0D0D0D, 0x0D0D0D, 0xFFFFFF, 0x84BFFF, 0xBBBBFF, 0xD0BBFF, 0xFFBFEA, 0xFFBFCC,
    0xFFC4B7, 0xFFCCAE, 0xFFD9A2, 0xCCE199, 0xAEEEB7, 0xAAF7EE, 0xB3EEFF, 0xDDDDDD, 0x111111,
    0x111111,
];

/// Firebrandx Nostalgia (FBX).
pub const FBX_NOSTALGIA: [u32; PALETTE_LEN] = [
    0x656565, 0x00127D, 0x18008E, 0x360082, 0x56005D, 0x5A0018, 0x4F0500, 0x381900, 0x1D3100,
    0x003D00, 0x004100, 0x003B17, 0x002E55, 0x000000, 0x000000, 0x000000, 0xAFAFAF, 0x194EC8,
    0x472FE3, 0x6B1FD7, 0x931BAE, 0x9E1A5E, 0x973200, 0x7B4B00, 0x5B6700, 0x267A00, 0x008200,
    0x007A3E, 0x006E8A, 0x000000, 0x000000, 0x000000, 0xFFFFFF, 0x64A9FF, 0x8E89FF, 0xB676FF,
    0xE06FFF, 0xEF6CC4, 0xF0806A, 0xD8982C, 0xB9B40A, 0x83CB0C, 0x5BD63F, 0x4AD17E, 0x4DC7CB,
    0x4C4C4C, 0x000000, 0x000000, 0xFFFFFF, 0xC7E5FF, 0xD9D9FF, 0xE9D1FF, 0xF9CEFF, 0xFFCCF1,
    0xFFD4CB, 0xF8DFB1, 0xEDEAA4, 0xD6F4A4, 0xC5F8B8, 0xBEF6D3, 0xBFF1F1, 0xB9B9B9, 0x000000,
    0x000000,
];

/// Firebrandx YUV v3.
pub const FBX_YUV: [u32; PALETTE_LEN] = [
    0x666666, 0x002A88, 0x1412A7, 0x3B00A4, 0x5C007E, 0x6E0040, 0x6C0700, 0x561D00, 0x333500,
    0x0C4800, 0x005200, 0x004C18, 0x003E5B, 0x000000, 0x000000, 0x000000, 0xADADAD, 0x155FD9,
    0x4240FF, 0x7527FE, 0xA01ACC, 0xB71E7B, 0xB53120, 0x994E00, 0x6B6D00, 0x388700, 0x0D9300,
    0x008C47, 0x007AA0, 0x000000, 0x000000, 0x000000, 0xFFFFFF, 0x64B0FF, 0x9290FF, 0xC676FF,
    0xF26AFF, 0xFF6ECC, 0xFF8170, 0xEA9E22, 0xBCBE00, 0x88D800, 0x5CE430, 0x45E082, 0x48CDDE,
    0x4F4F4F, 0x000000, 0x000000, 0xFFFFFF, 0xC0DFFF, 0xD3D2FF, 0xE8C8FF, 0xFAC2FF, 0xFFC4EA,
    0xFFCCC5, 0xF7D8A5, 0xE4E594, 0xCFEF96, 0xBDF4AB, 0xB3F3CC, 0xB5EBF2, 0xB8B8B8, 0x000000,
    0x000000,
];

/// FirebrandX Smooth V2, with adjusted shadow saturation.
pub const FBX_SMOOTH_V2: [u32; PALETTE_LEN] = [
    0x6A6A6A, 0x00148F, 0x1E029B, 0x3F008A, 0x600060, 0x660017, 0x570D00, 0x3C1F00, 0x1B3300,
    0x004200, 0x004500, 0x003C1F, 0x00315C, 0x000000, 0x000000, 0x000000, 0xB9B9B9, 0x0F4BD4,
    0x412DEB, 0x6C1DD9, 0x9C17AB, 0xA71A4D, 0x993200, 0x7C4A00, 0x546400, 0x1A7800, 0x007F00,
    0x00763E, 0x00678F, 0x010101, 0x000000, 0x000000, 0xFFFFFF, 0x68A6FF, 0x8C9CFF, 0xB586FF,
    0xD975FD, 0xE377B9, 0xE58D68, 0xD49D29, 0xB3AF0C, 0x7BC211, 0x55CA47, 0x46CB81, 0x47C1C5,
    0x4A4A4A, 0x000000, 0x000000, 0xFFFFFF, 0xCCEAFF, 0xDDDEFF, 0xECDAFF, 0xF8D7FE, 0xFCD6F5,
    0xFDDBCF, 0xF9E7B5, 0xF1F0AA, 0xDAFAA9, 0xC9FFBC, 0xC3FBD7, 0xC4F6F6, 0xBEBEBE, 0x000000,
    0x000000,
];

/// Wavebeam by nakedarthur.
pub const WAVEBEAM: [u32; PALETTE_LEN] = [
    0x6B6B6B, 0x001B88, 0x21009A, 0x40008C, 0x600067, 0x64001E, 0x590800, 0x481600, 0x283600,
    0x004500, 0x004908, 0x00421D, 0x003659, 0x000000, 0x000000, 0x000000, 0xB4B4B4, 0x1555D3,
    0x4337EF, 0x7425DF, 0x9C19B9, 0xAC0F64, 0xAA2C00, 0x8A4B00, 0x666B00, 0x218300, 0x008A00,
    0x008144, 0x007691, 0x000000, 0x000000, 0x000000, 0xFFFFFF, 0x63B2FF, 0x7C9CFF, 0xC07DFE,
    0xE977FF, 0xF572CD, 0xF4886B, 0xDDA029, 0xBDBD0A, 0x89D20E, 0x5CDE3E, 0x4BD886, 0x4DCFD2,
    0x525252, 0x000000, 0x000000, 0xFFFFFF, 0xBCDFFF, 0xD2D2FF, 0xE1C8FF, 0xEFC7FF, 0xFFC3E1,
    0xFFCAC6, 0xF2DAAD, 0xEBE3A0, 0xD2EDA2, 0xBCF4B4, 0xB5F1CE, 0xB6ECF1, 0xBFBFBF, 0x000000,
    0x000000,
];

/// Royaltea (PVM-2530).
pub const ROYALTEA: [u32; PALETTE_LEN] = [
    0x5A6165, 0x0023A8, 0x0F17B0, 0x28129F, 0x550B61, 0x6B0A11, 0x6E0D00, 0x5E1900, 0x3C2402,
    0x003104, 0x003508, 0x00341F, 0x002C55, 0x000000, 0x000000, 0x000000, 0xA7B5BC, 0x0059FF,
    0x2A44FF, 0x523CF1, 0x9F34BA, 0xB32846, 0xBB2D09, 0x9E4100, 0x865A00, 0x246D02, 0x007312,
    0x007156, 0x0066A6, 0x000000, 0x000000, 0x000000, 0xFFFFFF, 0x4B9FFF, 0x5A91FF, 0x867EFF,
    0xD97DFF, 0xFF95CF, 0xFF8E76, 0xF7A247, 0xEFB412, 0x8CC51C, 0x48D04A, 0x10D197, 0x00C9F0,
    0x43484B, 0x000000, 0x000000, 0xFFFFFF, 0xB1D9FF, 0xB1CFFF, 0xBCC8FF, 0xE3C8FF, 0xFFD3F7,
    0xFFD5CB, 0xFFDEB9, 0xFFE5AD, 0xDBF6AF, 0xB7FBC4, 0x9CFBE6, 0x96F7FF, 0xB1C0C7, 0x000000,
    0x000000,
];

/// Arcade RGB with gray levels at $1D, $2D and $3D for home console games.
pub const ARCADE_RGB: [u32; PALETTE_LEN] = [
    0x6D6D6D, 0x002492, 0x0000DB, 0x6D49DB, 0x92006D, 0xB6006D, 0xB62400, 0x924900, 0x6D4900,
    0x244900, 0x006D24, 0x009200, 0x004949, 0x000000, 0x000000, 0x000000, 0xB6B6B6, 0x006DDB,
    0x0049FF, 0x9200FF, 0xB600FF, 0xFF0092, 0xFF0000, 0xDB6D00, 0x926D00, 0x249200, 0x009200,
    0x00B66D, 0x009292, 0x242424, 0x000000, 0x000000, 0xFFFFFF, 0x6DB6FF, 0x9292FF, 0xDB6DFF,
    0xFF00FF, 0xFF6DFF, 0xFF9200, 0xFFB600, 0xDBDB00, 0x6DDB00, 0x00FF00, 0x49FFDB, 0x00FFFF,
    0x494949, 0x000000, 0x000000, 0xFFFFFF, 0xB6DBFF, 0xDBB6FF, 0xFFB6FF, 0xFF92FF, 0xFFB6B6,
    0xFFDB92, 0xFFFF49, 0xFFFF6D, 0xB6FF49, 0x92FF6D, 0x49FFDB, 0x92DBFF, 0x929292, 0x000000,
    0x000000,
];

/// Monochrome preset.
pub const MONOCHROME: [u32; PALETTE_LEN] = [
    0x666666, 0x282828, 0x232323, 0x242424, 0x292929, 0x282828, 0x232323, 0x2A2A2A, 0x2E2E2E,
    0x2D2D2D, 0x303030, 0x2F2F2F, 0x2E2E2E, 0x000000, 0x000000, 0x000000, 0xADADAD, 0x565656,
    0x565656, 0x565656, 0x565656, 0x565656, 0x565656, 0x5B5B5B, 0x5F5F5F, 0x5F5F5F, 0x595959,
    0x595959, 0x585858, 0x000000, 0x000000, 0x000000, 0xFEFEFE, 0xA2A2A2, 0x9D9D9D, 0x9D9D9D,
    0xA3A3A3, 0xA3A3A3, 0xA4A4A4, 0xA6A6A6, 0xA7A7A7, 0xA7A7A7, 0xA6A6A6, 0xA6A6A6, 0xA7A7A7,
    0x4F4F4F, 0x000000, 0x000000, 0xFEFEFE, 0xD9D9D9, 0xD7D7D7, 0xD7D7D7, 0xD9D9D9, 0xD9D9D9,
    0xDADADA, 0xDBDBDB, 0xDBDBDB, 0xDBDBDB, 0xDBDBDB, 0xDBDBDB, 0xDBDBDB, 0xB8B8B8, 0x000000,
    0x000000,
];

/// Green phosphor preset.
pub const GREEN: [u32; PALETTE_LEN] = [
    0x006600, 0x002800, 0x002300, 0x002400, 0x002900, 0x002800, 0x002300, 0x002A00, 0x002E00,
    0x002D00, 0x003000, 0x002F00, 0x002E00, 0x000000, 0x000000, 0x000000, 0x00AD00, 0x005600,
    0x005600, 0x005600, 0x005600, 0x005600, 0x005600, 0x005B00, 0x005F00, 0x005F00, 0x005900,
    0x005900, 0x005800, 0x000000, 0x000000, 0x000000, 0x00FE00, 0x00A200, 0x009D00, 0x009D00,
    0x00A300, 0x00A300, 0x00A400, 0x00A600, 0x00A700, 0x00A700, 0x00A600, 0x00A600, 0x00A700,
    0x004F00, 0x000000, 0x000000, 0x00FE00, 0x00D900, 0x00D700, 0x00D700, 0x00D900, 0x00D900,
    0x00DA00, 0x00DB00, 0x00DB00, 0x00DB00, 0x00DB00, 0x00DB00, 0x00DB00, 0x00B800, 0x000000,
    0x000000,
];

/// RGB palette common to the 2C03/2C04/2C05 VS PPU family. 2C04 chips select
/// these colors through one of the scrambled LUTs below.
const VS_RGB: [u32; PALETTE_LEN] = [
    0x6D6D6D, 0x002491, 0x0000DA, 0x6D48DA, 0x91006D, 0xB6006D, 0xB62400, 0x914800, 0x6D4800,
    0x244800, 0x006D24, 0x009100, 0x004848, 0x000000, 0x000000, 0x000000, 0xB6B6B6, 0x006DDA,
    0x0048FF, 0x9100FF, 0xB600FF, 0xFF0091, 0xFF0000, 0xDA6D00, 0x916D00, 0x249100, 0x009100,
    0x00B66D, 0x009191, 0x000000, 0x000000, 0x000000, 0xFFFFFF, 0x6DB6FF, 0x9191FF, 0xDA6DFF,
    0xFF00FF, 0xFF6DFF, 0xFF9100, 0xFFB600, 0xDADA00, 0x6DDA00, 0x00FF00, 0x48FFDA, 0x00FFFF,
    0x000000, 0x000000, 0x000000, 0xFFFFFF, 0xB6DAFF, 0xDAB6FF, 0xFFB6FF, 0xFF91FF, 0xFFB6B6,
    0xFFDA91, 0xFFFF48, 0xFFFF6D, 0xB6FF48, 0x91FF6D, 0x48FFDA, 0x91DAFF, 0x000000, 0x000000,
    0x000000,
];

/// Scrambled color-code wiring of the RP2C04-0001..0004 VS PPUs.
const VS_2C04_LUT: [[u8; PALETTE_LEN]; 4] = [
    [
        53, 35, 22, 34, 28, 9, 29, 21, 32, 0, 39, 5, 4, 40, 8, 32, 33, 62, 31, 41, 60, 50, 54, 18,
        63, 43, 46, 30, 61, 45, 36, 1, 14, 49, 51, 42, 44, 12, 27, 20, 46, 7, 52, 6, 19, 2, 38, 46,
        46, 25, 16, 10, 57, 3, 55, 23, 15, 17, 11, 13, 56, 37, 24, 58,
    ],
    [
        46, 39, 24, 57, 58, 37, 28, 49, 22, 19, 56, 52, 32, 35, 60, 11, 15, 33, 6, 61, 27, 41, 30,
        34, 29, 36, 14, 43, 50, 8, 46, 3, 4, 54, 38, 51, 17, 31, 16, 2, 20, 63, 0, 9, 18, 46, 40,
        32, 62, 13, 42, 23, 12, 1, 21, 25, 46, 44, 7, 55, 53, 5, 10, 45,
    ],
    [
        20, 37, 58, 16, 11, 32, 49, 9, 1, 46, 54, 8, 21, 61, 62, 60, 34, 28, 5, 18, 25, 24, 23, 27,
        0, 3, 46, 2, 22, 6, 52, 53, 35, 15, 14, 55, 13, 39, 38, 32, 41, 4, 33, 36, 17, 45, 46, 31,
        44, 30, 57, 51, 7, 42, 40, 29, 10, 46, 50, 56, 19, 43, 63, 12,
    ],
    [
        24, 3, 28, 40, 46, 53, 1, 23, 16, 31, 42, 14, 54, 55, 11, 57, 37, 30, 18, 52, 46, 29, 6,
        38, 62, 27, 34, 25, 4, 46, 58, 33, 5, 10, 7, 2, 19, 20, 0, 21, 12, 61, 17, 15, 13, 56, 45,
        36, 51, 32, 8, 22, 63, 43, 32, 60, 46, 39, 35, 49, 41, 50, 44, 9,
    ],
];

/// Applies the stock 3/4 emphasis attenuation to a single `0xRRGGBB` color.
#[inline]
const fn apply_stock_emphasis(c: u32, tint_bits: u8) -> u32 {
    let mut r = (c >> 16) & 0xFF;
    let mut g = (c >> 8) & 0xFF;
    let mut b = c & 0xFF;
    if tint_bits != 0 {
        if tint_bits & 1 != 0 {
            g = g * 3 / 4;
            b = b * 3 / 4;
        }
        if tint_bits & 2 != 0 {
            r = r * 3 / 4;
            b = b * 3 / 4;
        }
        if tint_bits & 4 != 0 {
            r = r * 3 / 4;
            g = g * 3 / 4;
        }
    }
    (r << 16) | (g << 8) | b
}

/// Synthesizes all 8 emphasis banks from a 64-color base table.
const fn synthesize_full_colors(colors: [u32; PALETTE_LEN]) -> [u32; FULL_PALETTE_LEN] {
    let mut full = [0u32; FULL_PALETTE_LEN];
    let mut bank = 0usize;
    while bank < 8 {
        let mut i = 0usize;
        while i < PALETTE_LEN {
            full[bank * PALETTE_LEN + i] = apply_stock_emphasis(colors[i] & 0x00FF_FFFF, bank as u8);
            i += 1;
        }
        bank += 1;
    }
    full
}

/// One NES master palette (64 base colors + full 512-color emphasis table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    colors: [u32; PALETTE_LEN],
    full_colors: [u32; FULL_PALETTE_LEN],
    has_full_emphasis: bool,
}

impl Default for Palette {
    fn default() -> Self {
        Self::from_colors(DEFAULT)
    }
}

impl Palette {
    /// Palette from an explicit 64-entry table (emphasis banks synthesized).
    pub const fn from_colors(colors: [u32; PALETTE_LEN]) -> Self {
        Palette {
            colors,
            full_colors: synthesize_full_colors(colors),
            has_full_emphasis: false,
        }
    }

    /// Palette from a full 512-entry emphasis table (8 banks × 64 colors).
    pub const fn from_full_colors(full_colors: [u32; FULL_PALETTE_LEN]) -> Self {
        let mut colors = [0u32; PALETTE_LEN];
        let mut i = 0usize;
        while i < PALETTE_LEN {
            colors[i] = full_colors[i] & 0x00FF_FFFF;
            i += 1;
        }
        let mut masked = [0u32; FULL_PALETTE_LEN];
        let mut j = 0usize;
        while j < FULL_PALETTE_LEN {
            masked[j] = full_colors[j] & 0x00FF_FFFF;
            j += 1;
        }
        Palette {
            colors,
            full_colors: masked,
            has_full_emphasis: true,
        }
    }

    /// True when the palette carries explicit 512-color emphasis entries.
    pub const fn has_full_emphasis(&self) -> bool {
        self.has_full_emphasis
    }

    /// Currently active base 64 colours (`0xRRGGBB`).
    pub fn colors(&self) -> &[u32; PALETTE_LEN] {
        &self.colors
    }

    /// Full 512-color table (index `(emphasis & 7) << 6 | (color & 0x3F)`, `0xRRGGBB`).
    pub fn full_colors(&self) -> &[u32; FULL_PALETTE_LEN] {
        &self.full_colors
    }

    /// Replaces all 64 base entries and rebuilds synthesized emphasis banks.
    pub fn set_colors(&mut self, colors: [u32; PALETTE_LEN]) {
        self.colors = colors;
        self.full_colors = synthesize_full_colors(colors);
        self.has_full_emphasis = false;
    }

    /// Replaces one base palette entry (`0..64`).
    ///
    /// When explicit 512-color emphasis banks are present, banks `1..8` are
    /// preserved verbatim; otherwise the 7 synthesized emphasis entries for
    /// this color are updated to match.
    pub fn set_base_color(&mut self, index: usize, rgb: u32) {
        let idx = index & 0x3F;
        let c = rgb & 0x00FF_FFFF;
        self.colors[idx] = c;
        self.full_colors[idx] = c;
        if !self.has_full_emphasis {
            for bank in 1..8usize {
                self.full_colors[bank * PALETTE_LEN + idx] =
                    apply_stock_emphasis(c, bank as u8);
            }
        }
    }

    /// Restores the built-in default palette.
    pub fn reset_to_default(&mut self) {
        *self = Self::from_colors(DEFAULT);
    }

    /// Installs a palette from a slice, requiring at least 64 entries (or 512 for full emphasis).
    pub fn from_slice(src: &[u32]) -> EmuResult<Self> {
        if src.len() >= FULL_PALETTE_LEN {
            let mut full = [0u32; FULL_PALETTE_LEN];
            full.copy_from_slice(&src[..FULL_PALETTE_LEN]);
            return Ok(Self::from_full_colors(full));
        }
        if src.len() < PALETTE_LEN {
            return Err(EmuError::Unsupported(format!(
                "palette needs 64 colors, got {}",
                src.len()
            )));
        }
        let mut colors = [0u32; PALETTE_LEN];
        colors.copy_from_slice(&src[..PALETTE_LEN]);
        Ok(Self::from_colors(colors))
    }

    /// Grayscale version of this palette (BT.601 luma).
    pub fn monochrome(&self) -> Palette {
        if self.has_full_emphasis {
            let mut full = [0u32; FULL_PALETTE_LEN];
            for (i, c) in self.full_colors.iter().enumerate() {
                let lum = luma(*c);
                full[i] = (lum << 16) | (lum << 8) | lum;
            }
            Self::from_full_colors(full)
        } else {
            let mut colors = [0u32; PALETTE_LEN];
            for (i, c) in self.colors.iter().enumerate() {
                let lum = luma(*c);
                colors[i] = (lum << 16) | (lum << 8) | lum;
            }
            Self::from_colors(colors)
        }
    }

    /// Green-phosphor version of this palette.
    pub fn green(&self) -> Palette {
        if self.has_full_emphasis {
            let mut full = [0u32; FULL_PALETTE_LEN];
            for (i, c) in self.full_colors.iter().enumerate() {
                full[i] = luma(*c) << 8;
            }
            Self::from_full_colors(full)
        } else {
            let mut colors = [0u32; PALETTE_LEN];
            for (i, c) in self.colors.iter().enumerate() {
                colors[i] = luma(*c) << 8;
            }
            Self::from_colors(colors)
        }
    }

    /// Serializes the base 64 colors as a standard 192-byte `.pal` image.
    pub fn to_pal_file(&self) -> [u8; PAL_FILE_LEN] {
        let mut data = [0u8; PAL_FILE_LEN];
        for (i, c) in self.colors.iter().enumerate() {
            data[i * 3] = ((c >> 16) & 0xFF) as u8;
            data[i * 3 + 1] = ((c >> 8) & 0xFF) as u8;
            data[i * 3 + 2] = (c & 0xFF) as u8;
        }
        data
    }

    /// Serializes all 512 emphasis colors as a 1536-byte `.pal` image.
    pub fn to_full_pal_file(&self) -> [u8; FULL_PAL_FILE_LEN] {
        let mut data = [0u8; FULL_PAL_FILE_LEN];
        for (i, c) in self.full_colors.iter().enumerate() {
            data[i * 3] = ((c >> 16) & 0xFF) as u8;
            data[i * 3 + 1] = ((c >> 8) & 0xFF) as u8;
            data[i * 3 + 2] = (c & 0xFF) as u8;
        }
        data
    }

    /// Serializes as 1536 bytes when full emphasis is present, otherwise 192 bytes.
    pub fn to_pal_bytes(&self) -> Vec<u8> {
        if self.has_full_emphasis {
            self.to_full_pal_file().to_vec()
        } else {
            self.to_pal_file().to_vec()
        }
    }

    /// Loads a 192-byte (64-color) or 1536-byte (512-color full emphasis) `.pal` file.
    pub fn from_pal_file(data: &[u8]) -> EmuResult<Palette> {
        if data.len() < PAL_FILE_LEN {
            return Err(EmuError::invalid_rom(".pal file too short"));
        }
        if data.len() >= FULL_PAL_FILE_LEN {
            let mut full = [0u32; FULL_PALETTE_LEN];
            for (i, c) in full.iter_mut().enumerate() {
                *c = ((data[i * 3] as u32) << 16)
                    | ((data[i * 3 + 1] as u32) << 8)
                    | data[i * 3 + 2] as u32;
            }
            return Ok(Self::from_full_colors(full));
        }
        let mut colors = [0u32; PALETTE_LEN];
        for (i, c) in colors.iter_mut().enumerate() {
            *c = ((data[i * 3] as u32) << 16)
                | ((data[i * 3 + 1] as u32) << 8)
                | data[i * 3 + 2] as u32;
        }
        Ok(Self::from_colors(colors))
    }

    /// Looks up a 6-bit palette value and applies `$2001` emphasis bits
    /// (bit0 = red, bit1 = green, bit2 = blue). Returns `0xAARRGGBB`.
    #[inline]
    pub fn lookup(&self, color_index: u8, tint_bits: u8) -> u32 {
        let idx = ((usize::from(tint_bits & 0x07)) << 6) | usize::from(color_index & 0x3F);
        0xFF00_0000 | self.full_colors[idx]
    }

    /// Applies the scrambled color-code wiring used by RP2C04 VS PPUs.
    pub fn lookup_vs(color_index: u8, tint_bits: u8, ppu_model: u8) -> u32 {
        let mut index = (color_index & 0x3F) as usize;
        if (2..=5).contains(&ppu_model) {
            index = VS_2C04_LUT[(ppu_model - 2) as usize][index] as usize;
        }
        let mut c = VS_RGB[index];
        if tint_bits & 1 != 0 {
            c |= 0xFF0000;
        }
        if tint_bits & 2 != 0 {
            c |= 0x00FF00;
        }
        if tint_bits & 4 != 0 {
            c |= 0x0000FF;
        }
        0xFF00_0000 | c
    }
}

/// Full picture-color and composite-video signal tuning parameters.
///
/// Every field is an integer percentage in `-100..=100` where `0` preserves
/// stock unmodified output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoColorSettings {
    /// Overall luminance offset (`-100..=100`).
    pub brightness: i32,
    /// Luminance contrast gain (`-100..=100`).
    pub contrast: i32,
    /// Chroma hue rotation (`-100..=100` -> `-180°..=+180°`).
    pub hue: i32,
    /// Chroma saturation (`-100` = grayscale, `0` = neutral, `+100` = 2×).
    pub saturation: i32,
    /// Non-linear gamma (`-100` = darker γ=2.0, `0` = γ=1.0, `+100` = brighter γ=0.5).
    pub gamma: i32,
    /// Composite/S-Video horizontal luma sharpness (`-100..=100`).
    pub sharpness: i32,
    /// Composite luma/chroma crosstalk artifact intensity (`-100..=100`).
    pub artifacts: i32,
    /// Composite/S-Video horizontal chroma bleed (`-100..=100`).
    pub bleed: i32,
    /// Composite/S-Video edge color fringing (`-100..=100`).
    pub fringing: i32,
    /// Composite/S-Video horizontal luma bandwidth / resolution (`-100..=100`).
    pub resolution: i32,
}

impl VideoColorSettings {
    /// Clamps every tuning field to the valid `-100..=100` range.
    #[inline]
    pub const fn clamped(self) -> Self {
        const fn c(v: i32) -> i32 {
            if v < -100 {
                -100
            } else if v > 100 {
                100
            } else {
                v
            }
        }
        Self {
            brightness: c(self.brightness),
            contrast: c(self.contrast),
            hue: c(self.hue),
            saturation: c(self.saturation),
            gamma: c(self.gamma),
            sharpness: c(self.sharpness),
            artifacts: c(self.artifacts),
            bleed: c(self.bleed),
            fringing: c(self.fringing),
            resolution: c(self.resolution),
        }
    }

    /// True when all 5 general picture-color controls are at neutral `0`.
    #[inline]
    pub const fn is_color_neutral(self) -> bool {
        self.brightness == 0
            && self.contrast == 0
            && self.hue == 0
            && self.saturation == 0
            && self.gamma == 0
    }

    /// True when all 10 picture and composite-signal controls are at neutral `0`.
    #[inline]
    pub const fn is_composite_neutral(self) -> bool {
        self.is_color_neutral()
            && self.sharpness == 0
            && self.artifacts == 0
            && self.bleed == 0
            && self.fringing == 0
            && self.resolution == 0
    }

    /// Builds a 256-entry gamma lookup table when `gamma != 0`.
    pub fn gamma_lut(self) -> Option<[u8; 256]> {
        let g = self.clamped().gamma;
        if g == 0 {
            return None;
        }
        let exp = 2.0_f64.powf(-f64::from(g) / 100.0);
        let mut lut = [0u8; 256];
        for (i, slot) in lut.iter_mut().enumerate() {
            let norm = (i as f64) / 255.0;
            *slot = (norm.powf(exp) * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        Some(lut)
    }

    /// Applies the 5 general picture-color controls to a single `0xRRGGBB` color.
    pub fn adjust_rgb(self, rgb: u32) -> u32 {
        let s = self.clamped();
        if s.is_color_neutral() {
            return rgb & 0x00FF_FFFF;
        }
        let r = f64::from((rgb >> 16) & 0xFF) / 255.0;
        let g = f64::from((rgb >> 8) & 0xFF) / 255.0;
        let b = f64::from(rgb & 0xFF) / 255.0;

        // Standard NTSC RGB -> YIQ
        let y_in = 0.299 * r + 0.587 * g + 0.114 * b;
        let i_in = 0.595716 * r - 0.274453 * g - 0.321263 * b;
        let q_in = 0.211456 * r - 0.522591 * g + 0.311135 * b;

        let sat = 1.0 + f64::from(s.saturation) / 100.0;
        let angle = f64::from(s.hue) * std::f64::consts::PI / 100.0;
        let (sin_h, cos_h) = angle.sin_cos();
        let i_adj = (i_in * cos_h - q_in * sin_h) * sat;
        let q_adj = (i_in * sin_h + q_in * cos_h) * sat;

        let contrast = 1.0 + f64::from(s.contrast) / 100.0;
        let brightness = f64::from(s.brightness) / 200.0;
        let y_adj = (y_in - 0.5) * contrast + 0.5 + brightness;

        // YIQ -> RGB
        let mut r_out = (y_adj + 0.9563 * i_adj + 0.6210 * q_adj).clamp(0.0, 1.0);
        let mut g_out = (y_adj - 0.2721 * i_adj - 0.6474 * q_adj).clamp(0.0, 1.0);
        let mut b_out = (y_adj - 1.1070 * i_adj + 1.7046 * q_adj).clamp(0.0, 1.0);

        if s.gamma != 0 {
            let exp = 2.0_f64.powf(-f64::from(s.gamma) / 100.0);
            r_out = r_out.powf(exp);
            g_out = g_out.powf(exp);
            b_out = b_out.powf(exp);
        }

        let ro = (r_out * 255.0).round().clamp(0.0, 255.0) as u32;
        let go = (g_out * 255.0).round().clamp(0.0, 255.0) as u32;
        let bo = (b_out * 255.0).round().clamp(0.0, 255.0) as u32;
        (ro << 16) | (go << 8) | bo
    }

    /// Precomputes the adjusted 512-entry `0xAARRGGBB` lookup table for a palette.
    pub fn build_adjusted_lut(self, palette: &Palette) -> [u32; FULL_PALETTE_LEN] {
        let s = self.clamped();
        let mut out = [0u32; FULL_PALETTE_LEN];
        for (dst, &src) in out.iter_mut().zip(palette.full_colors.iter()) {
            *dst = 0xFF00_0000 | s.adjust_rgb(src);
        }
        out
    }

    /// Precomputes the adjusted 512-entry `0xAARRGGBB` table for RP2C03/04/05 VS RGB PPUs.
    pub fn build_adjusted_vs_rgb(self) -> [u32; FULL_PALETTE_LEN] {
        let s = self.clamped();
        let mut out = [0u32; FULL_PALETTE_LEN];
        for bank in 0..8usize {
            for (idx, &base) in VS_RGB.iter().enumerate() {
                let mut c = base;
                if bank & 1 != 0 {
                    c |= 0xFF0000;
                }
                if bank & 2 != 0 {
                    c |= 0x00FF00;
                }
                if bank & 4 != 0 {
                    c |= 0x0000FF;
                }
                out[bank * PALETTE_LEN + idx] = 0xFF00_0000 | s.adjust_rgb(c);
            }
        }
        out
    }
}

/// Maps a 6-bit color index through the RP2C04-0001..0004 scrambled LUT when applicable.
#[inline]
pub(crate) fn vs_color_index(color_index: u8, ppu_model: u8) -> usize {
    let idx = (color_index & 0x3F) as usize;
    if (2..=5).contains(&ppu_model) {
        VS_2C04_LUT[(ppu_model - 2) as usize][idx] as usize
    } else {
        idx
    }
}

/// BT.601 luma of an `0xRRGGBB` colour.
#[inline]
fn luma(c: u32) -> u32 {
    let r = (c >> 16) & 0xFF;
    let g = (c >> 8) & 0xFF;
    let b = c & 0xFF;
    (r * 299 + g * 587 + b * 114) / 1000
}
