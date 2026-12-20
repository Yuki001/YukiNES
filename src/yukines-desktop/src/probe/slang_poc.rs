use super::{save_rgba_png, slang_fixtures as fixtures};
use crate::video::{
    readback::read_rgba8,
    slang_chain::{ChainInfo, FrameStep, LayerBlit, OutputRect, SlangChain, SlangDevice},
    wgpu_renderer::{frame_texture, PresentContext},
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const FRAMES_PER_BATCH: usize = 8;
const TIMED_FRAMES: usize = 24;

struct Options {
    out_dir: PathBuf,
    presets: Vec<PathBuf>,
    png: bool,
}

pub fn run(
    args: &[String],
    out: &Path,
    cases: &mut yukines_desktop::probe_report::Cases,
) -> Result<(), String> {
    let mut options = Options {
        out_dir: out.to_path_buf(),
        presets: Vec::new(),
        png: false,
    };
    let mut args = args.iter();
    while let Some(option) = args.next() {
        match option.as_str() {
            "--preset" => {
                let path = args
                    .next()
                    .filter(|arg| !arg.starts_with("--"))
                    .ok_or("missing path after --preset")?;
                options.presets.push(PathBuf::from(path));
            }
            "--png" => options.png = true,
            _ => return Err(format!("unknown Slang PoC option {option}")),
        }
    }

    let report_path = options.out_dir.join("report.json");
    std::fs::create_dir_all(&options.out_dir).map_err(|error| error.to_string())?;
    let (report, passed) = match measure(&options) {
        Ok(result) => result,
        Err(error) => (json!({ "passed": false, "startup_error": error }), false),
    };
    if let Some(builtin) = report["built_in"].as_object() {
        for (id, item) in builtin {
            cases.check(
                &format!("slang.{id}"),
                item["passed"] == true,
                item["error"].as_str().unwrap_or(id),
            );
        }
    }
    let report = serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?;
    println!("{report}");
    std::fs::write(&report_path, report).map_err(|error| format!("{report_path:?}: {error}"))?;
    if !passed {
        return Err(format!("one or more cases failed; see {report_path:?}"));
    }
    Ok(())
}

fn measure(options: &Options) -> Result<(Value, bool), String> {
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?.as_nanos();
    let run_root = options.out_dir.join("fixtures")
        .join(format!("{}-{timestamp}", std::process::id()));
    let initial_root = run_root.join("initial");
    let relocated_root = run_root.join("relocated 预设");
    fixtures::write(&initial_root)?;
    let context = PresentContext::new(false)?;
    let gpu = SlangDevice::new(&context);
    let probe = Probe { gpu: &gpu, blit: LayerBlit::new(&gpu)?, options };
    let source = probe.source((4, 4), true)?;
    let target = probe.target((12, 8))?;
    let resized = probe.target((16, 12))?;
    let cases = [
        ("parameter", probe.parameter(&initial_root, &source, &target)),
        ("history_feedback", probe.temporal(&initial_root, &source, &target, &resized)),
        ("viewport_and_final_feedback", probe.viewport(&initial_root, &source, &target, &resized)),
        ("errors_and_recovery", probe.recovery(&initial_root, &source, &target, &resized)),
        ("reference_lut_and_relocation", probe.reference(&initial_root, &relocated_root, &source, &target)),
    ];
    let mut passed = cases.iter().all(|(_, result)| result.is_ok());
    let mut builtin = serde_json::Map::new();
    for (name, result) in cases {
        builtin.insert(name.to_owned(), match result {
            Ok(details) => json!({ "passed": true, "details": details }),
            Err(error) => json!({ "passed": false, "error": error }),
        });
    }

    let external_source = probe.source((256, 240), true)?;
    let external_target = probe.target((512, 480))?;
    let external_resized = probe.target((640, 512))?;
    probe.upload_pattern(&external_source)?;
    let external = options.presets.iter().enumerate().map(|(index, path)| {
        let (sample, sample_passed) = probe.external(
            path, index, &external_source, &external_target, &external_resized,
        );
        passed &= sample_passed;
        sample
    }).collect::<Vec<_>>();
    Ok((json!({
        "device": device_report(&context),
        "built_in": builtin,
        "external": external,
        "passed": passed,
    }), passed))
}

fn device_report(context: &PresentContext) -> Value {
    let adapter = context.adapter();
    let formats = [
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        wgpu::TextureFormat::Bgra8Unorm,
        wgpu::TextureFormat::Rgba16Float,
        wgpu::TextureFormat::Rgba32Float,
        wgpu::TextureFormat::Rg32Float,
        wgpu::TextureFormat::R32Float,
        wgpu::TextureFormat::Rgb10a2Unorm,
    ];
    let formats = formats.into_iter().map(|format| {
        let info = adapter.get_texture_format_features(format);
        (format!("{format:?}"), json!({
            "renderable": info.allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT),
            "filterable": info.flags.contains(wgpu::TextureFormatFeatureFlags::FILTERABLE),
            "usages": format!("{:?}", info.allowed_usages),
            "flags": format!("{:?}", info.flags),
        }))
    }).collect::<serde_json::Map<_, _>>();
    let limits = |limits: wgpu::Limits| json!({
        "max_bind_groups": limits.max_bind_groups,
        "max_bindings_per_bind_group": limits.max_bindings_per_bind_group,
        "max_sampled_textures_per_shader_stage": limits.max_sampled_textures_per_shader_stage,
        "max_samplers_per_shader_stage": limits.max_samplers_per_shader_stage,
        "max_uniform_buffers_per_shader_stage": limits.max_uniform_buffers_per_shader_stage,
        "max_non_sampler_bindings": limits.max_non_sampler_bindings,
        "max_texture_dimension_2d": limits.max_texture_dimension_2d,
        "max_buffer_size": limits.max_buffer_size,
    });
    json!({
        "adapter": context.adapter_name,
        "backend": context.backend_name,
        "driver": adapter.get_info().driver_info,
        "adapter_features": format!("{:?}", adapter.features()),
        "device_features": format!("{:?}", context.device.features()),
        "downlevel": format!("{:?}", adapter.get_downlevel_capabilities()),
        "adapter_limits": limits(adapter.limits()),
        "device_limits": limits(context.device.limits()),
        "adapter_formats": formats,
        "dx12_cbv_srv_uav_heap_slots": crate::video::wgpu_renderer::active_gpu_backend()
            .binding_heap_slots(&context.device.limits()),
        "descriptor_workload": "reflected binding estimate; live heap occupancy unavailable",
    })
}

struct Target {
    layer: wgpu::Texture,
    rect: OutputRect,
}

struct Probe<'a> {
    gpu: &'a SlangDevice,
    blit: LayerBlit,
    options: &'a Options,
}

impl Probe<'_> {
    fn source(&self, size: (u32, u32), history_copy: bool) -> Result<wgpu::Texture, String> {
        let mut uses = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        if history_copy {
            uses |= wgpu::TextureUsages::COPY_SRC;
        }
        self.gpu.checked("probe source allocation", || {
            Ok(frame_texture(&self.gpu.device, "Slang PoC source", size, uses).0)
        })
    }

    fn target(&self, size: (u32, u32)) -> Result<Target, String> {
        self.gpu.checked("probe layer allocation", || {
            let layer = frame_texture(
                &self.gpu.device,
                "Slang PoC layer with borders",
                (size.0 + 8, size.1 + 6),
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            ).0;
            Ok(Target { layer, rect: OutputRect { origin: (3, 2), size } })
        })
    }

    fn upload(&self, source: &wgpu::Texture, rgba: &[u8]) -> Result<(), String> {
        self.gpu.checked("probe upload", || {
            self.gpu.queue.write_texture(source.as_image_copy(), rgba, wgpu::TexelCopyBufferLayout {
                offset: 0, bytes_per_row: Some(source.width() * 4), rows_per_image: Some(source.height()),
            }, source.size());
            Ok(())
        })
    }

    fn solid(&self, source: &wgpu::Texture, color: [u8; 4]) -> Result<(), String> {
        self.upload(source, &color.repeat((source.width() * source.height()) as usize))
    }

    fn upload_pattern(&self, source: &wgpu::Texture) -> Result<(), String> {
        let mut pixels = Vec::new();
        for y in 0..source.height() {
            for x in 0..source.width() {
                pixels.extend_from_slice(&[x as u8, y as u8, ((x ^ y) & 0xff) as u8, 255]);
            }
        }
        self.upload(source, &pixels)
    }

    fn render(
        &self, chain: &mut SlangChain, source: &wgpu::Texture, target: &Target, step: FrameStep,
    ) -> Result<wgpu::SubmissionIndex, String> {
        chain.render(&self.blit, source, &target.layer, target.rect, step)
    }

    fn read(&self, target: &Target) -> Result<Vec<u8>, String> {
        self.gpu.checked("probe pixel readback", || {
            read_rgba8(&self.gpu.device, &self.gpu.queue, &target.layer,
                target.layer.width(), target.layer.height(), Some(Duration::from_secs(15)))
        })
    }

    fn save(&self, label: &str, target: &Target, pixels: &[u8]) -> Result<(), String> {
        if self.options.png {
            save_rgba_png(&self.options.out_dir.join(format!("{label}.png")),
                target.layer.width(), target.layer.height(), pixels)?;
        }
        Ok(())
    }

    fn expect_pixels(
        &self, target: &Target, name: &str, color: [u8; 4],
    ) -> Result<Vec<u8>, String> {
        let pixels = self.read(target)?;
        let (left, top) = target.rect.origin;
        let (width, height) = target.rect.size;
        for (index, pixel) in pixels.chunks_exact(4).enumerate() {
            let x = index as u32 % target.layer.width();
            let y = index as u32 / target.layer.width();
            let inside = (left..left + width).contains(&x) && (top..top + height).contains(&y);
            let expected = if inside { color } else { [0, 0, 0, 255] };
            if pixel[3] != expected[3] || pixel[..3].iter().zip(expected)
                .any(|(&actual, wanted)| actual.abs_diff(wanted) > u8::from(inside))
            {
                return Err(format!("{name} pixel ({x}, {y}): expected {expected:?}, got {pixel:?}"));
            }
        }
        Ok(pixels)
    }

    fn parameter(&self, root: &Path, source: &wgpu::Texture, target: &Target) -> Result<Value, String> {
        let mut chain = SlangChain::load(self.gpu, &root.join(fixtures::PARAMETER))?;
        if chain.parameter("POC_GAIN") != Some(0.5) || chain.info().parameters.len() != 1 {
            return Err("reflected parameter or preset override missing".to_owned());
        }
        self.solid(source, [160, 96, 32, 255])?;
        self.render(&mut chain, source, target, FrameStep::Advance(0))?;
        self.expect_pixels(target, "parameter default", [80, 48, 16, 255])?;
        chain.set_parameter("POC_GAIN", 0.75)?;
        if chain.parameter("POC_GAIN") != Some(0.75) {
            return Err("runtime parameter did not change".to_owned());
        }
        self.render(&mut chain, source, target, FrameStep::Redraw)?;
        let pixels = self.expect_pixels(target, "parameter redraw", [120, 72, 24, 255])?;
        self.save("parameter", target, &pixels)?;
        Ok(json!({ "chain": chain.info(), "default_gain": 0.5, "redraw_gain": 0.75 }))
    }

    fn reference(
        &self, initial: &Path, relocated: &Path, source: &wgpu::Texture, target: &Target,
    ) -> Result<Value, String> {
        let roots = [initial, relocated];
        for root in roots {
            if root == relocated {
                std::fs::rename(initial, relocated)
                    .map_err(|error| format!("relocate {initial:?} to {relocated:?}: {error}"))?;
            }
            let mut chain = SlangChain::load(self.gpu, &root.join(fixtures::REFERENCE))?;
            if chain.info().passes != 2 {
                return Err("nested preset did not resolve both passes".to_owned());
            }
            self.render(&mut chain, source, target, FrameStep::Advance(0))?;
            let pixels = self.expect_pixels(target, "nested mipmapped LUT", fixtures::LUT_RGBA)?;
            self.save("reference-lut", target, &pixels)?;
        }
        Ok(json!({ "passes": 2, "lut_rgba": fixtures::LUT_RGBA, "roots": roots }))
    }

    fn temporal(
        &self, root: &Path, source: &wgpu::Texture, target: &Target, resized: &Target,
    ) -> Result<Value, String> {
        let path = root.join(fixtures::TEMPORAL);
        let mut baseline = SlangChain::load(self.gpu, &path)?;
        let mut paused = SlangChain::load(self.gpu, &path)?;
        if paused.info().history_frames != 1 || paused.info().feedback_passes != [0] {
            return Err("history or feedback reflection missing".to_owned());
        }
        let sequence = [[0, 16, 32, 255], [32, 48, 64, 255], [64, 96, 96, 255], [96, 160, 128, 255]];
        for (frame, color) in sequence.into_iter().enumerate() {
            self.solid(source, [color[2], 0, 0, 255])?;
            self.render(&mut baseline, source, target, FrameStep::Advance(frame))?;
            let uninterrupted = self.expect_pixels(target, "uninterrupted frame", color)?;
            self.render(&mut paused, source, target, FrameStep::Advance(frame))?;
            if self.expect_pixels(target, "frame after pause", color)? != uninterrupted {
                return Err(format!("pause changed the pixel sequence at frame {frame}"));
            }
            self.solid(source, [224, 0, 0, 255])?;
            for _ in 0..3 {
                self.render(&mut paused, source, target, FrameStep::Redraw)?;
                if self.read(target)? != uninterrupted {
                    return Err(format!("same-size redraw changed frame {frame}"));
                }
            }
            self.render(&mut paused, source, resized, FrameStep::Redraw)?;
            self.expect_pixels(resized, "paused resize reuses output", color)?;
        }
        paused.set_parameter("POC_FEEDBACK_GAIN", 0.25)?;
        self.render(&mut paused, source, target, FrameStep::Redraw)?;
        self.expect_pixels(target, "paused parameter change reuses output", sequence[3])?;
        self.solid(source, [160, 0, 0, 255])?;
        self.render(&mut paused, source, resized, FrameStep::Advance(sequence.len()))?;
        self.expect_pixels(resized, "resized frame keeps input history", [128, 40, 160, 255])?;
        paused.reset(self.gpu)?;
        self.solid(source, [128, 0, 0, 255])?;
        self.render(&mut paused, source, target, FrameStep::Advance(0))?;
        let pixels = self.expect_pixels(target, "reset history and feedback", [0, 32, 128, 255])?;
        self.save("temporal-reset", target, &pixels)?;
        Ok(json!({ "chain": paused.info(), "sequence": sequence, "redraws_per_frame": 4,
            "paused_parameter_applies_on_next_advance": true,
            "after_resize": [128, 40, 160, 255], "after_reset": [0, 32, 128, 255] }))
    }

    fn viewport(
        &self, root: &Path, source: &wgpu::Texture, target: &Target, resized: &Target,
    ) -> Result<Value, String> {
        let mut chain = SlangChain::load(self.gpu, &root.join(fixtures::VIEWPORT))?;
        if chain.info().feedback_passes != [1] {
            return Err("final pass feedback reflection missing".to_owned());
        }
        for (frame, (target, feedback)) in [(target, 32), (target, 64), (resized, 32), (resized, 64),
                                           (target, 32)].into_iter().enumerate() {
            self.render(&mut chain, source, target, FrameStep::Advance(frame))?;
            let (w, h) = target.rect.size;
            let pixels = self.expect_pixels(target, "viewport scaling and feedback", [w as u8, h as u8, feedback, 255])?;
            self.save(&format!("viewport-{frame}"), target, &pixels)?;
        }
        Ok(json!({ "chain": chain.info(), "rect_origin": target.rect.origin,
            "sizes": [target.rect.size, resized.rect.size, target.rect.size] }))
    }

    fn recovery(
        &self, root: &Path, source: &wgpu::Texture, target: &Target, resized: &Target,
    ) -> Result<Value, String> {
        let mut errors = serde_json::Map::new();
        self.solid(source, [80, 60, 40, 25])?;
        for (key, expected_stage) in [
            (fixtures::BAD_SHADER, "reflect"),
            (fixtures::MISSING_LUT, "parse preset"),
            (fixtures::BAD_TARGET, "wgpu pipeline creation"),
        ] {
            let error = match SlangChain::load(self.gpu, &root.join(key)) {
                Ok(_) => return Err(format!("{key} unexpectedly loaded")),
                Err(error) => error,
            };
            if !error.starts_with(expected_stage) {
                return Err(format!("{key} failed during the wrong stage: {error}"));
            }
            errors.insert(key.to_owned(), json!(error));
            self.blit.fallback(source, &target.layer, target.rect)?;
            self.expect_pixels(target, "fallback after bad preset", [80, 60, 40, 255])?;
        }

        // A history chain will encode a texture copy. A source intentionally
        // missing COPY_SRC makes that fail on any backend, even with valid dimensions.
        let bad_source = self.source((4, 4), false)?;
        self.solid(&bad_source, [40, 60, 80, 255])?;
        let mut chain = SlangChain::load(self.gpu, &root.join(fixtures::TEMPORAL))?;
        let error = self.render(&mut chain, &bad_source, target, FrameStep::Advance(0))
            .err().ok_or_else(|| "first frame unexpectedly accepted a history source without COPY_SRC".to_owned())?;
        if !error.starts_with("wgpu first Slang frame") {
            return Err(error);
        }
        errors.insert("first_frame".to_owned(), json!(error));
        self.blit.fallback(source, &target.layer, target.rect)?;
        self.expect_pixels(target, "fallback after first frame validation", [80, 60, 40, 255])?;

        chain.reset(self.gpu)?;
        self.render(&mut chain, source, target, FrameStep::Advance(0))?;
        self.expect_pixels(target, "recovered first frame", [0, 40, 80, 255])?;
        let error = self.render(&mut chain, &bad_source, resized, FrameStep::Advance(1))
            .err().ok_or_else(|| "resize unexpectedly accepted a history source without COPY_SRC".to_owned())?;
        if !error.starts_with("wgpu Slang frame after resize") {
            return Err(error);
        }
        errors.insert("resize".to_owned(), json!(error));
        self.blit.fallback(source, &resized.layer, resized.rect)?;
        self.expect_pixels(resized, "fallback after resize validation", [80, 60, 40, 255])?;
        let mut recovered = SlangChain::load(self.gpu, &root.join(fixtures::PARAMETER))?;
        self.render(&mut recovered, source, resized, FrameStep::Advance(0))?;
        let pixels = self.expect_pixels(resized, "new pipeline after resize error", [40, 30, 20, 255])?;
        self.save("recovered", resized, &pixels)?;
        Ok(json!({ "captured_errors": errors, "fallback_recovered_on_same_device": true }))
    }

    fn external(
        &self, path: &Path, index: usize, source: &wgpu::Texture, target: &Target, resized: &Target,
    ) -> (Value, bool) {
        let start = Instant::now();
        let chain = SlangChain::load(self.gpu, path);
        let cold_ms = start.elapsed().as_secs_f64() * 1000.0;
        let mut report = ExternalReport {
            path, cold_load_ms: cold_ms, load_ok: chain.is_ok(), first_frame_ok: false,
            average_render_ms: None, resize_roundtrip_ok: None, info: None, error: None,
        };
        let result = chain.and_then(|mut chain| {
            let first_frame = self.render(&mut chain, source, target, FrameStep::Advance(0))
                .and_then(|id| self.gpu.wait(Some(id)));
            report.first_frame_ok = first_frame.is_ok();
            let result = first_frame.and_then(|()| {
                let start = Instant::now();
                for frame in 1..=TIMED_FRAMES {
                    self.render(&mut chain, source, target, FrameStep::Advance(frame))?;
                    if frame % FRAMES_PER_BATCH == 0 {
                        self.gpu.wait(None)?;
                    }
                }
                report.average_render_ms =
                    Some(start.elapsed().as_secs_f64() * 1000.0 / TIMED_FRAMES as f64);
                let resize = (|| {
                    self.render(&mut chain, source, resized, FrameStep::Redraw)?;
                    self.render(&mut chain, source, resized, FrameStep::Advance(1 + TIMED_FRAMES))?;
                    self.render(&mut chain, source, target, FrameStep::Advance(2 + TIMED_FRAMES))?;
                    self.gpu.wait(None)
                })();
                report.resize_roundtrip_ok = Some(resize.is_ok());
                resize?;
                if self.options.png {
                    self.save(&format!("external-{}", index + 1), target, &self.read(target)?)?;
                }
                Ok(())
            });
            report.info = Some(chain.info().clone());
            result
        });
        let passed = result.is_ok();
        report.error = result.err();
        (json!({
            "result": report,
            "source_size": [source.width(), source.height()],
            "viewport_sizes": [target.rect.size, resized.rect.size, target.rect.size],
            "timed_frames": TIMED_FRAMES,
            "submissions_per_batch_without_wait": FRAMES_PER_BATCH,
            "timing_method": "wall time for encoding, submission and batch completion; excludes readback",
            "estimated_non_sampler_descriptors_per_batch": report.info.as_ref()
                .map(|info| info.non_sampler_descriptors_per_frame_estimate * FRAMES_PER_BATCH),
        }), passed)
    }
}

#[derive(serde::Serialize)]
struct ExternalReport<'a> {
    path: &'a Path,
    cold_load_ms: f64,
    load_ok: bool,
    first_frame_ok: bool,
    average_render_ms: Option<f64>,
    resize_roundtrip_ok: Option<bool>,
    info: Option<ChainInfo>,
    error: Option<String>,
}
