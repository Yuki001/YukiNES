use crate::probe::save_rgba_png;
use crate::video::readback::{FilterMode, OffscreenGpu};
use crate::video::xbrz_cpu::{bt2020_distance_f64, XbrzClassifier};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::time::Instant;

const SRC_W: usize = 256;
const SRC_H: usize = 240;

// Exact golden SHA256 hashes (BGRA byte layout of 512x480 output) from tools/YukiNES.RenderProbe/Scale2xProbe.cs
const GOLDEN_HASHES: [[&str; 5]; 3] = [
    [
        // Scale2x
        "E6D1AF6C2AFF442BE2F5A97E08857192C0F11E2B127B22152B4E9F1D480DCD3A",
        "5FB19C9098C37A0E314DBEB77160EF6FAC9F43541C6C9328D1C89E6DD7110136",
        "992A4AFCE66878D442CBA96A8E39A8FAA51C389F14EEE834F5422937CD32015C",
        "844FE5DF73EC29BD19C7CB1D9E26E594416EA4CE69C1B302936DBF412E37ABEA",
        "C63C2A6FA9315AA13F0F051C72E480A208A04EB8B3ABE90DBEDBDD43B545EEE7",
    ],
    [
        // hq2x
        "29BE2C7417C22D98D265A3149B4BDBD4A74C71A883114B0F1E35A104DEF1BBA1",
        "E78A7984A57102247318C7F55658311FA86BB99054569C48DE0BAB2A48D5F0F1",
        "226883C508D2367F468D0BD4FD8F66AE27E2E4077457A66FCE569E5369293BF3",
        "1C9E94DA50A3BAB6BAA6C6C4CC90A180B64445F22B07FD6E9E9E4C3C1890EBF4",
        "9215A23A5B92269CE4AA316F31412944F9390B661A197E42AE8DE2F7B7E8832D",
    ],
    [
        // xBRZ
        "38B949C068514D2B95B058420C6D9D3CE9549A240A6C29EA2241D8AD6D942AB1",
        "4842EB86B3464D0854AB7E226AAAA66F0F17FE480E6480324C2E0F85BE6D0347",
        "72A305DF3C630CA03324A0384163DBF08322D81D0344D4050A20114C07699D2A",
        "ED485022FA37C654F7AD2CF7D081AE90AE1A90C347E329DF7CE75457433254E2",
        "F4DE11B7980F0034606A9337F93CF79A74F8F4951BCE769ED121F771E69D2138",
    ],
];

/// Exact .NET `Random(int seed)` (`Net5CompatSeedImpl` subtractive PRNG).
struct DotNetRandom {
    seed_array: [i32; 56],
    inext: usize,
    inextp: usize,
}

impl DotNetRandom {
    fn new(seed: i32) -> Self {
        const MBIG: i32 = i32::MAX;
        const MSEED: i32 = 161_803_398;

        let mut seed_array = [0i32; 56];
        let subtraction = if seed == i32::MIN { i32::MAX } else { seed.abs() };
        let mut mj = MSEED - subtraction;
        seed_array[55] = mj;
        let mut mk = 1i32;
        for i in 1..55usize {
            let ii = (21 * i) % 55;
            seed_array[ii] = mk;
            mk = mj - mk;
            if mk < 0 {
                mk += MBIG;
            }
            mj = seed_array[ii];
        }
        for _ in 1..5 {
            for i in 1..56usize {
                let n = 1 + (i + 30) % 55;
                seed_array[i] -= seed_array[n];
                if seed_array[i] < 0 {
                    seed_array[i] += MBIG;
                }
            }
        }
        Self {
            seed_array,
            inext: 0,
            inextp: 21,
        }
    }

    fn internal_sample(&mut self) -> f64 {
        const MBIG: i32 = i32::MAX;
        self.inext += 1;
        if self.inext >= 56 {
            self.inext = 1;
        }
        self.inextp += 1;
        if self.inextp >= 56 {
            self.inextp = 1;
        }
        let mut ret = self.seed_array[self.inext] - self.seed_array[self.inextp];
        if ret == MBIG {
            ret -= 1;
        }
        if ret < 0 {
            ret += MBIG;
        }
        self.seed_array[self.inext] = ret;
        (ret as f64) * (1.0 / (i32::MAX as f64))
    }

    fn next(&mut self, max_value: usize) -> usize {
        (self.internal_sample() * (max_value as f64)) as usize
    }
}

fn generate_pattern_rgba(pattern: usize) -> Vec<u8> {
    let mut rng = DotNetRandom::new(6502 + (pattern as i32));
    let mut colors: Vec<u32> = vec![
        0xFF000000,
        0xFFDA3030,
        0xFF30DA30,
        0xFF3030DA,
        0xFFFFFFFF,
        0xFF808080,
    ];
    if pattern == 1 {
        colors = (0..256)
            .map(|_| 0xFF000000u32 | (rng.next(0x100_0000) as u32))
            .collect();
    }

    let mut rgba = vec![0u8; SRC_W * SRC_H * 4];
    for i in 0..(SRC_W * SRC_H) {
        let argb = match pattern {
            1 => colors[rng.next(colors.len())],
            2 => 0xFF000000u32 | ((rng.next(256) as u32) * 0x010101),
            3 => colors[((i % SRC_W) / 7 + (i / SRC_W) / 7) % colors.len()],
            4 => {
                let x = i % SRC_W;
                let idx = if x == 0 || x == SRC_W - 1 || !(SRC_W..(SRC_W * SRC_H) - SRC_W).contains(&i) {
                    1
                } else {
                    0
                };
                colors[idx]
            }
            _ => colors[rng.next(colors.len())],
        };
        let off = i * 4;
        rgba[off] = ((argb >> 16) & 0xFF) as u8;
        rgba[off + 1] = ((argb >> 8) & 0xFF) as u8;
        rgba[off + 2] = (argb & 0xFF) as u8;
        rgba[off + 3] = ((argb >> 24) & 0xFF) as u8;
    }
    rgba
}

fn sha256_bgra_upper(rgba: &[u8]) -> String {
    let mut bgra = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        bgra.push(px[2]);
        bgra.push(px[1]);
        bgra.push(px[0]);
        bgra.push(px[3]);
    }
    let digest = Sha256::digest(&bgra);
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02X}");
    }
    s
}

fn first_diff_diag(actual_rgba: &[u8], expected_rgba: &[u8], width: usize) -> Option<String> {
    for (i, (a, e)) in actual_rgba
        .chunks_exact(4)
        .zip(expected_rgba.chunks_exact(4))
        .enumerate()
    {
        if a != e {
            let x = i % width;
            let y = i / width;
            return Some(format!(
                "first differing pixel ({x},{y}): gpu={a:?} vs cpu_ref={e:?}"
            ));
        }
    }
    None
}

fn set_px(rgba: &mut [u8], w: usize, x: usize, y: usize, rgb: [u8; 3]) {
    let off = (y * w + x) * 4;
    rgba[off] = rgb[0];
    rgba[off + 1] = rgb[1];
    rgba[off + 2] = rgb[2];
    rgba[off + 3] = 255;
}

pub fn run_filters_probe(out_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(out_dir).map_err(|e| format!("create out_dir {out_dir:?}: {e}"))?;
    let mut gpu = OffscreenGpu::new()?;
    let mut report = String::new();

    // 1. All 15 Golden SHA256 hashes (Scale2x, hq2x, xBRZ x patterns 0..=4)
    let modes = [
        (0usize, "Scale2x", FilterMode::Scale2x),
        (1usize, "hq2x", FilterMode::Hq2x),
        (2usize, "xBRZ", FilterMode::Xbrz),
    ];

    let mut steady_xbrz_us = Vec::new();
    for (mode_idx, mode_name, mode) in modes {
        for pattern in 0..5usize {
            let src = generate_pattern_rgba(pattern);
            let (out_rgba, stats_opt) = gpu.apply_filter_once(&src, mode)?;
            if out_rgba.len() != 512 * 480 * 4 {
                return Err(format!(
                    "{mode_name} pattern {pattern}: unexpected output byte len {}",
                    out_rgba.len()
                ));
            }
            let hash = sha256_bgra_upper(&out_rgba);
            let expected = GOLDEN_HASHES[mode_idx][pattern];
            if hash != expected {
                let diag = if mode == FilterMode::Xbrz {
                    let mut ref_cls = XbrzClassifier::new();
                    match ref_cls.blend_cpu_reference(&src, SRC_W as u32, SRC_H as u32) {
                        Ok(cpu_rgba) => {
                            let gpu_vs_cpu = first_diff_diag(&out_rgba, &cpu_rgba, 512)
                                .unwrap_or_else(|| "GPU == CPU ref bit-exact".to_string());
                            format!("; {gpu_vs_cpu}")
                        }
                        Err(e) => format!("; cpu_ref err={e}"),
                    }
                } else {
                    String::new()
                };
                return Err(format!(
                    "Golden hash mismatch [{mode_name} pattern {pattern}]: actual={hash} expected={expected}{diag}"
                ));
            }
            if mode == FilterMode::Xbrz && pattern == 3 {
                // Save xBRZ visual checkerboard output PNG
                save_rgba_png(&out_dir.join("m1_xbrz_checker.png"), 512, 480, &out_rgba)?;
            }
            if let Some(st) = stats_opt {
                if pattern == 3 {
                    // Run 10 steady frames on same pattern to measure warmed LUT latency
                    let mut warm_sum_us = 0u128;
                    for _ in 0..10 {
                        let (_, st2) = gpu.apply_filter_once(&src, FilterMode::Xbrz)?;
                        if let Some(s) = st2 {
                            warm_sum_us += s.elapsed_us;
                        }
                    }
                    steady_xbrz_us.push((st.palette_colors, warm_sum_us / 10));
                }
                report.push_str(&format!(
                    "[PASS] {mode_name} pattern={pattern} SHA256={hash} (rebuilt={}, colors={}, classify={}us)\n",
                    st.rebuilt, st.palette_colors, st.elapsed_us
                ));
            } else {
                report.push_str(&format!(
                    "[PASS] {mode_name} pattern={pattern} SHA256={hash}\n"
                ));
            }
        }
    }

    // 2. Three exact IEEE-754 f64 grayscale counterexamples (BT.2020 luminance on gray delta)
    // Note: in IEEE-754 f64, dist(0, 30) == 29.999999999999996 (< 30.0),
    // while dist(0, 31) == 30.999999999999996 (>= 30.0).
    let d30 = bt2020_distance_f64([0, 0, 0], [30, 30, 30]);
    let d31 = bt2020_distance_f64([0, 0, 0], [31, 31, 31]);
    if (d30 - 30.0).abs() > 1e-12 || d30 >= 30.0 || d31 < 30.0 {
        return Err(format!("Boundary dist(0,30)/dist(0,31) check failed: d30={d30}, d31={d31}"));
    }

    // Build 256x240 synthetic scene verifying GPU == CPU reference across:
    // - 4-way corner rotations & multi-corner simultaneous blend
    // - dist(0,30) vs dist(0,31) IEEE-754 f64 equality boundary
    // - 2.2 * 25 <= 55 exact steep threshold boundary
    // - 3.6 * 10 vs 36/37 dominant threshold boundary
    // - border pixels at (0,0), (255,0), (0,239), (255,239) exercising preprocess (-1..w) clamping
    let mut boundary_src = vec![0u8; SRC_W * SRC_H * 4];
    for px in boundary_src.chunks_exact_mut(4) {
        px[3] = 255;
    }
    // Checker corner block at (20,20) for 4-way symmetry
    for dy in 0..8usize {
        for dx in 0..8usize {
            let c = if (dx + dy) & 1 == 0 {
                [240, 240, 240]
            } else {
                [20, 40, 220]
            };
            set_px(&mut boundary_src, SRC_W, 20 + dx, 20 + dy, c);
        }
    }
    // EqualTolerance boundary (31 vs 30 diagonal)
    set_px(&mut boundary_src, SRC_W, 50, 50, [0, 0, 0]);
    set_px(&mut boundary_src, SRC_W, 51, 51, [31, 31, 31]);
    set_px(&mut boundary_src, SRC_W, 51, 50, [200, 200, 200]);
    set_px(&mut boundary_src, SRC_W, 50, 51, [200, 200, 200]);
    set_px(&mut boundary_src, SRC_W, 60, 50, [0, 0, 0]);
    set_px(&mut boundary_src, SRC_W, 61, 51, [30, 30, 30]);
    set_px(&mut boundary_src, SRC_W, 61, 50, [200, 200, 200]);
    set_px(&mut boundary_src, SRC_W, 60, 51, [200, 200, 200]);

    // Steep boundary: 2.2 * 25 <= 55 vs 2.2 * 25 <= 54
    set_px(&mut boundary_src, SRC_W, 80, 50, [0, 0, 0]);
    set_px(&mut boundary_src, SRC_W, 81, 50, [55, 55, 55]);
    set_px(&mut boundary_src, SRC_W, 80, 51, [25, 25, 25]);
    set_px(&mut boundary_src, SRC_W, 81, 51, [55, 55, 55]);

    // Dominant boundary: 3.6 * 10 = 36 vs 37
    set_px(&mut boundary_src, SRC_W, 100, 50, [10, 10, 10]);
    set_px(&mut boundary_src, SRC_W, 101, 50, [47, 47, 47]);
    set_px(&mut boundary_src, SRC_W, 100, 51, [0, 0, 0]);
    set_px(&mut boundary_src, SRC_W, 101, 51, [10, 10, 10]);

    // Four screen corners to test -1..w preprocess clamping
    set_px(&mut boundary_src, SRC_W, 0, 0, [250, 20, 20]);
    set_px(&mut boundary_src, SRC_W, 1, 1, [250, 20, 20]);
    set_px(&mut boundary_src, SRC_W, 255, 0, [20, 250, 20]);
    set_px(&mut boundary_src, SRC_W, 254, 1, [20, 250, 20]);
    set_px(&mut boundary_src, SRC_W, 0, 239, [20, 20, 250]);
    set_px(&mut boundary_src, SRC_W, 1, 238, [20, 20, 250]);
    set_px(&mut boundary_src, SRC_W, 255, 239, [250, 250, 20]);
    set_px(&mut boundary_src, SRC_W, 254, 238, [250, 250, 20]);

    let (boundary_gpu, _) = gpu.apply_filter_once(&boundary_src, FilterMode::Xbrz)?;
    let mut cpu_cls = XbrzClassifier::new();
    let boundary_cpu = cpu_cls.blend_cpu_reference(&boundary_src, SRC_W as u32, SRC_H as u32)?;
    if boundary_gpu != boundary_cpu {
        let diag = first_diff_diag(&boundary_gpu, &boundary_cpu, 512).unwrap_or_default();
        return Err(format!("xBRZ GPU vs CPU exact f64 reference mismatch on corner/boundary suite: {diag}"));
    }
    report.push_str("[PASS] xBRZ GPU == CPU exact f64 reference on 3 grayscale threshold counterexamples + 4 corners + 4-way symmetry\n");

    // 3. Palette cache pressure: rebuild across 1024-color palette without error + >1024 explicit Err
    let mut pal_cls = XbrzClassifier::new();
    let mut cmds = Vec::new();
    let t_rebuild = Instant::now();
    // Fill 1024 distinct colors across two 512-color frames to force cache clear+rebuild cleanly
    let mut frame_a = vec![0u8; SRC_W * SRC_H * 4];
    for i in 0..600usize {
        let r = (i & 31) as u8 * 8;
        let g = ((i >> 5) & 31) as u8 * 8;
        let off = i * 4;
        frame_a[off] = r;
        frame_a[off + 1] = g;
        frame_a[off + 2] = 16;
        frame_a[off + 3] = 255;
    }
    let st_a = pal_cls.classify_rgba(&frame_a, SRC_W as u32, SRC_H as u32, &mut cmds)?;
    let mut frame_b = vec![0u8; SRC_W * SRC_H * 4];
    for i in 0..600usize {
        let r = (i & 31) as u8 * 8 + 3;
        let g = ((i >> 5) & 31) as u8 * 8 + 3;
        let off = i * 4;
        frame_b[off] = r;
        frame_b[off + 1] = g;
        frame_b[off + 2] = 240;
        frame_b[off + 3] = 255;
    }
    let st_b = pal_cls.classify_rgba(&frame_b, SRC_W as u32, SRC_H as u32, &mut cmds)?;
    let rebuild_ms = t_rebuild.elapsed().as_secs_f64() * 1000.0;
    if !st_b.rebuilt || pal_cls.palette_len() > 1024 {
        return Err(format!(
            "Expected clean palette cache rebuild when crossing 1024 cached entries (rebuilt={}, len={})",
            st_b.rebuilt,
            pal_cls.palette_len()
        ));
    }

    // Single frame with 1025 unique colors must return explicit error instead of panicking or truncating
    let mut frame_over = vec![0u8; SRC_W * SRC_H * 4];
    for i in 0..1025usize {
        let off = i * 4;
        frame_over[off] = (i & 0xFF) as u8;
        frame_over[off + 1] = ((i >> 8) & 0xFF) as u8;
        frame_over[off + 2] = 99;
        frame_over[off + 3] = 255;
    }
    if pal_cls.classify_rgba(&frame_over, SRC_W as u32, SRC_H as u32, &mut cmds).is_ok() {
        return Err("Expected Err when single frame exceeds 1024 unique xBRZ colors".to_string());
    }
    report.push_str(&format!(
        "[PASS] xBRZ palette rebuild OK (frameA colors={}, frameB rebuilt={}, total={:.2}ms); >1024 single-frame rejected cleanly\n",
        st_a.palette_colors, st_b.palette_colors, rebuild_ms
    ));
    if let Some((colors, us)) = steady_xbrz_us.first() {
        report.push_str(&format!(
            "[METRIC] xBRZ steady-state CPU classification ({colors} colors): {us} us/frame\n"
        ));
    }

    let report_path = out_dir.join("filters_report.txt");
    fs::write(&report_path, &report).map_err(|e| format!("write {report_path:?}: {e}"))?;
    println!("{report}");
    Ok(())
}
