//! VT01 red/cyan STN LCD palette.

pub(crate) const VT01_STN: [u32; 64] = {
    // floor(255 * (level / 3)^0.675), for each of the four input levels.
    const LEVEL: [u32; 4] = [0, 121, 193, 255];
    let mut colors = [0; 64];
    let mut index = 0;
    while index < colors.len() {
        let red = LEVEL[(index >> 4) & 3];
        let cyan = LEVEL[(index >> 2) & 3];
        colors[index] = (red << 16) | (cyan << 8) | cyan;
        index += 1;
    }
    colors
};

// The three GFX.cpp curves: original NTSC, new NTSC/PAL, and mixed old/new.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Vt03PaletteStyle {
    #[default]
    Ntsc,
    Hardware,
    EmuVt,
}

pub(crate) fn vt03_color_table(style: Vt03PaletteStyle, submapper: u8) -> &'static [u32; 4096] {
    use std::sync::LazyLock;

    static NTSC: LazyLock<[u32; 4096]> = LazyLock::new(|| vt03_colors(Vt03PaletteStyle::Ntsc, 0));
    static HARDWARE: LazyLock<[u32; 4096]> =
        LazyLock::new(|| vt03_colors(Vt03PaletteStyle::Hardware, 0));
    static EMUVT: LazyLock<[u32; 4096]> = LazyLock::new(|| vt03_colors(Vt03PaletteStyle::EmuVt, 0));
    static EMUVT_SUBMAPPER_3: LazyLock<[u32; 4096]> =
        LazyLock::new(|| vt03_colors(Vt03PaletteStyle::EmuVt, 3));
    match style {
        Vt03PaletteStyle::Ntsc => &NTSC,
        Vt03PaletteStyle::Hardware => &HARDWARE,
        Vt03PaletteStyle::EmuVt if submapper == 3 => &EMUVT_SUBMAPPER_3,
        Vt03PaletteStyle::EmuVt => &EMUVT,
    }
}

/// Generate the 4096 opaque ARGB colors for the VT32 RGB444 palette.
pub fn vt32_colors(remove_blueish_cast: bool) -> [u32; 4096] {
    std::array::from_fn(|code| {
        let mut red = (code & 15) as u32;
        if remove_blueish_cast {
            red = (red * 15 / 13).min(15);
        }
        let green = ((code >> 4) & 15) as u32;
        let blue = (code >> 8) as u32;
        0xFF000000 | ((red * 255 / 15) << 16) | ((green * 255 / 15) << 8) | (blue * 255 / 15)
    })
}

/// Generate the 4096 opaque ARGB colors for the VT03 Y/C palette.
/// The mixed curve has a few submapper-3 hue exceptions.
pub fn vt03_colors(style: Vt03PaletteStyle, submapper: u8) -> [u32; 4096] {
    std::array::from_fn(|code| {
        const ALT_PHASE: [i32; 16] = [13, 7, 8, 9, 10, 11, 12, 1, 2, 3, 4, 5, 6, 0, 14, 15];
        let mut phase = (code & 15) as i32;
        let mut luma = ((code >> 4) & 15) as i32;
        let mut chroma = (code >> 8) as i32;
        if luma < (chroma + 1) >> 1 || luma > 15 - (chroma >> 1) {
            phase = ALT_PHASE[phase as usize];
            chroma = 16 - chroma;
            luma = (luma - 8) & 15;
        }
        let offset = match style {
            Vt03PaletteStyle::Ntsc => 0.0,
            Vt03PaletteStyle::Hardware => -10.0,
            Vt03PaletteStyle::EmuVt => {
                let ntsc = phase == 12
                    || matches!(
                        code,
                        0x261
                            | 0x3B6
                            | 0x3D6
                            | 0x466
                            | 0x486
                            | 0x4A6
                            | 0x522
                            | 0x586
                            | 0x588
                            | 0x5C6
                            | 0x665
                            | 0x6B6
                            | 0x73C
                            | 0x82C
                            | 0x846
                            | 0x885
                            | 0x8A6
                            | 0x92C
                            | 0x94C
                            | 0xA1C
                            | 0xA2C
                            | 0xA65
                            | 0xB2C
                            | 0xB3C
                            | 0xB88
                            | 0xB98
                            | 0xC1C
                            | 0xC25
                            | 0xD0C
                            | 0xDEB
                            | 0xE13
                            | 0xEEC
                    )
                    || submapper == 3 && matches!(code, 0x4D6 | 0x71C | 0x732 | 0xAA8);
                (if ntsc { 0.0 } else { -13.0 }) - if code == 0x5D7 { 10.0 } else { 0.0 }
            }
        };
        let angle = ((((phase - 2) as f64 * 30.0) + offset) * std::f64::consts::PI / 180.0) as f32;
        let luma = luma as f32 / 15.0;
        let chroma = chroma as f32 / 30.0;
        let y = match phase {
            0 => luma + chroma,
            13 => luma - chroma,
            14.. => 0.0,
            _ => luma,
        } as f64;
        let c = if (1..=12).contains(&phase) {
            chroma
        } else {
            0.0
        };
        let v = (angle.sin() * c) as f64;
        let u = (angle.cos() * c) as f64;
        let component = |signal: f64| {
            let mut value =
                ((signal as f32 as f64 - 4.0 / 15.0) / (1.0 - 4.0 / 15.0) * 15.0 / 13.0) as f32;
            if code == 0x0D0 {
                value = 1.0;
            }
            if style != Vt03PaletteStyle::Hardware {
                value = ((f64::from(value) - 0.075) / 0.925) as f32;
            }
            (value.clamp(0.0, 1.0) * 255.0) as u32
        };
        0xFF000000
            | (component(y + 1.1400 * v) << 16)
            | (component(y - 0.5807 * v - 0.3940 * u) << 8)
            | component(y + 2.0290 * u)
    })
}

/// VT369 RGB555 to opaque ARGB8888, with the reference's integer scaling.
pub fn vt369_colors() -> &'static [u32; 32768] {
    static COLORS: std::sync::OnceLock<[u32; 32768]> = std::sync::OnceLock::new();
    COLORS.get_or_init(|| {
        std::array::from_fn(|index| {
            let index = index as u32;
            let red = ((index >> 10) & 31) * 255 / 31;
            let green = ((index >> 5) & 31) * 255 / 31;
            let blue = (index & 31) * 255 / 31;
            0xFF00_0000 | red << 16 | green << 8 | blue
        })
    })
}
