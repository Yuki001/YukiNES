//! Palette behaviour and `.pal` file format (P0/P1).
//!
//! Owns what used to be `NesPalette`'s global mutable static: the active palette
//! is a value type inside `Ppu`, so instances must stay isolated. `luma` is
//! re-derived here on purpose — the test only uses the public API.

use yukines_core::ppu::palette::{
    Palette, VideoColorSettings, DEFAULT, FBX_NOSTALGIA, FBX_YUV, FULL_PALETTE_LEN,
    FULL_PAL_FILE_LEN, PALETTE_LEN, PAL_FILE_LEN, SONY_CXA2025,
};

fn luma(c: u32) -> u32 {
    let r = (c >> 16) & 0xFF;
    let g = (c >> 8) & 0xFF;
    let b = c & 0xFF;
    (r * 299 + g * 587 + b * 114) / 1000
}

#[test]
fn forced_blank_uses_the_same_palette_mirrors_as_ppudata() {
    use yukines_core::{Bus, Emulator};
    use yukines_tests::synthetic_rom::{build, Spec};

    fn point_at(bus: &mut Bus, low: u8) {
        bus.cpu_write(0x2006, 0x3F, 0);
        bus.cpu_write(0x2006, low, 0);
        // Allow the address transfer and the previous $2007 read to finish.
        for _ in 0..6 {
            bus.tick_ppu();
        }
    }

    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&build(Spec::default()), "blank-palette.nes")
        .unwrap();
    let bus = emu.bus_mut();
    // Give the four shared entries distinct colors. Neighboring sprite
    // colors must remain independent of their background counterparts.
    for index in [0x00, 0x04, 0x08, 0x0C, 0x01, 0x11] {
        point_at(bus, index);
        bus.cpu_write(0x2007, 0x20 + index, 0);
    }
    for (index, expected) in [
        (0x10, 0x20),
        (0x14, 0x24),
        (0x18, 0x28),
        (0x1C, 0x2C),
        (0x38, 0x28),
        (0x11, 0x31),
        (0x01, 0x21),
    ] {
        point_at(bus, index);
        let x = (bus.ppu.dot - 2) as usize;
        let color = bus.cpu_read(0x2007, 0) & 0x3F;
        assert_eq!(color, expected, "read $3F{index:02X}");
        assert_eq!(
            bus.ppu.raw_pixels[x],
            u16::from(color),
            "pixel $3F{index:02X}"
        );
    }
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

#[test]
fn pal_file_512_color_round_trip_and_emphasis_lookup() {
    let mut raw = vec![0u8; FULL_PAL_FILE_LEN];
    for bank in 0..8usize {
        for color in 0..PALETTE_LEN {
            let idx = bank * PALETTE_LEN + color;
            raw[idx * 3] = (bank as u8 * 30).wrapping_add(10);
            raw[idx * 3 + 1] = (color as u8 * 3).wrapping_add(5);
            raw[idx * 3 + 2] = ((bank as u8) << 4) | (color as u8 & 0x0F);
        }
    }
    let pal = Palette::from_pal_file(&raw).expect("1536-byte 512-color .pal must parse");
    assert!(pal.has_full_emphasis());
    assert_eq!(pal.full_colors().len(), FULL_PALETTE_LEN);
    assert_eq!(pal.to_full_pal_file().as_slice(), raw.as_slice());
    assert_eq!(pal.to_pal_bytes(), raw);

    // Every emphasis bank 0..=7 must return its exact custom RGB rather than a 3/4 approximation.
    for bank in 0..8u8 {
        for color in [0x00u8, 0x16, 0x20, 0x3F] {
            let idx = (bank as usize) * PALETTE_LEN + (color as usize);
            let expected = 0xFF00_0000
                | ((raw[idx * 3] as u32) << 16)
                | ((raw[idx * 3 + 1] as u32) << 8)
                | (raw[idx * 3 + 2] as u32);
            assert_eq!(pal.lookup(color, bank), expected, "bank={bank} color={color:#04X}");
        }
    }

    // Monochrome and green transforms preserve full 512-color tables.
    let mono = pal.monochrome();
    assert!(mono.has_full_emphasis());
    let green = pal.green();
    assert!(green.has_full_emphasis());
    let sample_luma = luma(pal.full_colors()[3 * PALETTE_LEN + 0x16]);
    assert_eq!(
        mono.lookup(0x16, 3),
        0xFF00_0000 | (sample_luma << 16) | (sample_luma << 8) | sample_luma
    );
    assert_eq!(green.lookup(0x16, 3), 0xFF00_0000 | (sample_luma << 8));

    // Standard 192-byte .pal files serialize back to 192 bytes.
    let small = Palette::from_pal_file(&raw[..PAL_FILE_LEN]).unwrap();
    assert!(!small.has_full_emphasis());
    assert_eq!(small.to_pal_bytes().len(), PAL_FILE_LEN);

    // Editing one base color via set_base_color preserves all 448 explicit emphasis entries.
    let mut edited = pal;
    edited.set_base_color(0x16, 0xABCDEF);
    assert!(edited.has_full_emphasis());
    assert_eq!(edited.lookup(0x16, 0), 0xFFAB_CDEF);
    for bank in 1..8u8 {
        assert_eq!(
            edited.lookup(0x16, bank),
            pal.lookup(0x16, bank),
            "bank {bank} must remain verbatim on 512-color palette"
        );
    }

    // On a 64-color palette, set_base_color updates synthesized emphasis for that entry.
    let mut edited_small = small;
    edited_small.set_base_color(0x00, 0x808080);
    assert!(!edited_small.has_full_emphasis());
    assert_eq!(edited_small.lookup(0x00, 0), 0xFF80_8080);
    assert_eq!(edited_small.lookup(0x00, 1), 0xFF80_6060);
}

#[test]
fn video_color_settings_neutral_and_controls() {
    let neutral = VideoColorSettings::default();
    assert!(neutral.is_color_neutral());
    assert!(neutral.is_composite_neutral());
    assert_eq!(neutral.adjust_rgb(0xB81E1E), 0xB81E1E);

    // Saturation = -100 produces pure grayscale (R == G == B).
    let gray = VideoColorSettings {
        saturation: -100,
        ..Default::default()
    }
    .adjust_rgb(0xD03020);
    let (r, g, b) = ((gray >> 16) & 0xFF, (gray >> 8) & 0xFF, gray & 0xFF);
    assert_eq!(r, g);
    assert_eq!(g, b);

    // Brightness raises/lowers mid-gray luma.
    let mid = 0x808080;
    let bright = VideoColorSettings {
        brightness: 50,
        ..Default::default()
    }
    .adjust_rgb(mid);
    let dark = VideoColorSettings {
        brightness: -50,
        ..Default::default()
    }
    .adjust_rgb(mid);
    assert!(luma(bright) > luma(mid) + 40);
    assert!(luma(dark) + 40 < luma(mid));

    // Contrast widens separation between dark and bright grays.
    let hi_c = VideoColorSettings {
        contrast: 60,
        ..Default::default()
    };
    let sep_hi = luma(hi_c.adjust_rgb(0xB0B0B0)) - luma(hi_c.adjust_rgb(0x505050));
    let sep_base = luma(0xB0B0B0) - luma(0x505050);
    assert!(sep_hi > sep_base + 30);

    // Gamma brightens midtones while anchoring black and white.
    let hi_g = VideoColorSettings {
        gamma: 80,
        ..Default::default()
    };
    assert_eq!(hi_g.adjust_rgb(0x000000), 0x000000);
    assert_eq!(hi_g.adjust_rgb(0xFFFFFF), 0xFFFFFF);
    assert!(luma(hi_g.adjust_rgb(0x808080)) > luma(0x808080) + 30);

    // Hue = 100 (180 degrees) rotates red toward cyan.
    let rotated = VideoColorSettings {
        hue: 100,
        ..Default::default()
    }
    .adjust_rgb(0xD03030);
    assert!(((rotated >> 16) & 0xFF) < (rotated & 0xFF));
}
