pub use yukines_core::ppu::Palette;
pub use yukines_core::audio::ymf288::read_adpcm_rom as read_epsm_adpcm_rom;
pub use yukines_core::rom::{Cheat, CheatFile, GameGenie, ProActionRocky};

pub use yukines_core::rom::patcher::{apply_patch_by_path, find_auto_patches, patch_format, try_auto_patch};

use yukines_core::error::{EmuError, EmuResult};
use yukines_core::ppu::palette::{self, pally};
use yukines_core::rom::{loader, patcher};

/// Reads a VT369 firmware file and checks its length before it is applied.
pub fn read_vt369_bios(
    path: &std::path::Path,
) -> EmuResult<[u8; yukines_core::vt::VT369_BIOS_SIZE]> {
    std::fs::read(path)
        .map_err(|error| EmuError::MissingBios(format!("VT369 BIOS {}: {error}", path.display())))?
        .try_into()
        .map_err(|_| {
            EmuError::invalid_rom(format!(
                "VT369 BIOS {} must be exactly 4096 bytes.",
                path.display()
            ))
        })
}

/// Preset order is shared by desktop selectors and the Libretro palette option.
/// Keep the six original IDs stable for existing callers.
pub const PALETTE_64_COUNT: usize = 6;

pub struct PalettePreset {
    pub name: &'static str,
    pub load: fn() -> Palette,
}

impl PalettePreset {
    const fn new(name: &'static str, load: fn() -> Palette) -> Self {
        Self { name, load }
    }
}

pub const PALETTE_PRESETS: &[PalettePreset] = &[
    PalettePreset::new("Default", Palette::default),
    PalettePreset::new("Sony CXA2025AS", || Palette::from_colors(palette::SONY_CXA2025)),
    PalettePreset::new("Firebrandx Nostalgia (FBX)", || Palette::from_colors(palette::FBX_NOSTALGIA)),
    PalettePreset::new("Firebrandx YUV", || Palette::from_colors(palette::FBX_YUV)),
    PalettePreset::new("Monochrome", || Palette::default().monochrome()),
    PalettePreset::new("Green", || Palette::default().green()),
    PalettePreset::new("2C02 Default", || Palette::from_full_colors(pally::P2C02_DEFAULT)),
    PalettePreset::new("2C02G-J", || Palette::from_full_colors(pally::P2C02G_J)),
    PalettePreset::new("2C02G-U", || Palette::from_full_colors(pally::P2C02G_U)),
    PalettePreset::new("2C07-PAL", || Palette::from_full_colors(pally::P2C07_PAL)),
    PalettePreset::new("2C03-RGB", || Palette::from_full_colors(pally::P2C03_RGB)),
    PalettePreset::new("2C02G NTSC", || Palette::from_full_colors(pally::P2C02G_NTSC)),
    PalettePreset::new("Pally 2C07 (PAL)", || Palette::from_full_colors(pally::PALLY_2C07_PAL)),
    PalettePreset::new("Persune-Neutral", || Palette::from_full_colors(pally::PERSUNE_NEUTRAL)),
    PalettePreset::new("2C05-99", || Palette::from_full_colors(pally::P2C05_99)),
];

pub fn palette_preset(id: u32) -> Option<Palette> {
    PALETTE_PRESETS.get(id as usize).map(|preset| (preset.load)())
}

pub fn palette_from_pal(data: &[u8]) -> EmuResult<Palette> {
    Palette::from_pal_file(data)
}

pub fn apply_patch(format: u32, rom: &[u8], patch: &[u8]) -> EmuResult<Vec<u8>> {
    match format {
        0 => patcher::apply_ips(rom, patch),
        1 => patcher::apply_ups(rom, patch),
        2 => patcher::apply_bps(rom, patch),
        3 => patcher::apply_vcdiff(rom, patch),
        _ => Err(EmuError::invalid_patch(
            "Unknown patch format; expected IPS (0), UPS (1), BPS (2) or VCDIFF/xdelta3 (3).",
        )),
    }
}

/// The editable header fields. Bytes 9–15 retain format-specific and reserved bits
/// so an editor can round-trip an image without losing metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InesHeader {
    pub nes2: bool,
    pub mapper: u16,
    pub submapper: u8,
    pub prg_size_byte: u8,
    pub chr_size_byte: u8,
    pub flags6_low: u8,
    pub flags7_low: u8,
    pub byte8_ines: u8,
    pub tail: [u8; 7],
}

impl InesHeader {
    pub fn parse(data: &[u8]) -> EmuResult<Self> {
        if !loader::is_ines(data) {
            return Err(EmuError::invalid_rom(
                "Expected a 16-byte iNES or NES 2.0 header.",
            ));
        }
        let nes2 = data[7] & 0x0c == 8;
        let mut mapper = u16::from((data[7] & 0xf0) | (data[6] >> 4));
        if nes2 {
            mapper |= u16::from(data[8] & 0xf) << 8;
        }
        let header = Self {
            nes2,
            mapper,
            submapper: if nes2 { data[8] >> 4 } else { 0 },
            prg_size_byte: data[4],
            chr_size_byte: data[5],
            flags6_low: data[6] & 0xf,
            flags7_low: data[7] & if nes2 { 3 } else { 0xf },
            byte8_ines: if nes2 { 0 } else { data[8] },
            tail: data[9..16].try_into().expect("checked header length"),
        };
        header.minimum_image_len()?;
        Ok(header)
    }

    pub fn build(self) -> EmuResult<[u8; 16]> {
        let mapper_limit = if self.nes2 { 0xfff } else { 0xff };
        if self.mapper > mapper_limit
            || self.flags6_low > 0xf
            || (self.nes2 && (self.submapper > 0xf || self.flags7_low > 3))
            || (!self.nes2
                && (self.submapper != 0 || self.flags7_low > 0xf || self.flags7_low & 0xc == 8))
        {
            return Err(EmuError::invalid_rom(
                "Header fields exceed the selected format.",
            ));
        }
        self.minimum_image_len()?;
        let mut bytes = *b"NES\x1a\0\0\0\0\0\0\0\0\0\0\0\0";
        bytes[4] = self.prg_size_byte;
        bytes[5] = self.chr_size_byte;
        bytes[6] = ((self.mapper as u8) << 4) | self.flags6_low;
        bytes[7] = (self.mapper as u8 & 0xf0) | self.flags7_low | if self.nes2 { 8 } else { 0 };
        bytes[8] = if self.nes2 {
            (self.submapper << 4) | (self.mapper >> 8) as u8
        } else {
            self.byte8_ines
        };
        bytes[9..].copy_from_slice(&self.tail);
        Ok(bytes)
    }

    /// Validate declared sizes without allocating PRG/CHR buffers.
    pub fn minimum_image_len(self) -> EmuResult<u64> {
        fn size(lsb: u8, msb: u8, unit: u64) -> Option<u64> {
            if msb == 15 {
                1u64.checked_shl(u32::from(lsb >> 2))?
                    .checked_mul(u64::from(2 * (lsb & 3) + 1))
            } else {
                Some(u64::from(u16::from_le_bytes([lsb, msb])) * unit)
            }
        }
        let sizes = if self.nes2 { self.tail[0] } else { 0 };
        let prg = size(self.prg_size_byte, sizes & 15, 16384);
        let chr = size(self.chr_size_byte, sizes >> 4, 8192);
        let fixed: u64 = if self.flags6_low & 4 == 0 { 16 } else { 528 };
        prg.zip(chr)
            .and_then(|(prg, chr)| fixed.checked_add(prg)?.checked_add(chr))
            .ok_or_else(|| EmuError::invalid_rom("iNES image size overflows."))
    }

    pub fn validate_image_len(self, length: u64) -> EmuResult<()> {
        self.build()?;
        if length < self.minimum_image_len()? {
            return Err(EmuError::invalid_rom(
                "Image is shorter than the declared trainer, PRG and CHR sizes.",
            ));
        }
        Ok(())
    }
}
