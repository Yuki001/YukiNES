//! Palette behaviour and `.pal` file format (P0/P1).
//!
//! Owns what used to be `NesPalette`'s global mutable static: the active palette
//! is a value type inside `Ppu`, so instances must stay isolated. `luma` is
//! re-derived here on purpose — the test only uses the public API.

use yukines_core::ppu::palette::{
    Palette, DEFAULT, FBX_NOSTALGIA, FBX_YUV, PALETTE_LEN, PAL_FILE_LEN, SONY_CXA2025,
};

fn luma(c: u32) -> u32 {
    let r = (c >> 16) & 0xFF;
    let g = (c >> 8) & 0xFF;
    let b = c & 0xFF;
    (r * 299 + g * 587 + b * 114) / 1000
}

#[test]
fn presets_are_64_colors() {
    assert_eq!(DEFAULT.len(), PALETTE_LEN);
    assert_eq!(SONY_CXA2025.len(), PALETTE_LEN);
    assert_eq!(FBX_NOSTALGIA.len(), PALETTE_LEN);
    assert_eq!(FBX_YUV.len(), PALETTE_LEN);
    assert_eq!(Palette::default().colors(), &DEFAULT);
}

#[test]
fn pal_file_round_trips() {
    // Mirrors PaletteFileTests.PalFile_RoundTrips: a modified entry survives a
    // .pal round trip, and the file is exactly 192 bytes.
    let mut pal = Palette::default();
    let mut colors = *pal.colors();
    colors[0x16] = 0x112233;
    pal.set_colors(colors);

    let bytes = pal.to_pal_file();
    assert_eq!(bytes.len(), PAL_FILE_LEN);
    let back = Palette::from_pal_file(&bytes).unwrap();
    assert_eq!(back.colors()[0x16], 0x112233);

    pal.reset_to_default();
    assert_eq!(pal.colors(), &DEFAULT);
    assert!(Palette::from_pal_file(&bytes[..191]).is_err());
}

#[test]
fn pal_file_preserves_all_preset_colors() {
    let pal = Palette::from_colors(FBX_NOSTALGIA);
    let bytes = pal.to_pal_file();
    assert_eq!(&bytes[0..3], &[0x65, 0x65, 0x65]);
    assert_eq!(Palette::from_pal_file(&bytes).unwrap(), pal);
}

#[test]
fn lookup_applies_emphasis() {
    let pal = Palette::default();
    assert_eq!(pal.lookup(0x0F, 0), 0xFF00_0000);
    assert_eq!(pal.lookup(0x00, 0), 0xFF66_6666);
    // red emphasis darkens green and blue, leaves red untouched
    assert_eq!(pal.lookup(0x00, 1), 0xFF66_4C4C);
    // green emphasis
    assert_eq!(pal.lookup(0x00, 2), 0xFF4C_664C);
    // blue emphasis
    assert_eq!(pal.lookup(0x00, 4), 0xFF4C_4C66);
    // all three bits compound: every channel is darkened twice
    assert_eq!(pal.lookup(0x00, 7), 0xFF39_3939);
    // index is masked to 6 bits
    assert_eq!(pal.lookup(0x40, 0), pal.lookup(0x00, 0));
}

#[test]
fn monochrome_and_green_match_bt601_luma() {
    let pal = Palette::default();
    let mono = pal.monochrome();
    let green = pal.green();
    for (i, c) in DEFAULT.iter().enumerate() {
        let lum = luma(*c);
        assert_eq!(mono.colors()[i], (lum << 16) | (lum << 8) | lum);
        assert_eq!(green.colors()[i], lum << 8);
    }
}

#[test]
fn vs_lookup_uses_rp2c04_lut() {
    // Model 0/1 (2C03/2C05) index the shared VS RGB table directly.
    assert_eq!(Palette::lookup_vs(0x0D, 0, 0), 0xFF00_0000);
    // 2C04-0001 remaps index 0 to 53, which is 0xFFB6B6 (R=FF,G=B6,B=B6).
    assert_eq!(Palette::lookup_vs(0, 0, 2), 0xFFFF_B6B6);
    // Tint bits force the full channel on.
    assert_eq!(Palette::lookup_vs(0x0D, 1, 0), 0xFFFF_0000);
    assert_eq!(Palette::lookup_vs(0x0D, 7, 0), 0xFFFF_FFFF);
    // Out-of-range models leave the index untouched.
    assert_eq!(Palette::lookup_vs(0x0D, 0, 9), 0xFF00_0000);
}

#[test]
fn palette_instances_are_isolated() {
    let a = Palette::from_colors(DEFAULT);
    let b = Palette::from_colors(FBX_YUV);
    assert_ne!(a.colors(), b.colors());
    assert_eq!(a.colors(), &DEFAULT);
}

#[test]
fn palette_from_slice_rejects_short_input() {
    assert!(Palette::from_slice(&[0u32; 63]).is_err());
    let pal = Palette::from_slice(&[0x1234_5678u32; 64]).unwrap();
    assert_eq!(pal.colors()[63], 0x1234_5678);
}
