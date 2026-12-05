//! NES master palette (64 colors) and colour-emphasis handling.
//!
//! Palette state is owned per PPU instance rather than stored in a process-global static.
//! data race under parallel tests. Here the active palette is an instance value
//! owned by `Ppu`; the preset tables are immutable constants.

use crate::error::{EmuError, EmuResult};

/// Number of palette entries.
pub const PALETTE_LEN: usize = 64;
/// Size of a standard `.pal` file (64 RGB triplets).
pub const PAL_FILE_LEN: usize = PALETTE_LEN * 3;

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

/// One 64-color palette instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    colors: [u32; PALETTE_LEN],
}

impl Default for Palette {
    fn default() -> Self {
        Palette { colors: DEFAULT }
    }
}

impl Palette {
    /// Palette from an explicit 64-entry table.
    pub const fn from_colors(colors: [u32; PALETTE_LEN]) -> Self {
        Palette { colors }
    }

    /// Currently active colours (`0xRRGGBB`).
    pub fn colors(&self) -> &[u32; PALETTE_LEN] {
        &self.colors
    }

    /// Replaces all 64 entries.
    pub fn set_colors(&mut self, colors: [u32; PALETTE_LEN]) {
        self.colors = colors;
    }

    /// Restores the built-in default palette.
    pub fn reset_to_default(&mut self) {
        self.colors = DEFAULT;
    }

    /// Installs a palette from a slice, requiring at least 64 entries.
    pub fn from_slice(src: &[u32]) -> EmuResult<Self> {
        if src.len() < PALETTE_LEN {
            return Err(EmuError::Unsupported(format!(
                "palette needs 64 colors, got {}",
                src.len()
            )));
        }
        let mut colors = [0u32; PALETTE_LEN];
        colors.copy_from_slice(&src[..PALETTE_LEN]);
        Ok(Palette { colors })
    }

    /// Grayscale version of this palette (BT.601 luma).
    pub fn monochrome(&self) -> Palette {
        let mut colors = [0u32; PALETTE_LEN];
        for (i, c) in self.colors.iter().enumerate() {
            let lum = luma(*c);
            colors[i] = (lum << 16) | (lum << 8) | lum;
        }
        Palette { colors }
    }

    /// Green-phosphor version of this palette.
    pub fn green(&self) -> Palette {
        let mut colors = [0u32; PALETTE_LEN];
        for (i, c) in self.colors.iter().enumerate() {
            colors[i] = luma(*c) << 8;
        }
        Palette { colors }
    }

    /// Serializes the active palette as a standard 192-byte `.pal` image.
    pub fn to_pal_file(&self) -> [u8; PAL_FILE_LEN] {
        let mut data = [0u8; PAL_FILE_LEN];
        for (i, c) in self.colors.iter().enumerate() {
            data[i * 3] = ((c >> 16) & 0xFF) as u8;
            data[i * 3 + 1] = ((c >> 8) & 0xFF) as u8;
            data[i * 3 + 2] = (c & 0xFF) as u8;
        }
        data
    }

    /// Loads a 192-byte `.pal` file (64 RGB triplets).
    pub fn from_pal_file(data: &[u8]) -> EmuResult<Palette> {
        if data.len() < PAL_FILE_LEN {
            return Err(EmuError::invalid_rom(".pal file too short"));
        }
        let mut colors = [0u32; PALETTE_LEN];
        for (i, c) in colors.iter_mut().enumerate() {
            *c = ((data[i * 3] as u32) << 16)
                | ((data[i * 3 + 1] as u32) << 8)
                | data[i * 3 + 2] as u32;
        }
        Ok(Palette { colors })
    }

    /// Looks up a 6-bit palette value and applies `$2001` emphasis bits
    /// (bit0 = red, bit1 = green, bit2 = blue). Returns `0xAARRGGBB`.
    pub fn lookup(&self, color_index: u8, tint_bits: u8) -> u32 {
        let c = self.colors[(color_index & 0x3F) as usize];
        let mut r = (c >> 16) & 0xFF;
        let mut g = (c >> 8) & 0xFF;
        let mut b = c & 0xFF;
        if tint_bits != 0 {
            // each emphasis bit intensifies one channel and darkens the others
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
        0xFF00_0000 | (r << 16) | (g << 8) | b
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

/// BT.601 luma of an `0xRRGGBB` colour.
#[inline]
fn luma(c: u32) -> u32 {
    let r = (c >> 16) & 0xFF;
    let g = (c >> 8) & 0xFF;
    let b = c & 0xFF;
    (r * 299 + g * 587 + b * 114) / 1000
}
