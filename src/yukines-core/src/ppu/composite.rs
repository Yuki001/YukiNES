//! Hardware-accurate NES 2C02 (NTSC) and 2C07 (PAL) composite / S-Video
//! signal encoder and demodulator.
//!
//! Operates directly on the PPU's 9-bit raw output (`color_index | (emphasis << 6)`)
//! to synthesize the 12-phase subcarrier waveform using measured 2C02 voltage
//! levels, then demodulates it into a 512×240 ARGB8888 framebuffer (`2×`
//! horizontal oversampling) preserving real chroma/luma crosstalk, dot crawl,
//! NTSC artifact colors, S-Video separation, and PAL alternating-V delay-line
//! chroma blending.

use crate::ppu::palette::VideoColorSettings;
use crate::ppu::{FB_HEIGHT, FB_WIDTH};
use crate::Machine;

/// Output width of the composite video decoder (`2×` horizontal resolution).
pub const COMPOSITE_WIDTH: usize = FB_WIDTH * 2;
/// Output height of the composite video decoder.
pub const COMPOSITE_HEIGHT: usize = FB_HEIGHT;

const NTSC_SAMPLES_PER_PIXEL: usize = 8;
const NTSC_LINE_SAMPLES: usize = FB_WIDTH * NTSC_SAMPLES_PER_PIXEL;
const NTSC_RES_DIVIDER: usize = NTSC_SAMPLES_PER_PIXEL / 2; // 4 samples per output pixel -> 512 px/line

// PAL 2C07 pixel clock is f_master/5 and color subcarrier is f_master/6,
// giving 5/6 subcarrier cycles = 10/12 phases per pixel.
const PAL_SAMPLES_PER_PIXEL: usize = 10;
const PAL_LINE_SAMPLES: usize = FB_WIDTH * PAL_SAMPLES_PER_PIXEL;
const PAL_RES_DIVIDER: usize = PAL_SAMPLES_PER_PIXEL / 2; // 5 samples per output pixel -> 512 px/line

/// Composite video signal simulation mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum CompositeVideoMode {
    /// Disabled; output the clean 256×240 RGB palette framebuffer.
    #[default]
    Off = 0,
    /// Automatically choose NTSC Composite (NTSC/Dendy) or PAL Composite (PAL).
    Auto = 1,
    /// 2C02 NTSC composite signal (luma/chroma crosstalk, dot crawl, artifacts).
    NtscComposite = 2,
    /// 2C02 NTSC S-Video (separated luma and chroma; sharp edges, true 2C02 gamut).
    NtscSVideo = 3,
    /// 2C07 PAL composite signal (alternating-V subcarrier + 1H chroma delay line).
    PalComposite = 4,
}

impl CompositeVideoMode {
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    pub const fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Auto,
            2 => Self::NtscComposite,
            3 => Self::NtscSVideo,
            4 => Self::PalComposite,
            _ => Self::Off,
        }
    }

    /// Resolves `Auto` against the active console region.
    pub const fn resolve(self, machine: Machine) -> Self {
        match self {
            Self::Auto => match machine {
                Machine::Pal => Self::PalComposite,
                Machine::Ntsc | Machine::Dendy => Self::NtscComposite,
            },
            other => other,
        }
    }
}

/// Emphasis phase masks over the 12-step subcarrier cycle.
/// Bit 0 = red emphasis, bit 1 = green emphasis, bit 2 = blue emphasis.
const EMPHASIS_LUT_NTSC: [u16; 8] = [
    0b0000_0000_0000,
    0b0000_0011_1111, // R
    0b0011_1111_0000, // G
    0b0011_1111_1111, // R+G
    0b1111_0000_0011, // B
    0b1111_0011_1111, // R+B
    0b1111_1111_0011, // G+B
    0b1111_1111_1111, // R+G+B
];

/// PAL 2C07 swaps the red (bit 0) and green (bit 1) emphasis wiring.
const EMPHASIS_LUT_PAL_EVEN: [u16; 8] = [
    0b0000_0000_0000,
    0b0011_1111_0000, // bit 0 -> G on 2C07
    0b0000_0011_1111, // bit 1 -> R on 2C07
    0b0011_1111_1111,
    0b1111_0000_0011, // B
    0b1111_1111_0011,
    0b1111_0011_1111,
    0b1111_1111_1111,
];

/// Mirrors a 12-phase bitmask across the PAL demodulator's U axis (`sin(p + 7)`),
/// which maps `p -> (4 - p) mod 12` so U is preserved and V negates cleanly on
/// V-alternating odd scanlines.
const fn mirror_phase_mask(mask: u16) -> u16 {
    let mut out = 0u16;
    let mut p = 0usize;
    while p < 12 {
        if ((mask >> p) & 1) != 0 {
            let mp = (16 - p) % 12;
            out |= 1 << mp;
        }
        p += 1;
    }
    out
}

const EMPHASIS_LUT_PAL_ODD: [u16; 8] = [
    mirror_phase_mask(EMPHASIS_LUT_PAL_EVEN[0]),
    mirror_phase_mask(EMPHASIS_LUT_PAL_EVEN[1]),
    mirror_phase_mask(EMPHASIS_LUT_PAL_EVEN[2]),
    mirror_phase_mask(EMPHASIS_LUT_PAL_EVEN[3]),
    mirror_phase_mask(EMPHASIS_LUT_PAL_EVEN[4]),
    mirror_phase_mask(EMPHASIS_LUT_PAL_EVEN[5]),
    mirror_phase_mask(EMPHASIS_LUT_PAL_EVEN[6]),
    mirror_phase_mask(EMPHASIS_LUT_PAL_EVEN[7]),
];

/// 12-phase sine table scaled by 128 (`round(128 * sin(2*pi*i/12))`), repeated
/// across 36 entries for wrap-free indexing.
const SIN12: [i32; 36] = [
    0, 64, 111, 128, 111, 64, 0, -64, -111, -128, -111, -64,
    0, 64, 111, 128, 111, 64, 0, -64, -111, -128, -111, -64,
    0, 64, 111, 128, 111, 64, 0, -64, -111, -128, -111, -64,
];

/// Stateful composite video decoder with reusable output buffer.
#[derive(Clone, Debug)]
pub struct CompositeDecoder {
    signal_low: [i8; 128],
    signal_high: [i8; 128],
    output: Box<[u32; COMPOSITE_WIDTH * COMPOSITE_HEIGHT]>,
    merge_scratch: Box<[u32; COMPOSITE_WIDTH]>,
    pal_prev_u: Box<[i32; COMPOSITE_WIDTH]>,
    pal_prev_v: Box<[i32; COMPOSITE_WIDTH]>,
}

impl Default for CompositeDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl CompositeDecoder {
    pub fn new() -> Self {
        // Measured terminated 2C02 output voltages (unattenuated and emphasized).
        const LUMA_LOW: [[f64; 4]; 2] = [
            [0.228, 0.312, 0.552, 0.880],
            [0.192, 0.256, 0.448, 0.712],
        ];
        const LUMA_HIGH: [[f64; 4]; 2] = [
            [0.616, 0.840, 1.100, 1.100],
            [0.500, 0.676, 0.896, 0.896],
        ];
        let blank = LUMA_LOW[0][1];
        let white = LUMA_HIGH[0][3];
        let span = white - blank;

        let mut signal_low = [0i8; 128];
        let mut signal_high = [0i8; 128];
        for atten in 0..=1usize {
            for color in 0..64usize {
                let row = color >> 4;
                let hue = color & 0x0F;
                let (lo, hi) = match hue {
                    0x00 => {
                        let v = LUMA_HIGH[atten][row];
                        (v, v)
                    }
                    0x0D => {
                        let v = LUMA_LOW[atten][row];
                        (v, v)
                    }
                    0x0E | 0x0F => (blank, blank),
                    _ => (LUMA_LOW[atten][row], LUMA_HIGH[atten][row]),
                };
                let idx = (atten << 6) | color;
                signal_low[idx] = (((lo - blank) / span) * 100.0).floor() as i8;
                signal_high[idx] = (((hi - blank) / span) * 100.0).floor() as i8;
            }
        }

        Self {
            signal_low,
            signal_high,
            output: Box::new([0xFF00_0000; COMPOSITE_WIDTH * COMPOSITE_HEIGHT]),
            merge_scratch: Box::new([0xFF00_0000; COMPOSITE_WIDTH]),
            pal_prev_u: Box::new([0; COMPOSITE_WIDTH]),
            pal_prev_v: Box::new([0; COMPOSITE_WIDTH]),
        }
    }

    /// Borrow the decoded 512×240 ARGB8888 framebuffer.
    pub fn pixels(&self) -> &[u32] {
        &self.output[..]
    }

    /// Decodes a 256×240 9-bit raw PPU buffer (`color | (emphasis << 6)`) into
    /// the internal 512×240 ARGB8888 output buffer using stock signal settings.
    pub fn decode(
        &mut self,
        raw_pixels: &[u16; FB_WIDTH * FB_HEIGHT],
        mode: CompositeVideoMode,
        machine: Machine,
        start_phase: u8,
        prev_phase: u8,
        merge_fields: bool,
    ) {
        self.decode_with_settings(
            raw_pixels,
            mode,
            machine,
            start_phase,
            prev_phase,
            merge_fields,
            VideoColorSettings::default(),
        );
    }

    /// Decodes a 256×240 9-bit raw PPU buffer with full color and composite
    /// signal tuning parameters.
    #[allow(clippy::too_many_arguments)]
    pub fn decode_with_settings(
        &mut self,
        raw_pixels: &[u16; FB_WIDTH * FB_HEIGHT],
        mode: CompositeVideoMode,
        machine: Machine,
        start_phase: u8,
        prev_phase: u8,
        merge_fields: bool,
        settings: VideoColorSettings,
    ) {
        let settings = settings.clamped();
        let resolved = mode.resolve(machine);
        if settings.is_composite_neutral() {
            match resolved {
                CompositeVideoMode::Off => {}
                CompositeVideoMode::NtscComposite => {
                    self.decode_ntsc(raw_pixels, start_phase, prev_phase, merge_fields, false);
                }
                CompositeVideoMode::NtscSVideo => {
                    self.decode_ntsc(raw_pixels, start_phase, prev_phase, false, true);
                }
                CompositeVideoMode::PalComposite => {
                    self.decode_pal(raw_pixels, start_phase, merge_fields);
                }
                CompositeVideoMode::Auto => unreachable!(),
            }
            return;
        }
        let tuning = CompositeTuning::new(settings);
        match resolved {
            CompositeVideoMode::Off => {}
            CompositeVideoMode::NtscComposite => {
                self.decode_ntsc_tuned(
                    raw_pixels,
                    start_phase,
                    prev_phase,
                    merge_fields,
                    false,
                    &tuning,
                );
            }
            CompositeVideoMode::NtscSVideo => {
                self.decode_ntsc_tuned(raw_pixels, start_phase, prev_phase, false, true, &tuning);
            }
            CompositeVideoMode::PalComposite => {
                self.decode_pal_tuned(raw_pixels, start_phase, merge_fields, &tuning);
            }
            CompositeVideoMode::Auto => unreachable!(),
        }
    }

    /// Synthesizes one scanline's waveform (`FB_WIDTH * SPP` samples) for either
    /// composite or separated luma/chroma (S-Video).
    #[inline]
    fn synthesize_line<const SPP: usize>(
        &self,
        raw_row: &[u16],
        start_phase: usize,
        pal_emphasis: bool,
        flip_v_phase: bool,
        composite_out: &mut [i8],
        luma_out: Option<&mut [i8]>,
    ) {
        let emph_lut = if pal_emphasis {
            if flip_v_phase {
                &EMPHASIS_LUT_PAL_ODD
            } else {
                &EMPHASIS_LUT_PAL_EVEN
            }
        } else {
            &EMPHASIS_LUT_NTSC
        };
        let mut luma_out = luma_out;
        let mut phase = start_phase % 12;

        for (x, &ppu_word) in raw_row.iter().enumerate() {
            let color = (ppu_word & 0x3F) as usize;
            let emphasis = ((ppu_word >> 6) & 0x07) as usize;
            let hue = color & 0x0F;
            let base = x * SPP;

            let emph_mask = emph_lut[emphasis];
            let has_chroma = (1..=12).contains(&hue);

            let eff_hue = if flip_v_phase && has_chroma {
                // Reflection of `[hue, hue + 5]` under `p -> (4 - p) mod 12`
                // maps the high half-cycle to `[(11 - hue) mod 12, (4 - hue) mod 12]`.
                let h = (23 - hue) % 12;
                if h == 0 { 12 } else { h }
            } else {
                hue
            };

            let mut p = phase;
            if let Some(ref mut y_buf) = luma_out {
                for j in 0..SPP {
                    let atten = usize::from(((emph_mask >> p) & 1) != 0);
                    let idx = (atten << 6) | color;
                    let lo = self.signal_low[idx];
                    let hi = self.signal_high[idx];
                    let dc = ((i32::from(lo) + i32::from(hi)) >> 1) as i8;
                    y_buf[base + j] = dc;
                    let high_half = if has_chroma {
                        ((p + 12 - eff_hue) % 12) < 6
                    } else {
                        true
                    };
                    let wave = if high_half { hi } else { lo };
                    composite_out[base + j] = wave.saturating_sub(dc);
                    p += 1;
                    if p == 12 {
                        p = 0;
                    }
                }
            } else {
                for j in 0..SPP {
                    let atten = usize::from(((emph_mask >> p) & 1) != 0);
                    let idx = (atten << 6) | color;
                    let high_half = if has_chroma {
                        ((p + 12 - eff_hue) % 12) < 6
                    } else {
                        true
                    };
                    composite_out[base + j] = if high_half {
                        self.signal_high[idx]
                    } else {
                        self.signal_low[idx]
                    };
                    p += 1;
                    if p == 12 {
                        p = 0;
                    }
                }
            }

            phase = p;
        }
    }

    fn decode_ntsc(
        &mut self,
        raw_pixels: &[u16; FB_WIDTH * FB_HEIGHT],
        start_phase: u8,
        prev_phase: u8,
        merge_fields: bool,
        svideo: bool,
    ) {
        let mut comp_sig = [0i8; NTSC_LINE_SAMPLES];
        let mut luma_sig = [0i8; NTSC_LINE_SAMPLES];
        let base_field_phase = usize::from(start_phase % 12);
        let prev_field_phase = usize::from(prev_phase % 12);
        let merge_field_phase = if prev_field_phase == base_field_phase {
            (base_field_phase + 4) % 12
        } else {
            prev_field_phase
        };

        for y in 0..FB_HEIGHT {
            let raw_row = &raw_pixels[y * FB_WIDTH..(y + 1) * FB_WIDTH];
            let line_phase = (base_field_phase + y * 4) % 12;
            let row_start = y * COMPOSITE_WIDTH;
            let row_end = row_start + COMPOSITE_WIDTH;

            if svideo {
                self.synthesize_line::<NTSC_SAMPLES_PER_PIXEL>(
                    raw_row,
                    line_phase,
                    false,
                    false,
                    &mut comp_sig,
                    Some(&mut luma_sig),
                );
                demodulate_ntsc_line(
                    &luma_sig,
                    &comp_sig,
                    line_phase,
                    &mut self.output[row_start..row_end],
                );
            } else {
                self.synthesize_line::<NTSC_SAMPLES_PER_PIXEL>(
                    raw_row,
                    line_phase,
                    false,
                    false,
                    &mut comp_sig,
                    None,
                );
                demodulate_ntsc_line(
                    &comp_sig,
                    &comp_sig,
                    line_phase,
                    &mut self.output[row_start..row_end],
                );

                if merge_fields {
                    let alt_phase = (merge_field_phase + y * 4) % 12;
                    self.synthesize_line::<NTSC_SAMPLES_PER_PIXEL>(
                        raw_row,
                        alt_phase,
                        false,
                        false,
                        &mut comp_sig,
                        None,
                    );
                    demodulate_ntsc_line(
                        &comp_sig,
                        &comp_sig,
                        alt_phase,
                        &mut self.merge_scratch[..],
                    );
                    for (a, &b) in self.output[row_start..row_end]
                        .iter_mut()
                        .zip(self.merge_scratch.iter())
                    {
                        *a = blend_argb_50(*a, b);
                    }
                }
            }
        }
    }

    fn decode_pal(
        &mut self,
        raw_pixels: &[u16; FB_WIDTH * FB_HEIGHT],
        start_phase: u8,
        merge_fields: bool,
    ) {
        let mut comp_sig = [0i8; PAL_LINE_SAMPLES];
        let mut line_y = [0i32; COMPOSITE_WIDTH];
        let mut line_u = [0i32; COMPOSITE_WIDTH];
        let mut line_v = [0i32; COMPOSITE_WIDTH];
        let mut alt_y = [0i32; COMPOSITE_WIDTH];
        let mut alt_u = [0i32; COMPOSITE_WIDTH];
        let mut alt_v = [0i32; COMPOSITE_WIDTH];
        let field_phase = usize::from(start_phase % 12);

        self.pal_prev_u.fill(0);
        self.pal_prev_v.fill(0);

        for y in 0..FB_HEIGHT {
            let raw_row = &raw_pixels[y * FB_WIDTH..(y + 1) * FB_WIDTH];
            let flip_v = (y & 1) != 0;
            // PAL 2C07 advances subcarrier phase by (341 * 10) mod 12 = 2 per scanline.
            let line_phase = (field_phase + y * 2) % 12;
            self.synthesize_line::<PAL_SAMPLES_PER_PIXEL>(
                raw_row,
                line_phase,
                true,
                flip_v,
                &mut comp_sig,
                None,
            );
            demodulate_pal_yuv(&comp_sig, line_phase, flip_v, &mut line_y, &mut line_u, &mut line_v);

            if merge_fields {
                let alt_phase = (line_phase + 6) % 12;
                self.synthesize_line::<PAL_SAMPLES_PER_PIXEL>(
                    raw_row,
                    alt_phase,
                    true,
                    flip_v,
                    &mut comp_sig,
                    None,
                );
                demodulate_pal_yuv(
                    &comp_sig,
                    alt_phase,
                    flip_v,
                    &mut alt_y,
                    &mut alt_u,
                    &mut alt_v,
                );
                for x in 0..COMPOSITE_WIDTH {
                    line_y[x] = (line_y[x] + alt_y[x]) >> 1;
                    line_u[x] = (line_u[x] + alt_u[x]) >> 1;
                    line_v[x] = (line_v[x] + alt_v[x]) >> 1;
                }
            }

            let dst = &mut self.output[y * COMPOSITE_WIDTH..(y + 1) * COMPOSITE_WIDTH];
            let has_prev = y > 0;
            for x in 0..COMPOSITE_WIDTH {
                // PAL 1H chroma delay line averages current and previous scanline U/V.
                let u = if has_prev {
                    (line_u[x] + self.pal_prev_u[x]) >> 1
                } else {
                    line_u[x]
                };
                let v = if has_prev {
                    (line_v[x] + self.pal_prev_v[x]) >> 1
                } else {
                    line_v[x]
                };
                self.pal_prev_u[x] = line_u[x];
                self.pal_prev_v[x] = line_v[x];

                // PAL YUV -> RGB (scaled in fixed point >> 16), aligned to 2C07 hue angles.
                let yv = line_y[x] * 13_926;
                let r = ((yv + u * 181 + v * 90) >> 16).clamp(0, 255) as u32;
                let g = ((yv + u * 8 - v * 58) >> 16).clamp(0, 255) as u32;
                let b = ((yv - u * 92 + v * 151) >> 16).clamp(0, 255) as u32;
                dst[x] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
            }
        }
    }

    fn decode_ntsc_tuned(
        &mut self,
        raw_pixels: &[u16; FB_WIDTH * FB_HEIGHT],
        start_phase: u8,
        prev_phase: u8,
        merge_fields: bool,
        svideo: bool,
        tuning: &CompositeTuning,
    ) {
        let mut comp_sig = [0i8; NTSC_LINE_SAMPLES];
        let mut luma_sig = [0i8; NTSC_LINE_SAMPLES];
        let mut mix_luma = [0i8; NTSC_LINE_SAMPLES];
        let mut mix_chroma = [0i8; NTSC_LINE_SAMPLES];
        let mut line_y = [0i32; COMPOSITE_WIDTH];
        let mut line_i = [0i32; COMPOSITE_WIDTH];
        let mut line_q = [0i32; COMPOSITE_WIDTH];
        let mut alt_y = [0i32; COMPOSITE_WIDTH];
        let mut alt_i = [0i32; COMPOSITE_WIDTH];
        let mut alt_q = [0i32; COMPOSITE_WIDTH];

        let base_field_phase = usize::from(start_phase % 12);
        let prev_field_phase = usize::from(prev_phase % 12);
        let merge_field_phase = if prev_field_phase == base_field_phase {
            (base_field_phase + 4) % 12
        } else {
            prev_field_phase
        };

        for y in 0..FB_HEIGHT {
            let raw_row = &raw_pixels[y * FB_WIDTH..(y + 1) * FB_WIDTH];
            let line_phase = (base_field_phase + y * 4) % 12;
            self.synthesize_ntsc_channels(
                raw_row,
                line_phase,
                svideo,
                tuning.artifacts,
                &mut comp_sig,
                &mut luma_sig,
                &mut mix_luma,
                &mut mix_chroma,
            );
            demodulate_line_tuned::<NTSC_LINE_SAMPLES, NTSC_RES_DIVIDER>(
                &mix_luma,
                &mix_chroma,
                line_phase,
                1,
                tuning,
                &mut line_y,
                &mut line_i,
                &mut line_q,
            );

            postprocess_line(
                &mut line_y,
                &mut line_i,
                &mut line_q,
                line_phase,
                NTSC_RES_DIVIDER,
                tuning,
            );

            let row_start = y * COMPOSITE_WIDTH;
            let row_end = row_start + COMPOSITE_WIDTH;
            convert_to_rgb(
                &line_y,
                &line_i,
                &line_q,
                &tuning.ntsc_matrix,
                tuning,
                &mut self.output[row_start..row_end],
            );

            if !svideo && merge_fields {
                let alt_phase = (merge_field_phase + y * 4) % 12;
                self.synthesize_ntsc_channels(
                    raw_row,
                    alt_phase,
                    false,
                    tuning.artifacts,
                    &mut comp_sig,
                    &mut luma_sig,
                    &mut mix_luma,
                    &mut mix_chroma,
                );
                demodulate_line_tuned::<NTSC_LINE_SAMPLES, NTSC_RES_DIVIDER>(
                    &mix_luma,
                    &mix_chroma,
                    alt_phase,
                    1,
                    tuning,
                    &mut alt_y,
                    &mut alt_i,
                    &mut alt_q,
                );
                postprocess_line(
                    &mut alt_y,
                    &mut alt_i,
                    &mut alt_q,
                    alt_phase,
                    NTSC_RES_DIVIDER,
                    tuning,
                );
                convert_to_rgb(
                    &alt_y,
                    &alt_i,
                    &alt_q,
                    &tuning.ntsc_matrix,
                    tuning,
                    &mut self.merge_scratch[..],
                );
                for (a, &b) in self.output[row_start..row_end]
                    .iter_mut()
                    .zip(self.merge_scratch.iter())
                {
                    *a = blend_argb_50(*a, b);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn synthesize_ntsc_channels(
        &self,
        raw_row: &[u16],
        line_phase: usize,
        svideo: bool,
        artifacts: i32,
        comp_sig: &mut [i8; NTSC_LINE_SAMPLES],
        luma_sig: &mut [i8; NTSC_LINE_SAMPLES],
        mix_luma: &mut [i8; NTSC_LINE_SAMPLES],
        mix_chroma: &mut [i8; NTSC_LINE_SAMPLES],
    ) {
        if svideo {
            self.synthesize_line::<NTSC_SAMPLES_PER_PIXEL>(
                raw_row,
                line_phase,
                false,
                false,
                comp_sig,
                Some(luma_sig),
            );
            mix_luma.copy_from_slice(luma_sig);
            mix_chroma.copy_from_slice(comp_sig);
        } else if artifacts == 0 {
            self.synthesize_line::<NTSC_SAMPLES_PER_PIXEL>(
                raw_row,
                line_phase,
                false,
                false,
                comp_sig,
                None,
            );
            mix_luma.copy_from_slice(comp_sig);
            mix_chroma.copy_from_slice(comp_sig);
        } else {
            self.synthesize_line::<NTSC_SAMPLES_PER_PIXEL>(
                raw_row,
                line_phase,
                false,
                false,
                comp_sig,
                Some(luma_sig),
            );
            let scale = 100 + artifacts; // 0..=200
            for i in 0..NTSC_LINE_SAMPLES {
                let y = i32::from(luma_sig[i]);
                let c = i32::from(comp_sig[i]);
                mix_luma[i] = (y + (c * scale) / 100).clamp(-127, 127) as i8;
                mix_chroma[i] = (c + (y * scale) / 100).clamp(-127, 127) as i8;
            }
        }
    }

    fn decode_pal_tuned(
        &mut self,
        raw_pixels: &[u16; FB_WIDTH * FB_HEIGHT],
        start_phase: u8,
        merge_fields: bool,
        tuning: &CompositeTuning,
    ) {
        let mut comp_sig = [0i8; PAL_LINE_SAMPLES];
        let mut luma_sig = [0i8; PAL_LINE_SAMPLES];
        let mut mix_luma = [0i8; PAL_LINE_SAMPLES];
        let mut mix_chroma = [0i8; PAL_LINE_SAMPLES];
        let mut line_y = [0i32; COMPOSITE_WIDTH];
        let mut line_u = [0i32; COMPOSITE_WIDTH];
        let mut line_v = [0i32; COMPOSITE_WIDTH];
        let mut alt_y = [0i32; COMPOSITE_WIDTH];
        let mut alt_u = [0i32; COMPOSITE_WIDTH];
        let mut alt_v = [0i32; COMPOSITE_WIDTH];
        let mut out_u = [0i32; COMPOSITE_WIDTH];
        let mut out_v = [0i32; COMPOSITE_WIDTH];
        let field_phase = usize::from(start_phase % 12);

        self.pal_prev_u.fill(0);
        self.pal_prev_v.fill(0);

        for y in 0..FB_HEIGHT {
            let raw_row = &raw_pixels[y * FB_WIDTH..(y + 1) * FB_WIDTH];
            let flip_v = (y & 1) != 0;
            let v_sign = if flip_v { -1 } else { 1 };
            let line_phase = (field_phase + y * 2) % 12;

            self.synthesize_pal_channels(
                raw_row,
                line_phase,
                flip_v,
                tuning.artifacts,
                &mut comp_sig,
                &mut luma_sig,
                &mut mix_luma,
                &mut mix_chroma,
            );
            demodulate_line_tuned::<PAL_LINE_SAMPLES, PAL_RES_DIVIDER>(
                &mix_luma,
                &mix_chroma,
                line_phase,
                v_sign,
                tuning,
                &mut line_y,
                &mut line_u,
                &mut line_v,
            );

            if merge_fields {
                let alt_phase = (line_phase + 6) % 12;
                self.synthesize_pal_channels(
                    raw_row,
                    alt_phase,
                    flip_v,
                    tuning.artifacts,
                    &mut comp_sig,
                    &mut luma_sig,
                    &mut mix_luma,
                    &mut mix_chroma,
                );
                demodulate_line_tuned::<PAL_LINE_SAMPLES, PAL_RES_DIVIDER>(
                    &mix_luma,
                    &mix_chroma,
                    alt_phase,
                    v_sign,
                    tuning,
                    &mut alt_y,
                    &mut alt_u,
                    &mut alt_v,
                );
                for x in 0..COMPOSITE_WIDTH {
                    line_y[x] = (line_y[x] + alt_y[x]) >> 1;
                    line_u[x] = (line_u[x] + alt_u[x]) >> 1;
                    line_v[x] = (line_v[x] + alt_v[x]) >> 1;
                }
            }

            let has_prev = y > 0;
            for x in 0..COMPOSITE_WIDTH {
                out_u[x] = if has_prev {
                    (line_u[x] + self.pal_prev_u[x]) >> 1
                } else {
                    line_u[x]
                };
                out_v[x] = if has_prev {
                    (line_v[x] + self.pal_prev_v[x]) >> 1
                } else {
                    line_v[x]
                };
                self.pal_prev_u[x] = line_u[x];
                self.pal_prev_v[x] = line_v[x];
            }

            postprocess_line(
                &mut line_y,
                &mut out_u,
                &mut out_v,
                line_phase,
                PAL_RES_DIVIDER,
                tuning,
            );

            let dst = &mut self.output[y * COMPOSITE_WIDTH..(y + 1) * COMPOSITE_WIDTH];
            convert_to_rgb(&line_y, &out_u, &out_v, &tuning.pal_matrix, tuning, dst);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn synthesize_pal_channels(
        &self,
        raw_row: &[u16],
        line_phase: usize,
        flip_v: bool,
        artifacts: i32,
        comp_sig: &mut [i8; PAL_LINE_SAMPLES],
        luma_sig: &mut [i8; PAL_LINE_SAMPLES],
        mix_luma: &mut [i8; PAL_LINE_SAMPLES],
        mix_chroma: &mut [i8; PAL_LINE_SAMPLES],
    ) {
        if artifacts == 0 {
            self.synthesize_line::<PAL_SAMPLES_PER_PIXEL>(
                raw_row,
                line_phase,
                true,
                flip_v,
                comp_sig,
                None,
            );
            mix_luma.copy_from_slice(comp_sig);
            mix_chroma.copy_from_slice(comp_sig);
        } else {
            self.synthesize_line::<PAL_SAMPLES_PER_PIXEL>(
                raw_row,
                line_phase,
                true,
                flip_v,
                comp_sig,
                Some(luma_sig),
            );
            let scale = 100 + artifacts;
            for i in 0..PAL_LINE_SAMPLES {
                let y = i32::from(luma_sig[i]);
                let c = i32::from(comp_sig[i]);
                mix_luma[i] = (y + (c * scale) / 100).clamp(-127, 127) as i8;
                mix_chroma[i] = (c + (y * scale) / 100).clamp(-127, 127) as i8;
            }
        }
    }
}

struct ChromaMatrix {
    k_c1r: i32,
    k_c2r: i32,
    k_c1g: i32,
    k_c2g: i32,
    k_c1b: i32,
    k_c2b: i32,
}

struct CompositeTuning {
    y_width: isize,
    k_y: i32,
    y_offset: i32,
    ntsc_matrix: ChromaMatrix,
    pal_matrix: ChromaMatrix,
    gamma_lut: Option<[u8; 256]>,
    sharpness: i32,
    artifacts: i32,
    bleed: i32,
    fringing: i32,
}

impl CompositeTuning {
    fn new(s: VideoColorSettings) -> Self {
        let delta = (f64::from(s.resolution) * 6.0 / 100.0).round() as isize;
        let y_width = ((12 - delta).clamp(6, 20)) & !1;
        let contrast = 1.0 + f64::from(s.contrast) / 100.0;
        let k_y_base = (255.0 * 65536.0) / (100.0 * y_width as f64);
        let k_y = (k_y_base * contrast).round() as i32;
        let y_offset = (128.0 * 65536.0 * (1.0 - contrast)
            + (f64::from(s.brightness) / 200.0) * 255.0 * 65536.0)
            .round() as i32;

        let sat = 1.0 + f64::from(s.saturation) / 100.0;
        let angle = f64::from(s.hue) * std::f64::consts::PI / 100.0;
        let (sin_h, cos_h) = angle.sin_cos();

        let rot = |b1r: f64, b2r: f64, b1g: f64, b2g: f64, b1b: f64, b2b: f64| ChromaMatrix {
            k_c1r: ((b1r * cos_h + b2r * sin_h) * sat).round() as i32,
            k_c2r: ((-b1r * sin_h + b2r * cos_h) * sat).round() as i32,
            k_c1g: ((b1g * cos_h + b2g * sin_h) * sat).round() as i32,
            k_c2g: ((-b1g * sin_h + b2g * cos_h) * sat).round() as i32,
            k_c1b: ((b1b * cos_h + b2b * sin_h) * sat).round() as i32,
            k_c2b: ((-b1b * sin_h + b2b * cos_h) * sat).round() as i32,
        };

        Self {
            y_width,
            k_y,
            y_offset,
            ntsc_matrix: rot(126.0, 62.0, 6.0, -40.0, -64.0, 105.0),
            pal_matrix: rot(181.0, 90.0, 8.0, -58.0, -92.0, 151.0),
            gamma_lut: s.gamma_lut(),
            sharpness: s.sharpness,
            artifacts: s.artifacts,
            bleed: s.bleed,
            fringing: s.fringing,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn demodulate_line_tuned<const LINE_SAMPLES: usize, const RES_DIVIDER: usize>(
    luma_signal: &[i8; LINE_SAMPLES],
    chroma_signal: &[i8; LINE_SAMPLES],
    start_phase: usize,
    c2_sign: i32,
    tuning: &CompositeTuning,
    out_y: &mut [i32; COMPOSITE_WIDTH],
    out_c1: &mut [i32; COMPOSITE_WIDTH],
    out_c2: &mut [i32; COMPOSITE_WIDTH],
) {
    const C24: isize = 24;
    const HALF_C24: isize = 12;
    const C12: isize = 12;
    const HALF_C12: isize = 6;

    let y_width = tuning.y_width;
    let half_y = y_width / 2;
    let max_half = HALF_C24.max(half_y);
    let phase0 = (start_phase + 7) % 12;
    let narrow_weight = if tuning.bleed < 0 { -tuning.bleed } else { 0 };

    #[inline]
    fn sample<const N: usize>(buf: &[i8; N], idx: isize) -> i32 {
        if idx >= 0 && (idx as usize) < N {
            i32::from(buf[idx as usize])
        } else {
            0
        }
    }

    #[inline]
    fn carrier_1(idx: isize, phase0: usize) -> i32 {
        SIN12[((idx.rem_euclid(12)) as usize) + phase0]
    }

    #[inline]
    fn carrier_2(idx: isize, phase0: usize) -> i32 {
        SIN12[((idx.rem_euclid(12)) as usize) + phase0 + 3]
    }

    let mut ysum = 0i32;
    let mut c1_24 = 0i32;
    let mut c2_24 = 0i32;
    let mut c1_12 = 0i32;
    let mut c2_12 = 0i32;
    let mut out_idx = 0usize;

    for s in -max_half..(LINE_SAMPLES as isize) {
        let sy = s + half_y;
        ysum += sample(luma_signal, sy) - sample(luma_signal, sy - y_width);

        let sc24 = s + HALF_C24;
        let c_add24 = sample(chroma_signal, sc24);
        let c_sub24 = sample(chroma_signal, sc24 - C24);
        c1_24 += c_add24 * carrier_1(sc24, phase0) - c_sub24 * carrier_1(sc24 - C24, phase0);
        c2_24 += c_add24 * carrier_2(sc24, phase0) - c_sub24 * carrier_2(sc24 - C24, phase0);

        if narrow_weight > 0 {
            let sc12 = s + HALF_C12;
            let c_add12 = sample(chroma_signal, sc12);
            let c_sub12 = sample(chroma_signal, sc12 - C12);
            c1_12 += c_add12 * carrier_1(sc12, phase0) - c_sub12 * carrier_1(sc12 - C12, phase0);
            c2_12 += c_add12 * carrier_2(sc12, phase0) - c_sub12 * carrier_2(sc12 - C12, phase0);
        }

        if s >= 0 && (s as usize) % RES_DIVIDER == 0 {
            out_y[out_idx] = ysum;
            let (c1, c2) = if narrow_weight > 0 {
                // Scale C12 by 2 to match C24 normalization, then blend smoothly.
                let inv = 100 - narrow_weight;
                (
                    (c1_24 * inv + c1_12 * 2 * narrow_weight) / 100,
                    (c2_24 * inv + c2_12 * 2 * narrow_weight) / 100,
                )
            } else {
                (c1_24, c2_24)
            };
            out_c1[out_idx] = c1;
            out_c2[out_idx] = c2 * c2_sign;
            out_idx += 1;
        }
    }
}

fn postprocess_line(
    line_y: &mut [i32; COMPOSITE_WIDTH],
    line_c1: &mut [i32; COMPOSITE_WIDTH],
    line_c2: &mut [i32; COMPOSITE_WIDTH],
    line_phase: usize,
    res_divider: usize,
    tuning: &CompositeTuning,
) {
    // 1. Wide horizontal chroma bleed (bleed > 0): zero-ripple symmetric box blur blend.
    if tuning.bleed > 0 {
        let radius = (1 + (tuning.bleed * 3) / 100) as usize; // 1..=4 pixels
        let src1 = *line_c1;
        let src2 = *line_c2;
        let w = tuning.bleed;
        let inv = 100 - w;
        for x in 0..COMPOSITE_WIDTH {
            let lo = x.saturating_sub(radius);
            let hi = (x + radius).min(COMPOSITE_WIDTH - 1);
            let count = (hi - lo + 1) as i32;
            let mut s1 = 0i32;
            let mut s2 = 0i32;
            for k in lo..=hi {
                s1 += src1[k];
                s2 += src2[k];
            }
            line_c1[x] = (src1[x] * inv + (s1 / count) * w) / 100;
            line_c2[x] = (src2[x] * inv + (s2 / count) * w) / 100;
        }
    }

    // 2. Sharpness and Fringing both read the original horizontal luma edge profile.
    if tuning.sharpness != 0 || tuning.fringing != 0 {
        let src_y = *line_y;
        let phase0 = (line_phase + 7) % 12;
        let y_scale = 12_i32.max(tuning.y_width as i32);
        for x in 0..COMPOSITE_WIDTH {
            let x_m2 = x.saturating_sub(2);
            let x_m1 = x.saturating_sub(1);
            let x_p1 = (x + 1).min(COMPOSITE_WIDTH - 1);
            let x_p2 = (x + 2).min(COMPOSITE_WIDTH - 1);
            let left = src_y[x_m1];
            let right = src_y[x_p1];
            let edge = src_y[x] - ((left + right) >> 1);

            if tuning.sharpness != 0 {
                // 5-tap unsharp mask matches the ~3-pixel composite luma transition width.
                let avg5 = (src_y[x_m2] + left + src_y[x] + right + src_y[x_p2]) / 5;
                let detail = src_y[x] - avg5;
                let gain = if tuning.sharpness > 0 { 150 } else { 100 };
                line_y[x] = src_y[x] + (detail * tuning.sharpness * gain) / 10_000;
            }
            if tuning.fringing != 0 {
                if tuning.fringing > 0 {
                    // Inject phase-locked chroma ringing proportional to sharp luma transitions.
                    let p = ((x * res_divider) % 12) + phase0;
                    let strength = (edge * tuning.fringing * 12) / y_scale;
                    line_c1[x] += (strength * SIN12[p]) >> 7;
                    line_c2[x] += (strength * SIN12[p + 3]) >> 7;
                } else {
                    // Negative fringing attenuates chroma specifically along high-contrast edges.
                    let edge_mag = (edge.abs() * 12 / y_scale).min(100);
                    let atten = (edge_mag * (-tuning.fringing)) / 100; // 0..=100
                    let keep = (100 - (atten * 75) / 100).max(25);
                    line_c1[x] = (line_c1[x] * keep) / 100;
                    line_c2[x] = (line_c2[x] * keep) / 100;
                }
            }
        }
    }
}

fn convert_to_rgb(
    line_y: &[i32; COMPOSITE_WIDTH],
    line_c1: &[i32; COMPOSITE_WIDTH],
    line_c2: &[i32; COMPOSITE_WIDTH],
    m: &ChromaMatrix,
    tuning: &CompositeTuning,
    dst: &mut [u32],
) {
    let k_y = tuning.k_y;
    let y_off = tuning.y_offset;
    if let Some(lut) = &tuning.gamma_lut {
        for x in 0..COMPOSITE_WIDTH {
            let yv = line_y[x] * k_y + y_off;
            let c1 = line_c1[x];
            let c2 = line_c2[x];
            let r = lut[((yv + c1 * m.k_c1r + c2 * m.k_c2r) >> 16).clamp(0, 255) as usize] as u32;
            let g = lut[((yv + c1 * m.k_c1g + c2 * m.k_c2g) >> 16).clamp(0, 255) as usize] as u32;
            let b = lut[((yv + c1 * m.k_c1b + c2 * m.k_c2b) >> 16).clamp(0, 255) as usize] as u32;
            dst[x] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
        }
    } else {
        for x in 0..COMPOSITE_WIDTH {
            let yv = line_y[x] * k_y + y_off;
            let c1 = line_c1[x];
            let c2 = line_c2[x];
            let r = ((yv + c1 * m.k_c1r + c2 * m.k_c2r) >> 16).clamp(0, 255) as u32;
            let g = ((yv + c1 * m.k_c1g + c2 * m.k_c2g) >> 16).clamp(0, 255) as u32;
            let b = ((yv + c1 * m.k_c1b + c2 * m.k_c2b) >> 16).clamp(0, 255) as u32;
            dst[x] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
        }
    }
}

/// Demodulates one NTSC scanline into 512 ARGB8888 pixels via sliding-window FIR.
fn demodulate_ntsc_line(
    luma_signal: &[i8; NTSC_LINE_SAMPLES],
    chroma_signal: &[i8; NTSC_LINE_SAMPLES],
    start_phase: usize,
    out: &mut [u32],
) {
    const Y_WIDTH: isize = 12;
    const C_WIDTH: isize = 24;
    const HALF_Y: isize = Y_WIDTH / 2;
    const HALF_C: isize = C_WIDTH / 2;
    const MAX_HALF: isize = HALF_C;

    // Colorburst reference phase alignment for NES 2C02 (matches standard NTSC hue).
    let phase0 = (start_phase + 7) % 12;

    #[inline]
    fn sample(buf: &[i8; NTSC_LINE_SAMPLES], idx: isize) -> i32 {
        if idx >= 0 && (idx as usize) < NTSC_LINE_SAMPLES {
            i32::from(buf[idx as usize])
        } else {
            0
        }
    }

    #[inline]
    fn carrier_i(idx: isize, phase0: usize) -> i32 {
        SIN12[((idx.rem_euclid(12)) as usize) + phase0]
    }

    #[inline]
    fn carrier_q(idx: isize, phase0: usize) -> i32 {
        SIN12[((idx.rem_euclid(12)) as usize) + phase0 + 3]
    }

    // Calibrated 2C02 NTSC demodulation matrix (fixed point >> 16, SIN12 scale 128).
    // For Y in [0..100] summed over Y_WIDTH=12: 255 * 65536 / 1200 = 13926.
    // For I/Q summed over C_WIDTH=24 with SIN12 amplitude 128 (16x Bisqwit's scale 8):
    // scale factor = (167941 * 144044 * 1e-6) / (24 * 16) = 63.0 -> multiply base matrix by 63.0.
    const K_Y: i32 = 13_926;
    const K_IR: i32 = 126;
    const K_QR: i32 = 62;
    const K_IG: i32 = 6;
    const K_QG: i32 = -40;
    const K_IB: i32 = -64;
    const K_QB: i32 = 105;

    let mut ysum = 0i32;
    let mut isum = 0i32;
    let mut qsum = 0i32;
    let mut out_idx = 0usize;

    for s in -MAX_HALF..(NTSC_LINE_SAMPLES as isize) {
        let sy = s + HALF_Y;
        let sc = s + HALF_C;
        ysum += sample(luma_signal, sy) - sample(luma_signal, sy - Y_WIDTH);
        let c_add = sample(chroma_signal, sc);
        let c_sub = sample(chroma_signal, sc - C_WIDTH);
        isum += c_add * carrier_i(sc, phase0) - c_sub * carrier_i(sc - C_WIDTH, phase0);
        qsum += c_add * carrier_q(sc, phase0) - c_sub * carrier_q(sc - C_WIDTH, phase0);

        if s >= 0 && (s as usize) % NTSC_RES_DIVIDER == 0 {
            let yv = ysum * K_Y;
            let r = ((yv + isum * K_IR + qsum * K_QR) >> 16).clamp(0, 255) as u32;
            let g = ((yv + isum * K_IG + qsum * K_QG) >> 16).clamp(0, 255) as u32;
            let b = ((yv + isum * K_IB + qsum * K_QB) >> 16).clamp(0, 255) as u32;
            out[out_idx] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
            out_idx += 1;
        }
    }
}

/// Demodulates one PAL scanline into separate Y, U, V arrays (512 samples each)
/// so the caller can apply the 1H PAL chroma delay line before YUV->RGB conversion.
fn demodulate_pal_yuv(
    signal: &[i8; PAL_LINE_SAMPLES],
    start_phase: usize,
    flip_v: bool,
    out_y: &mut [i32; COMPOSITE_WIDTH],
    out_u: &mut [i32; COMPOSITE_WIDTH],
    out_v: &mut [i32; COMPOSITE_WIDTH],
) {
    const Y_WIDTH: isize = 12;
    const C_WIDTH: isize = 24;
    const HALF_Y: isize = Y_WIDTH / 2;
    const HALF_C: isize = C_WIDTH / 2;
    const MAX_HALF: isize = HALF_C;

    let phase0 = (start_phase + 7) % 12;
    let v_sign = if flip_v { -1 } else { 1 };

    #[inline]
    fn sample(buf: &[i8; PAL_LINE_SAMPLES], idx: isize) -> i32 {
        if idx >= 0 && (idx as usize) < PAL_LINE_SAMPLES {
            i32::from(buf[idx as usize])
        } else {
            0
        }
    }

    #[inline]
    fn carrier_u(idx: isize, phase0: usize) -> i32 {
        SIN12[((idx.rem_euclid(12)) as usize) + phase0]
    }

    #[inline]
    fn carrier_v(idx: isize, phase0: usize) -> i32 {
        SIN12[((idx.rem_euclid(12)) as usize) + phase0 + 3]
    }

    let mut ysum = 0i32;
    let mut usum = 0i32;
    let mut vsum = 0i32;
    let mut out_idx = 0usize;

    for s in -MAX_HALF..(PAL_LINE_SAMPLES as isize) {
        let sy = s + HALF_Y;
        let sc = s + HALF_C;
        ysum += sample(signal, sy) - sample(signal, sy - Y_WIDTH);
        let c_add = sample(signal, sc);
        let c_sub = sample(signal, sc - C_WIDTH);
        usum += c_add * carrier_u(sc, phase0) - c_sub * carrier_u(sc - C_WIDTH, phase0);
        vsum += c_add * carrier_v(sc, phase0) - c_sub * carrier_v(sc - C_WIDTH, phase0);

        if s >= 0 && (s as usize) % PAL_RES_DIVIDER == 0 {
            out_y[out_idx] = ysum;
            // Retain precision for 1H averaging before applying the PAL RGB matrix.
            out_u[out_idx] = usum;
            out_v[out_idx] = vsum * v_sign;
            out_idx += 1;
        }
    }
}

#[inline]
fn blend_argb_50(a: u32, b: u32) -> u32 {
    0xFF00_0000 | ((((a & 0x00FE_FEFE) + (b & 0x00FE_FEFE)) >> 1) & 0x00FF_FFFF)
}
