use crate::probe::save_rgba_png;
use crate::video::readback::{DisplayParams, OffscreenGpu};
use crate::video::shader_lib::{compile_wgsl_validated, discover_display_presets, read_shader};
use std::fs;
use std::path::Path;

const SRC_W: usize = 256;
const SRC_H: usize = 240;

fn generate_striped_frame(phase: usize) -> Vec<u8> {
    let mut rgba = vec![0u8; SRC_W * SRC_H * 4];
    for y in 0..SRC_H {
        let on = (y + phase) % 8 == 0;
        let val = if on { 255u8 } else { 0u8 };
        for x in 0..SRC_W {
            let off = (y * SRC_W + x) * 4;
            rgba[off] = val;
            rgba[off + 1] = val;
            rgba[off + 2] = val;
            rgba[off + 3] = 255;
        }
    }
    rgba
}

fn generate_quadrant_frame() -> Vec<u8> {
    // Distinct asymmetric quadrants so Y-up vs Y-down, 90/180/270 rotations, and flip_horizontal are unambiguous:
    // Top-Left = Red, Top-Right = Green, Bottom-Left = Blue, Bottom-Right = White
    let mut rgba = vec![0u8; SRC_W * SRC_H * 4];
    for y in 0..SRC_H {
        for x in 0..SRC_W {
            let c = match (x < SRC_W / 2, y < SRC_H / 2) {
                (true, true) => [240, 20, 20, 255],
                (false, true) => [20, 240, 20, 255],
                (true, false) => [20, 20, 240, 255],
                (false, false) => [240, 240, 240, 255],
            };
            let off = (y * SRC_W + x) * 4;
            rgba[off..off + 4].copy_from_slice(&c);
        }
    }
    rgba
}

fn sample_rgba_at(img: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
    let off = (y * w + x) * 4;
    [img[off], img[off + 1], img[off + 2], img[off + 3]]
}

fn assert_near_rgb(actual: [u8; 4], expected: [u8; 3], label: &str) -> Result<(), String> {
    let dr = actual[0].abs_diff(expected[0]);
    let dg = actual[1].abs_diff(expected[1]);
    let db = actual[2].abs_diff(expected[2]);
    if dr > 12 || dg > 12 || db > 12 {
        return Err(format!(
            "{label}: expected RGB≈{expected:?}, got RGB={:?}",
            &actual[..3]
        ));
    }
    Ok(())
}

pub fn run_sampling_probe(
    out_dir: &Path,
    cases: &mut yukines_desktop::probe_report::Cases,
) -> Result<(), String> {
    fs::create_dir_all(out_dir).map_err(|e| format!("create out_dir {out_dir:?}: {e}"))?;
    let mut gpu = OffscreenGpu::new()?;
    let mut report = String::new();

    // 1. Discover presets in external Shaders/ directory
    let presets = discover_display_presets(&gpu.shaders_dir);
    if !presets.iter().any(|p| p == "display.wgsl")
        || !yukines_desktop::config::BUILTIN_SLANGP_SHADERS
            .iter()
            .all(|expected| presets.iter().any(|p| p == expected))
    {
        return Err(format!("Preset discovery missing expected shaders: {presets:?}"));
    }
    report.push_str(&format!("[PASS] Preset discovery found: {presets:?}\n"));

    // The install tree may be read-only or code-signed. Keep temporary WGSL
    // alongside the probe output, including a copy of the fallback shaders.
    let originals = gpu.shaders_dir.clone();
    let scratch = out_dir.join("sampling-shaders");
    fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
    for file in fs::read_dir(&originals).map_err(|e| e.to_string())? {
        let file = file.map_err(|e| e.to_string())?;
        if file.path().extension().is_some_and(|ext| ext == "wgsl") {
            fs::copy(file.path(), scratch.join(file.file_name())).map_err(|e| e.to_string())?;
        }
    }
    gpu.shaders_dir = scratch;

    cases.pass("video.presets", "Shader preset discovery");
    // 2. Include depth > 8 and local-path enforcement
    let inc_err = read_shader(&gpu.shaders_dir, "../display.wgsl");
    if inc_err.is_ok() {
        return Err("read_shader accepted parent-dir traversal".to_string());
    }
    let inc_a = gpu.shaders_dir.join("_m1_tmp_inc_a.wgsl");
    let inc_b = gpu.shaders_dir.join("_m1_tmp_inc_b.wgsl");
    fs::write(&inc_a, "#include \"_m1_tmp_inc_b.wgsl\"\n").map_err(|e| e.to_string())?;
    fs::write(&inc_b, "#include \"_m1_tmp_inc_a.wgsl\"\n").map_err(|e| e.to_string())?;
    let cycle_res = read_shader(&gpu.shaders_dir, "_m1_tmp_inc_a.wgsl");
    let _ = fs::remove_file(&inc_a);
    let _ = fs::remove_file(&inc_b);
    match cycle_res {
        Ok(_) => return Err("Expected explicit error when #include nesting exceeds 8 levels".to_string()),
        Err(e) => {
            if !e.contains("8") {
                return Err(format!("Unexpected #include depth error message: {e}"));
            }
            report.push_str(&format!("[PASS] #include depth > 8 rejected explicitly: {e}\n"));
        }
    }

    cases.pass("video.include", "Include depth and path validation");
    // 3. Asymmetric Y-axis + 0/90/180/270 rotation + flip_horizontal + downscale shrink
    let quad = generate_quadrant_frame();
    let test_w = 200u32; // shrink (< 256x240)
    let test_h = 180u32;
    let params_0 = DisplayParams {
        output_size: [test_w as f32, test_h as f32],
        ..Default::default()
    };
    let (out_0, fb0, _) = gpu.render_display_once(
        &quad,
        SRC_W as u32,
        SRC_H as u32,
        test_w,
        test_h,
        "display.wgsl",
        params_0,
    )?;
    if fb0 {
        return Err("display.wgsl triggered unexpected fallback".to_string());
    }
    // Check top-left (Red), top-right (Green), bottom-left (Blue), bottom-right (White)
    assert_near_rgb(sample_rgba_at(&out_0, test_w as usize, 30, 30), [240, 20, 20], "rot=0 TL")?;
    assert_near_rgb(sample_rgba_at(&out_0, test_w as usize, 170, 30), [20, 240, 20], "rot=0 TR")?;
    assert_near_rgb(sample_rgba_at(&out_0, test_w as usize, 30, 150), [20, 20, 240], "rot=0 BL")?;
    assert_near_rgb(sample_rgba_at(&out_0, test_w as usize, 170, 150), [240, 240, 240], "rot=0 BR")?;

    // flip_horizontal swaps TL <-> TR (Green on TL, Red on TR)
    let (out_flip, _, _) = gpu.render_display_once(
        &quad,
        SRC_W as u32,
        SRC_H as u32,
        256,
        240,
        "display.wgsl",
        DisplayParams {
            output_size: [256.0, 240.0],
            flip_horizontal: 1,
            ..Default::default()
        },
    )?;
    assert_near_rgb(sample_rgba_at(&out_flip, 256, 30, 30), [20, 240, 20], "flip TL")?;
    assert_near_rgb(sample_rgba_at(&out_flip, 256, 220, 30), [240, 20, 20], "flip TR")?;

    // rot=90 (90 deg CW): display.wgsl sets p = vec2(p.y, 1.0 - p.x) ->
    // at dst TL (u~0,v~0), source p=(0, 1) = Bottom-Left (Blue);
    // at dst TR (u~1,v~0), source p=(0, 0) = Top-Left (Red);
    // at dst BL (u~0,v~1), source p=(1, 1) = Bottom-Right (White)
    let (out_90, _, _) = gpu.render_display_once(
        &quad,
        SRC_W as u32,
        SRC_H as u32,
        256,
        240,
        "display.wgsl",
        DisplayParams {
            output_size: [256.0, 240.0],
            rotation: 1,
            ..Default::default()
        },
    )?;
    assert_near_rgb(sample_rgba_at(&out_90, 256, 30, 30), [20, 20, 240], "rot=90 TL")?;
    assert_near_rgb(sample_rgba_at(&out_90, 256, 220, 30), [240, 20, 20], "rot=90 TR")?;
    assert_near_rgb(sample_rgba_at(&out_90, 256, 30, 210), [240, 240, 240], "rot=90 BL")?;
    report.push_str("[PASS] Top-down UV convention, 200x180 downscale, flip_horizontal, and rot=90 verified\n");

    cases.pass("video.orientation", "Rotation, mirroring and downscaling");
    // 4. PixelSamplingProbe full sweep: analytical per-pixel coverage across 4 sizes x 4 rotations x 2 crops x 8 phases (tol <= 1)
    let sizes = [(512u32, 480u32), (640, 480), (428, 321), (356, 267)];
    let mut stripe_frames = Vec::with_capacity(8);
    for ph in 0..8 {
        stripe_frames.push(generate_striped_frame(ph));
    }

    let mut total_checks = 0usize;
    let mut max_err = 0i32;
    for &(w, h) in &sizes {
        for rot in 0..4u32 {
            for &crop in &[false, true] {
                let (rect_x_px, rect_y_px, rect_w_px, rect_h_px) = if crop {
                    (8i32, 8i32, 239i32, 224i32)
                } else {
                    (0i32, 0i32, 256i32, 240i32)
                };
                let source_rect = [
                    rect_x_px as f32 / SRC_W as f32,
                    rect_y_px as f32 / SRC_H as f32,
                    rect_w_px as f32 / SRC_W as f32,
                    rect_h_px as f32 / SRC_H as f32,
                ];
                let rect_top = rect_y_px;
                let rect_bottom = rect_y_px + rect_h_px;
                let span = (rect_h_px as f64) / if rot % 2 == 0 { h as f64 } else { w as f64 };

                for (phase, src_frame) in stripe_frames.iter().enumerate() {
                    let params = DisplayParams {
                        source_rect,
                        viewport_origin: [0.0, 0.0],
                        output_size: [w as f32, h as f32],
                        rotation: rot,
                        flip_horizontal: 0,
                        smooth_sampling: 0,
                        opacity: 1.0,
                    };
                    let (out_rgba, _, _) = gpu.render_display_once(
                        src_frame,
                        SRC_W as u32,
                        SRC_H as u32,
                        w,
                        h,
                        "display.wgsl",
                        params,
                    )?;
                    for y in 0..h as usize {
                        for x in 0..w as usize {
                            let py = match rot {
                                0 => (y as f64 + 0.5) / (h as f64),
                                1 => 1.0 - (x as f64 + 0.5) / (w as f64),
                                2 => 1.0 - (y as f64 + 0.5) / (h as f64),
                                _ => (x as f64 + 0.5) / (w as f64),
                            };
                            let center = (rect_y_px as f64) + py * (rect_h_px as f64);
                            let left = center - span * 0.5;
                            let right = center + span * 0.5;
                            let r0 = left.floor() as i32;
                            let r1 = right.ceil() as i32;
                            let mut coverage = 0.0f64;
                            for row in r0..r1 {
                                let clamped = row.clamp(rect_top, rect_bottom - 1);
                                if (clamped + phase as i32) % 8 == 0 {
                                    let ov = right.min((row + 1) as f64) - left.max(row as f64);
                                    if ov > 0.0 {
                                        coverage += ov;
                                    }
                                }
                            }
                            let expected = (255.0 * coverage / span).round() as i32;
                            let actual = out_rgba[(y * (w as usize) + x) * 4] as i32;
                            let diff = (actual - expected).abs();
                            if diff > max_err {
                                max_err = diff;
                            }
                            if diff > 1 {
                                return Err(format!(
                                    "PixelSampling coverage mismatch at {w}x{h} rot={rot} crop={crop} phase={phase} ({x},{y}): actual={actual} expected={expected}"
                                ));
                            }
                        }
                    }
                    total_checks += 1;
                }
            }
        }
    }
    report.push_str(&format!(
        "[PASS] PixelSampling 4x4x2x8 analytical per-pixel coverage sweep ({total_checks} renders, max error={max_err}/255 <= 1)\n"
    ));

    cases.pass(
        "video.pixels",
        format!("{total_checks} renders, max error {max_err}/255"),
    );
    // 5. Temporary DisplayAbiV1 triad/opacity shader verifies viewport_origin invariance & opacity
    let tmp_triad_name = "_m1_tmp_triad.display.wgsl";
    let tmp_triad_path = gpu.shaders_dir.join(tmp_triad_name);
    fs::write(
        &tmp_triad_path,
        r#"
struct DisplayParams {
    source_rect: vec4<f32>,
    viewport_origin: vec2<f32>,
    output_size: vec2<f32>,
    rotation: u32,
    flip_horizontal: u32,
    smooth_sampling: u32,
    opacity: f32,
};
@group(0) @binding(0) var source_frame: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var nearest_sampler: sampler;
@group(0) @binding(3) var<uniform> params: DisplayParams;
struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
@vertex fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var out: VsOut;
    if (idx == 0u) { out.position = vec4<f32>(-1.0, 1.0, 0.0, 1.0); out.uv = vec2<f32>(0.0, 0.0); }
    else if (idx == 1u) { out.position = vec4<f32>(3.0, 1.0, 0.0, 1.0); out.uv = vec2<f32>(2.0, 0.0); }
    else { out.position = vec4<f32>(-1.0, -3.0, 0.0, 1.0); out.uv = vec2<f32>(0.0, 2.0); }
    return out;
}
#include "pixel-sampling.wgsl"
@fragment fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let rgb = sample_pixels(in.uv).rgb;
    let local_x = max(i32(floor(in.position.x - params.viewport_origin.x)), 0);
    let stripe = local_x % 3;
    var mask = vec3<f32>(0.91);
    if (stripe == 0) { mask.x = 1.0; } else if (stripe == 1) { mask.y = 1.0; } else { mask.z = 1.0; }
    return vec4<f32>(rgb * mask, params.opacity);
}
"#,
    )
    .map_err(|e| e.to_string())?;
    let triad_probe_res: Result<(), String> = (|| {
        let (crt_out, crt_fb, _) = gpu.render_display_once(
            &quad,
            SRC_W as u32,
            SRC_H as u32,
            512,
            480,
            tmp_triad_name,
            DisplayParams {
                viewport_origin: [0.0, 0.0],
                output_size: [512.0, 480.0],
                opacity: 1.0,
                ..Default::default()
            },
        )?;
        if crt_fb {
            return Err("temporary DisplayAbiV1 triad shader failed compilation and fell back!".to_string());
        }
        save_rgba_png(&out_dir.join("m1_crt_preview.png"), 512, 480, &crt_out)?;

        let (crt_v1, _, _) = gpu.render_display_once(
            &quad,
            SRC_W as u32,
            SRC_H as u32,
            512,
            480,
            tmp_triad_name,
            DisplayParams {
                viewport_origin: [1.0, 0.0],
                output_size: [512.0, 480.0],
                opacity: 1.0,
                ..Default::default()
            },
        )?;
        let (crt_none0, _, _) = gpu.render_display_once(
            &quad,
            SRC_W as u32,
            SRC_H as u32,
            512,
            480,
            tmp_triad_name,
            DisplayParams {
                viewport_origin: [0.0, 0.0],
                output_size: [512.0, 480.0],
                opacity: 1.0,
                ..Default::default()
            },
        )?;
        let (crt_v2, _, _) = gpu.render_display_once(
            &quad,
            SRC_W as u32,
            SRC_H as u32,
            512,
            480,
            tmp_triad_name,
            DisplayParams {
                viewport_origin: [2.0, 0.0],
                output_size: [512.0, 480.0],
                opacity: 1.0,
                ..Default::default()
            },
        )?;
        let p_n0_c300 = sample_rgba_at(&crt_none0, 512, 300, 120);
        let p_n1_c301 = sample_rgba_at(&crt_v1, 512, 301, 120);
        let p_n2_c302 = sample_rgba_at(&crt_v2, 512, 302, 120);
        if p_n0_c300[0].abs_diff(p_n1_c301[0]) > 4
            || p_n0_c300[1].abs_diff(p_n1_c301[1]) > 4
            || p_n0_c300[0].abs_diff(p_n2_c302[0]) > 4
            || p_n0_c300[1].abs_diff(p_n2_c302[1]) > 4
        {
            return Err(format!(
                "DisplayAbiV1 local triad mask shifted across viewport_origin: origin0@300={p_n0_c300:?}, origin1@301={p_n1_c301:?}, origin2@302={p_n2_c302:?}"
            ));
        }

        let (crt_half, _, _) = gpu.render_display_once(
            &quad,
            SRC_W as u32,
            SRC_H as u32,
            256,
            240,
            tmp_triad_name,
            DisplayParams {
                output_size: [256.0, 240.0],
                opacity: 0.5,
                ..Default::default()
            },
        )?;
        if sample_rgba_at(&crt_half, 256, 128, 120)[3] > 140 {
            return Err("DisplayAbiV1 opacity parameter not reflected in alpha channel".to_string());
        }
        Ok(())
    })();
    let _ = fs::remove_file(&tmp_triad_path);
    triad_probe_res?;
    report.push_str("[PASS] DisplayAbiV1 triad local viewport_origin invariance and opacity verified\n");

    cases.pass("video.opacity", "Viewport origin and opacity");
    // 6. Custom temporary *.display.wgsl using @binding(2) nearest_sampler vs @binding(1) linear_sampler
    // Use separate shaders for linear vs nearest so the test stays valid on OpenGL (which allows
    // at most one sampler statically paired with a texture per shader) as well as DX12.
    let mk_sampler_shader = |sampler_name: &str| {
        format!(
            r#"
struct DisplayParams {{
    source_rect: vec4<f32>,
    viewport_origin: vec2<f32>,
    output_size: vec2<f32>,
    rotation: u32,
    flip_horizontal: u32,
    smooth_sampling: u32,
    opacity: f32,
}};

@group(0) @binding(0) var source_frame: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var nearest_sampler: sampler;
@group(0) @binding(3) var<uniform> params: DisplayParams;

struct VsOut {{
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {{
    var out: VsOut;
    if (idx == 0u) {{
        out.position = vec4<f32>(-1.0, 1.0, 0.0, 1.0);
        out.uv = vec2<f32>(0.0, 0.0);
    }} else if (idx == 1u) {{
        out.position = vec4<f32>(3.0, 1.0, 0.0, 1.0);
        out.uv = vec2<f32>(2.0, 0.0);
    }} else {{
        out.position = vec4<f32>(-1.0, -3.0, 0.0, 1.0);
        out.uv = vec2<f32>(0.0, 2.0);
    }}
    return out;
}}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {{
    let c = textureSampleLevel(source_frame, {sampler_name}, in.uv, 0.0);
    return vec4<f32>(c.rgb, params.opacity);
}}
"#
        )
    };
    let tmp_nearest = gpu.shaders_dir.join("_m1_custom_nearest.display.wgsl");
    let tmp_linear = gpu.shaders_dir.join("_m1_custom_linear.display.wgsl");
    fs::write(&tmp_nearest, mk_sampler_shader("nearest_sampler")).map_err(|e| e.to_string())?;
    fs::write(&tmp_linear, mk_sampler_shader("linear_sampler")).map_err(|e| e.to_string())?;
    let discovered_with_custom = discover_display_presets(&gpu.shaders_dir);
    let custom_params = DisplayParams {
        output_size: [512.0, 480.0],
        ..Default::default()
    };
    let nearest_res = gpu.render_display_once(
        &quad,
        SRC_W as u32,
        SRC_H as u32,
        512,
        480,
        "_m1_custom_nearest.display.wgsl",
        custom_params,
    );
    let linear_res = gpu.render_display_once(
        &quad,
        SRC_W as u32,
        SRC_H as u32,
        512,
        480,
        "_m1_custom_linear.display.wgsl",
        custom_params,
    );
    let _ = fs::remove_file(&tmp_nearest);
    let _ = fs::remove_file(&tmp_linear);
    let (near_out, near_fb, near_fb_msg) = nearest_res?;
    let (lin_out, lin_fb, lin_fb_msg) = linear_res?;
    if near_fb
        || lin_fb
        || !discovered_with_custom
            .iter()
            .any(|p| p == "_m1_custom_nearest.display.wgsl")
    {
        return Err(format!(
            "Custom *.display.wgsl failed discovery or fell back (near_fb={near_fb} {near_fb_msg:?}, lin_fb={lin_fb} {lin_fb_msg:?})!"
        ));
    }
    // Near the vertical boundary x=255..257 (between Red and Green quadrants), linear != nearest so RGB diff > 0
    let p_near = sample_rgba_at(&near_out, 512, 255, 100);
    let p_lin = sample_rgba_at(&lin_out, 512, 255, 100);
    let boundary_diff = [
        p_lin[0].abs_diff(p_near[0]),
        p_lin[1].abs_diff(p_near[1]),
        p_lin[2].abs_diff(p_near[2]),
    ];
    if boundary_diff[0] == 0 && boundary_diff[1] == 0 {
        return Err(format!(
            "Expected linear_sampler != nearest_sampler at quadrant edge, got near={p_near:?} lin={p_lin:?}"
        ));
    }
    report.push_str(&format!(
        "[PASS] Custom *.display.wgsl verified distinct @binding(1) linear vs @binding(2) nearest (edge diff={boundary_diff:?})\n"
    ));

    cases.pass("video.samplers", "Linear and nearest samplers");
    // 7. Invalid WGSL fallback to display.wgsl cleanly without modifying persisted state
    let broken_path = gpu.shaders_dir.join("_m1_broken.display.wgsl");
    fs::write(&broken_path, "@fragment fn fs_main() -> @location(0) vec4<f32> { SYNTAX_ERR; }\n")
        .map_err(|e| e.to_string())?;
    let configured_preset = "_m1_broken.display.wgsl".to_string();
    let compiled_broken = compile_wgsl_validated(
        &gpu.device,
        "_m1_broken.display.wgsl",
        &fs::read_to_string(&broken_path).map_err(|e| e.to_string())?,
    );
    let (fb_out, used_fb, fb_msg) = gpu.render_display_once(
        &quad,
        SRC_W as u32,
        SRC_H as u32,
        256,
        240,
        &configured_preset,
        DisplayParams {
            output_size: [256.0, 240.0],
            ..Default::default()
        },
    )?;
    let _ = fs::remove_file(&broken_path);
    if compiled_broken.is_ok() || !used_fb || configured_preset != "_m1_broken.display.wgsl" {
        return Err("Broken shader fallback contract violated".to_string());
    }
    assert_near_rgb(sample_rgba_at(&fb_out, 256, 30, 30), [240, 20, 20], "fallback display.wgsl TL")?;
    report.push_str(&format!(
        "[PASS] Broken WGSL fell back cleanly to display.wgsl (configured preset unchanged; reason={})\n",
        fb_msg.unwrap_or_default()
    ));

    cases.pass("video.fallback", "Invalid shader fallback");
    // 8. Valid WGSL module that fails backend pipeline creation (e.g. two samplers on one texture
    // under OpenGL) must fall back cleanly without panicking.
    let multi_path = gpu.shaders_dir.join("_m1_multi_sampler.display.wgsl");
    let multi_src = r#"
struct DisplayParams {
    source_rect: vec4<f32>,
    viewport_origin: vec2<f32>,
    output_size: vec2<f32>,
    rotation: u32,
    flip_horizontal: u32,
    smooth_sampling: u32,
    opacity: f32,
};
@group(0) @binding(0) var source_frame: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var nearest_sampler: sampler;
@group(0) @binding(3) var<uniform> params: DisplayParams;
struct VsOut { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var out: VsOut;
    if (idx == 0u) { out.position = vec4<f32>(-1.0, 1.0, 0.0, 1.0); out.uv = vec2<f32>(0.0, 0.0); }
    else if (idx == 1u) { out.position = vec4<f32>(3.0, 1.0, 0.0, 1.0); out.uv = vec2<f32>(2.0, 0.0); }
    else { out.position = vec4<f32>(-1.0, -3.0, 0.0, 1.0); out.uv = vec2<f32>(0.0, 2.0); }
    return out;
}
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let a = textureSampleLevel(source_frame, linear_sampler, in.uv, 0.0);
    let b = textureSampleLevel(source_frame, nearest_sampler, in.uv, 0.0);
    return vec4<f32>(0.5 * (a.rgb + b.rgb), params.opacity);
}
"#;
    compile_wgsl_validated(&gpu.device, "_m1_multi_sampler.display.wgsl", multi_src)
        .map_err(|e| format!("Expected multi-sampler WGSL module to validate cleanly: {e}"))?;
    fs::write(&multi_path, multi_src).map_err(|e| e.to_string())?;
    let multi_res = gpu.render_display_once(
        &quad,
        SRC_W as u32,
        SRC_H as u32,
        256,
        240,
        "_m1_multi_sampler.display.wgsl",
        DisplayParams {
            output_size: [256.0, 240.0],
            ..Default::default()
        },
    );
    let _ = fs::remove_file(&multi_path);
    let (multi_out, multi_fb, multi_msg) = multi_res?;
    assert_near_rgb(
        sample_rgba_at(&multi_out, 256, 30, 30),
        [240, 20, 20],
        "multi-sampler shader TL",
    )?;
    if !crate::video::wgpu_renderer::active_gpu_backend().supports_multiple_samplers() {
        let reason = multi_msg.as_deref().unwrap_or_default();
        if !multi_fb || !reason.contains("WGSL display ABI") {
            return Err(format!(
                "Expected the single-sampler backend to fall back during pipeline creation on multi-sampler shader (fb={multi_fb}, reason={reason:?})"
            ));
        }
        report.push_str(&format!(
            "[PASS] Valid WGSL failing single-sampler pipeline creation fell back cleanly to display.wgsl (reason={reason})\n"
        ));
    } else {
        if multi_fb {
            return Err(format!(
                "Expected backend to render multi-sampler DisplayAbiV1 shader directly without fallback (reason={multi_msg:?})"
            ));
        }
        report.push_str(&format!(
            "[PASS] Multi-sampler DisplayAbiV1 shader rendered directly on {:?}\n",
            crate::video::wgpu_renderer::active_gpu_backend()
        ));
    }

    cases.pass(
        "video.multisampler",
        "Multiple samplers or capability-based fallback",
    );
    // 9. Built-in pixel-art .slangp presets (Scale2x, hq2x, xBRZ): real GPU render pixel checks
    verify_pixel_art_slangp_presets(&originals, &mut report)?;

    cases.pass("video.pixel-art", "Scale2x, hq2x and xBRZ GPU pixel checks");
    let report_path = out_dir.join("sampling_report.txt");
    fs::write(&report_path, &report).map_err(|e| format!("write {report_path:?}: {e}"))?;
    println!("{report}");
    Ok(())
}

fn verify_pixel_art_slangp_presets(shaders_dir: &Path, report: &mut String) -> Result<(), String> {
    use crate::video::readback::read_rgba8;
    use crate::video::slang_chain::{FrameStep, LayerBlit, OutputRect, SlangChain, SlangDevice};
    use crate::video::wgpu_renderer::{frame_texture, PresentContext};
    use yukines_desktop::config::{resolve_builtin_slangp, HQ2X_SHADER, SCALE2X_SHADER, XBRZ_SHADER};

    const W: usize = 16;
    const H: usize = 16;
    let mut src = vec![0u8; W * H * 4];
    for px in src.chunks_exact_mut(4) {
        px[3] = 255;
    }
    let set_px = |buf: &mut [u8], x: usize, y: usize, rgb: [u8; 3]| {
        let off = (y * W + x) * 4;
        buf[off] = rgb[0];
        buf[off + 1] = rgb[1];
        buf[off + 2] = rgb[2];
        buf[off + 3] = 255;
    };
    let white = [255, 255, 255];
    let black = [0, 0, 0];

    // Solid boundary corners at (0,0) and (15,15)
    let tl_col = [200, 40, 20];
    let br_col = [20, 80, 220];
    for &(x, y) in &[(0, 0), (1, 0), (0, 1)] {
        set_px(&mut src, x, y, tl_col);
    }
    for &(x, y) in &[(15, 15), (14, 15), (15, 14)] {
        set_px(&mut src, x, y, br_col);
    }

    // Pattern A at (3,3): isolated black dot surrounded by white -> hq2x rule 14 (Interp10 = 31)
    for y in 2..=4 {
        for x in 2..=4 {
            set_px(&mut src, x, y, white);
        }
    }
    set_px(&mut src, 3, 3, black);

    // Pattern B at (10,4): top=(10,3) white, left=(9,4) white, all other neighbors black ->
    // Scale2x TL=255, hq2x rule 15 (similar(d,t) -> 127), xBRZ diagonal blend (~127)
    set_px(&mut src, 10, 3, white);
    set_px(&mut src, 9, 4, white);

    // Pattern C at (10,10): top-left/top/top-right/left white, rest black ->
    // hq2x rule 13 (Interp9 = (2*0 + 3*255 + 3*255)/8 = 191)
    for &(x, y) in &[(9, 9), (10, 9), (11, 9), (9, 10)] {
        set_px(&mut src, x, y, white);
    }

    // Pattern D at (3,10): rs = (1<<3)|(1<<7) = 136 -> hq2x rule 18 (similar(t,r) -> 63)
    set_px(&mut src, 2, 9, [255, 0, 0]);
    set_px(&mut src, 3, 9, white);
    set_px(&mut src, 4, 9, [0, 0, 255]);
    set_px(&mut src, 2, 10, black);
    set_px(&mut src, 3, 10, black);
    set_px(&mut src, 4, 10, white);
    set_px(&mut src, 2, 11, [0, 255, 0]);
    set_px(&mut src, 3, 11, [255, 255, 0]);
    set_px(&mut src, 4, 11, black);

    // Pattern E at (10,14): transpose of D -> rs = (1<<1)|(1<<7) = 130 -> hq2x rule 19 (similar(d,u) -> 63)
    set_px(&mut src, 9, 13, [255, 0, 0]);
    set_px(&mut src, 10, 13, black);
    set_px(&mut src, 11, 13, [0, 255, 0]);
    set_px(&mut src, 9, 14, white);
    set_px(&mut src, 10, 14, black);
    set_px(&mut src, 11, 14, [255, 255, 0]);
    set_px(&mut src, 9, 15, [0, 0, 255]);
    set_px(&mut src, 10, 15, white);
    set_px(&mut src, 11, 15, black);

    let ctx = PresentContext::new(false)?;
    let slang_gpu = SlangDevice::new(&ctx);
    let blit = LayerBlit::new(&slang_gpu)?;
    let (input_tex, _) = frame_texture(
        &slang_gpu.device,
        "pixel_art_probe_src",
        (W as u32, H as u32),
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    );
    slang_gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &input_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &src,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some((W * 4) as u32),
            rows_per_image: Some(H as u32),
        },
        wgpu::Extent3d {
            width: W as u32,
            height: H as u32,
            depth_or_array_layers: 1,
        },
    );
    let (layer_tex, _) = frame_texture(
        &slang_gpu.device,
        "pixel_art_probe_dst",
        ((W * 2) as u32, (H * 2) as u32),
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let rect = OutputRect {
        origin: (0, 0),
        size: ((W * 2) as u32, (H * 2) as u32),
    };

    let render_preset = |name: &str| -> Result<Vec<u8>, String> {
        let path = resolve_builtin_slangp(shaders_dir, name)
            .ok_or_else(|| format!("unresolved builtin preset {name}"))?;
        let mut chain = SlangChain::load(&slang_gpu, &path)?;
        let sub = chain.render(&blit, &input_tex, &layer_tex, rect, FrameStep::Advance(0))?;
        slang_gpu.wait(Some(sub))?;
        read_rgba8(
            &slang_gpu.device,
            &slang_gpu.queue,
            &layer_tex,
            (W * 2) as u32,
            (H * 2) as u32,
            None,
        )
    };
    let px = |buf: &[u8], x: usize, y: usize| -> [u8; 3] {
        let off = (y * (W * 2) + x) * 4;
        [buf[off], buf[off + 1], buf[off + 2]]
    };

    // 1. Scale2x
    let s2x = render_preset(SCALE2X_SHADER)?;
    if px(&s2x, 0, 0) != tl_col || px(&s2x, 31, 31) != br_col {
        return Err(format!("Scale2x boundary mismatch: tl={:?} br={:?}", px(&s2x, 0, 0), px(&s2x, 31, 31)));
    }
    if px(&s2x, 6, 6) != black || px(&s2x, 7, 7) != black {
        return Err(format!("Scale2x isolated dot should remain black, got {:?}", px(&s2x, 6, 6)));
    }
    if px(&s2x, 20, 8) != white || px(&s2x, 21, 8) != black || px(&s2x, 20, 9) != black || px(&s2x, 21, 9) != black {
        return Err(format!(
            "Scale2x diagonal corner mismatch: TL={:?} TR={:?} BL={:?} BR={:?}",
            px(&s2x, 20, 8), px(&s2x, 21, 8), px(&s2x, 20, 9), px(&s2x, 21, 9)
        ));
    }

    // 2. hq2x (verifies fixed secondary neighbor comparisons: rules 13, 14, 15, 18, 19)
    let hq = render_preset(HQ2X_SHADER)?;
    if px(&hq, 0, 0) != tl_col || px(&hq, 31, 31) != br_col {
        return Err(format!("hq2x boundary mismatch: tl={:?} br={:?}", px(&hq, 0, 0), px(&hq, 31, 31)));
    }
    for &(qx, qy) in &[(6, 6), (7, 6), (6, 7), (7, 7)] {
        if px(&hq, qx, qy) != [31, 31, 31] {
            return Err(format!("hq2x rule 14 (Interp10) mismatch at ({qx},{qy}): {:?}", px(&hq, qx, qy)));
        }
    }
    if px(&hq, 20, 8) != [127, 127, 127] {
        return Err(format!("hq2x rule 15 (similar(d,t)) mismatch at (20,8): {:?}", px(&hq, 20, 8)));
    }
    if px(&hq, 20, 20) != [191, 191, 191] {
        return Err(format!("hq2x rule 13 (Interp9) mismatch at (20,20): {:?}", px(&hq, 20, 20)));
    }
    if px(&hq, 6, 20) != [63, 63, 63] {
        return Err(format!("hq2x rule 18 (similar(t,r)) mismatch at (6,20): {:?}", px(&hq, 6, 20)));
    }
    if px(&hq, 20, 28) != [63, 63, 63] {
        return Err(format!("hq2x rule 19 (similar(d,u)) mismatch at (20,28): {:?}", px(&hq, 20, 28)));
    }

    // 3. xBRZ (verifies boundary clamping, shape-1 21/100 4-way dot rounding, and diagonal smoothing)
    let xb = render_preset(XBRZ_SHADER)?;
    if px(&xb, 0, 0) != tl_col || px(&xb, 31, 31) != br_col {
        return Err(format!("xBRZ boundary mismatch: tl={:?} br={:?}", px(&xb, 0, 0), px(&xb, 31, 31)));
    }
    for &(qx, qy) in &[(6, 6), (7, 6), (6, 7), (7, 7)] {
        if px(&xb, qx, qy) != [53, 53, 53] {
            return Err(format!(
                "xBRZ isolated dot shape-1 (21/100) 4-way symmetry mismatch at ({qx},{qy}): {:?}",
                px(&xb, qx, qy)
            ));
        }
    }
    let diag = px(&xb, 20, 8);
    if diag != [127, 127, 127] || px(&xb, 21, 9) != black {
        return Err(format!(
            "xBRZ diagonal blend mismatch at (20,8)={diag:?}, (21,9)={:?}",
            px(&xb, 21, 9)
        ));
    }

    report.push_str(&format!(
        "[PASS] Built-in pixel-art .slangp presets rendered and verified pixel-accurately on {:?} (Scale2x, hq2x rules 13/14/15/18/19, xBRZ diagonal blend={:?})\n",
        crate::video::wgpu_renderer::active_gpu_backend(),
        diag
    ));
    Ok(())
}
