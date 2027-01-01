use super::wgpu_renderer::{capture_device_errors, frame_texture, PresentContext};
use super::shader_lib::{locate_shaders_dir, read_shader};
use librashader::presets::{ShaderFeatures, ShaderPreset, ShaderPresetPack};
use librashader::reflect::{
    naga::Naga, semantics::TextureSemantics, targets::WGSL, CompilePresetTarget, ReflectShader,
    SpirvCompilation,
};
use librashader::runtime::{
    wgpu::{error::FilterChainError, FilterChain, FrameOptions, WgpuOutputView},
    FilterChainParameters, Size, Viewport,
};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use yukines_desktop::config::ParameterValues;
use yukines_desktop::ui::shader_parameters::{valid_overrides, ParameterSpec};

/// Scopes cover the calling thread. The compile worker also collects unscoped
/// errors from the runtime's internal Rayon pipeline creation threads.
#[derive(Clone)]
pub(crate) struct SlangDevice {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    surface_lock: Arc<Mutex<()>>,
    worker_error: Arc<Mutex<Option<String>>>,
    owner_error: Arc<Mutex<Option<String>>>,
    device_lost: Arc<Mutex<Option<String>>>,
}

impl SlangDevice {
    pub fn new(context: &PresentContext) -> Self {
        let worker_error = Arc::new(Mutex::new(None));
        let device_lost = Arc::new(Mutex::new(None));
        let owner_error = Arc::new(Mutex::new(None));
        let owner_thread = std::thread::current().id();
        let owner_errors = Arc::clone(&owner_error);
        let errors = Arc::clone(&worker_error);
        let lost = Arc::clone(&device_lost);
        // librashader creates GPU pipelines on Rayon workers. wgpu scopes only
        // see errors raised on the thread that pushed them.
        context.device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            let destination = if std::thread::current().id() == owner_thread {
                &owner_errors
            } else {
                &errors
            };
            destination.lock().unwrap().get_or_insert_with(|| error.to_string());
        }));
        context.device.set_device_lost_callback(move |reason, message| {
            *lost.lock().unwrap() = Some(format!("{reason:?}: {message}"));
        });
        Self {
            device: context.device.clone(),
            queue: context.queue.clone(),
            surface_lock: Arc::clone(&context.surface_lock),
            worker_error,
            owner_error,
            device_lost,
        }
    }

    pub fn checked<T>(
        &self,
        stage: &str,
        operation: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        self.check_device()?;
        let result = capture_device_errors(&self.device, operation);
        self.check_device()?;
        result.map_err(|error| format!("wgpu {stage}: {error}"))?
            .map_err(|error| format!("{stage}: {error}"))
    }

    pub fn wait(&self, submission_index: Option<wgpu::SubmissionIndex>) -> Result<(), String> {
        self.checked("GPU completion", || {
            self.device
                .poll(wgpu::PollType::Wait {
                    submission_index,
                    timeout: Some(Duration::from_secs(15)),
                })
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
    }

    pub fn check_device(&self) -> Result<(), String> {
        match self.device_lost.lock().unwrap().as_ref() {
            Some(error) => Err(format!("device lost: {error}")),
            None => Ok(()),
        }
    }

    pub fn take_owner_error(&self) -> Option<String> {
        self.owner_error.lock().unwrap().take()
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum FrameStep {
    Advance(usize),
    Simulation { count: usize, fps: f32, direction: i32 },
    Redraw,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct OutputRect {
    pub origin: (u32, u32),
    pub size: (u32, u32),
}

#[derive(Clone, Serialize)]
pub(crate) struct ChainInfo {
    pub history_frames: usize,
    pub feedback_passes: Vec<usize>,
    pub parameters: BTreeMap<String, ParameterSpec>,
    #[serde(skip)]
    parameter_order: Vec<String>,
    pub passes: usize,
    // CBV/SRV/UAV bindings emitted by the reflected passes and the host blit.
    // Mipmap draws, driver overhead and allocator fragmentation are extra.
    pub non_sampler_descriptors_per_frame_estimate: usize,
    pub reflection_ms: f64,
}

impl ChainInfo {
    fn is_temporal(&self) -> bool {
        self.history_frames != 0 || !self.feedback_passes.is_empty()
    }

    fn reflect(pack: &ShaderPresetPack) -> Result<Self, String> {
        let started = Instant::now();
        // The wgpu runtime keeps its binding metadata private. Use the same
        // reflector, including preset aliases and *Size semantics, for the PoC.
        let (passes, semantics) =
            WGSL::compile_preset_passes::<SpirvCompilation, Naga, FilterChainError>(
                pack.passes.iter().cloned(),
                pack.textures.iter().map(|texture| &texture.meta),
            )
            .map_err(|error| error.to_string())?;
        let mut info = Self {
            history_frames: 0,
            feedback_passes: Vec::new(),
            parameters: BTreeMap::new(),
            parameter_order: Vec::new(),
            passes: passes.len(),
            non_sampler_descriptors_per_frame_estimate: 1,
            reflection_ms: 0.0,
        };
        let mut last_pass_bindings = 0;
        for (index, (_, mut pass)) in passes.into_iter().enumerate() {
            let reflected = pass.reflect(index, &semantics).map_err(|error| error.to_string())?;
            let meta = &reflected.meta;
            for binding in meta.texture_meta.keys().chain(meta.texture_size_meta.keys()) {
                match binding.semantics {
                    TextureSemantics::OriginalHistory => {
                        info.history_frames = info.history_frames.max(binding.index);
                    }
                    TextureSemantics::PassFeedback => info.feedback_passes.push(binding.index),
                    _ => {}
                }
            }
            last_pass_bindings = meta.texture_meta.len()
                + usize::from(reflected.ubo.is_some())
                + usize::from(reflected.push_constant.is_some());
            info.non_sampler_descriptors_per_frame_estimate += last_pass_bindings;
        }
        info.feedback_passes.sort_unstable();
        info.feedback_passes.dedup();
        if info.feedback_passes.contains(&(info.passes - 1)) {
            info.non_sampler_descriptors_per_frame_estimate += last_pass_bindings;
        }
        info.reflection_ms = started.elapsed().as_secs_f64() * 1000.0;
        Ok(info)
    }
}

pub(crate) struct SlangChain {
    preset: PreparedPreset,
    chain: FilterChain,
    output: Option<wgpu::Texture>,
    last_frame: Option<(usize, f32, i32)>,
    valid: bool,
}

#[derive(Clone)]
pub(crate) struct PreparedPreset {
    pack: Arc<ShaderPresetPack>,
    info: Arc<ChainInfo>,
}

impl SlangChain {
    pub fn load(gpu: &SlangDevice, path: &Path) -> Result<Self, String> {
        if !path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("slangp")) {
            return Err("expected a .slangp preset".into());
        }
        let preset = ShaderPreset::try_parse(
            path,
            ShaderFeatures::ORIGINAL_ASPECT_UNIFORMS | ShaderFeatures::FRAMETIME_UNIFORMS,
        )
        .map_err(|error| format!("parse preset: {error}"))?;
        let mut order = Vec::new();
        let mut visited = HashSet::new();
        for pass in &preset.passes {
            read_parameter_order(&pass.path, &mut visited, &mut order);
        }
        let pack = ShaderPresetPack::load_from_preset::<FilterChainError>(preset)
            .map_err(|error| format!("load preset resources: {error}"))?;
        if pack.passes.is_empty() || pack.pass_count <= 0 {
            return Err("preset has no shader passes".to_owned());
        }
        let mut info = ChainInfo::reflect(&pack).map_err(|error| format!("reflect: {error}"))?;
        let chain = Self::build(gpu, &pack)?;
        for pass in &pack.passes {
            for spec in pass.data.parameters.values() {
                if let Some(preset_default) = chain.parameters().parameter_value(&spec.id) {
                    info.parameters.insert(spec.id.to_string(), ParameterSpec {
                        name: spec.id.to_string(),
                        description: spec.description.clone(),
                        minimum: spec.minimum,
                        maximum: spec.maximum,
                        step: spec.step,
                        preset_default,
                    });
                }
            }
        }
        let mut seen = HashSet::new();
        info.parameter_order = order.into_iter()
            .chain(info.parameters.keys().cloned())
            .filter(|name| info.parameters.contains_key(name) && seen.insert(name.clone()))
            .collect();
        Ok(Self::new(
            PreparedPreset { pack: Arc::new(pack), info: Arc::new(info) },
            chain,
        ))
    }

    fn new(preset: PreparedPreset, chain: FilterChain) -> Self {
        Self { preset, chain, output: None, last_frame: None, valid: true }
    }

    pub fn info(&self) -> &ChainInfo {
        &self.preset.info
    }

    pub fn prepared(&self) -> PreparedPreset {
        self.preset.clone()
    }

    pub fn is_temporal(&self) -> bool {
        self.info().is_temporal()
    }

    fn rebuild(gpu: &SlangDevice, preset: PreparedPreset) -> Result<Self, String> {
        let chain = Self::build(gpu, &preset.pack)?;
        Ok(Self::new(preset, chain))
    }

    fn build(gpu: &SlangDevice, pack: &ShaderPresetPack) -> Result<FilterChain, String> {
        let _ = gpu.worker_error.lock().unwrap().take();
        let result = gpu.checked("pipeline creation and LUT upload", || {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Slang load"),
            });
            let chain = FilterChain::load_from_pack_deferred(
                pack.clone(), &gpu.device, &gpu.queue, &mut encoder, None,
            )
            .map_err(|error| error.to_string())?;
            // Only submission competes with resizing. Compile and wait outside the lock.
            let commands = encoder.finish();
            let _guard = gpu.surface_lock.lock().expect("surface lock poisoned");
            Ok((chain, gpu.queue.submit([commands])))
        }).and_then(|(chain, submission)| {
            gpu.wait(Some(submission))?;
            Ok(chain)
        });
        let worker_error = gpu.worker_error.lock().unwrap().take();
        gpu.check_device()?;
        if let Some(error) = worker_error {
            return Err(format!("wgpu pipeline creation and LUT upload: {error}"));
        }
        result
    }

    pub fn parameter(&self, name: &str) -> Option<f32> {
        self.chain.parameters().parameter_value(name)
    }

    pub fn parameter_specs(&self) -> impl Iterator<Item = &ParameterSpec> {
        let info = self.info();
        info.parameter_order.iter().map(|name| &info.parameters[name])
    }

    pub fn parameter_values(&self) -> ParameterValues {
        self.chain.parameters().parameters().iter()
            .map(|(name, value)| (name.to_string(), *value))
            .collect()
    }

    pub fn apply_overrides(&self, values: &ParameterValues) {
        self.set_parameter_values(&valid_overrides(self.parameter_specs(), values));
    }

    pub fn set_parameter_values(&self, values: &ParameterValues) {
        if values.is_empty() {
            return;
        }
        self.chain.parameters().update_parameters(|parameters| {
            for (name, &value) in values {
                if let Some(current) = parameters.get_mut(name.as_str()) {
                    *current = value;
                }
            }
        });
    }

    pub fn set_parameter(&self, name: &str, value: f32) -> Result<(), String> {
        let spec = self.info().parameters.get(name)
            .ok_or_else(|| format!("unknown Slang parameter {name}"))?;
        if !spec.accepts(value) {
            return Err(format!("Slang parameter {name} out of range: {value}"));
        }
        self.chain.parameters().set_parameter_value(name, value);
        Ok(())
    }

    pub fn reset(&mut self, gpu: &SlangDevice) -> Result<(), String> {
        // Rebuild both ping-pong buffers and history together from the same
        // loaded preset. This also works on devices lacking CLEAR_TEXTURE.
        let replacement = Self::build(gpu, &self.preset.pack)?;
        for (name, value) in self.chain.parameters().parameters().iter() {
            replacement.parameters().set_parameter_value(name, *value);
        }
        self.chain = replacement;
        self.output = None;
        self.last_frame = None;
        self.valid = true;
        Ok(())
    }

    pub fn render(
        &mut self,
        blit: &LayerBlit,
        input: &wgpu::Texture,
        layer: &wgpu::Texture,
        rect: OutputRect,
        step: FrameStep,
    ) -> Result<wgpu::SubmissionIndex, String> {
        if !self.valid {
            return Err("Slang chain needs a reset after a failed frame".to_owned());
        }
        let frame = match step {
            FrameStep::Advance(count) => Some((count, 60.0, 1)),
            FrameStep::Simulation { count, fps, direction } => Some((count, fps, direction)),
            FrameStep::Redraw if self.is_temporal() => None,
            FrameStep::Redraw => Some(self.last_frame.unwrap_or((0, 60.0, 1))),
        };
        if frame.is_none() && self.output.is_none() {
            return Err("temporal Slang chain has no completed frame to redraw".to_owned());
        }
        rect.check(layer)?;
        let stage = match (&self.output, frame) {
            (None, _) => "first Slang frame",
            (Some(output), Some(_)) if (output.width(), output.height()) != rect.size => {
                "Slang frame after resize"
            }
            _ => "Slang frame",
        };
        let gpu = &blit.gpu;
        let result = gpu.checked(stage, || {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some(stage),
            });
            if let Some((count, fps, direction)) = frame {
                let texture = self.output.get_or_insert_with(|| output_texture(gpu, rect.size));
                if (texture.width(), texture.height()) != rect.size {
                    *texture = output_texture(gpu, rect.size);
                }
                let viewport = Viewport {
                    x: 0.0,
                    y: 0.0,
                    mvp: None,
                    size: Size::new(rect.size.0, rect.size.1),
                    output: WgpuOutputView::from(&*texture),
                };
                let options = FrameOptions {
                    frames_per_second: fps,
                    frametime_delta: (1_000_000.0 / fps.max(1.0)).round() as u32,
                    frame_direction: direction,
                    ..FrameOptions::default()
                };
                self.chain.frame(input, &viewport, &mut encoder, count, Some(&options))
                    .map_err(|error| error.to_string())?;
            }
            blit.encode(&mut encoder, self.output.as_ref().unwrap(), layer, rect);
            Ok(gpu.queue.submit([encoder.finish()]))
        });
        if result.is_err() {
            self.valid = false;
        } else if frame.is_some() {
            self.last_frame = frame;
        }
        result
    }
}

// librashader strips pragmas after preprocessing and exposes their metadata as
// a hash map. Read the declaration order separately, using reflected metadata
// as the authority for which names and ranges the runtime actually supports.
fn read_parameter_order(path: &Path, visited: &mut HashSet<PathBuf>, order: &mut Vec<String>) {
    if !visited.insert(path.canonicalize().unwrap_or_else(|_| path.to_owned())) {
        return;
    }
    let Ok(bytes) = std::fs::read(path) else { return };
    let source = String::from_utf8_lossy(&bytes);
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    for line in source.trim().lines() {
        if let Some(name) = line.strip_prefix("#pragma parameter ")
            .and_then(|rest| rest.split_whitespace().next())
        {
            order.push(name.into());
        } else if let Some(include) = line.strip_prefix("#include ")
            .map(|rest| rest.split("//").next().unwrap_or_default())
            .or_else(|| line.strip_prefix("#pragma include_optional"))
        {
            read_parameter_order(&parent.join(include.trim().trim_matches('"')), visited, order);
        }
    }
}

fn output_texture(gpu: &SlangDevice, size: (u32, u32)) -> wgpu::Texture {
    frame_texture(
        &gpu.device, "Slang zero-origin SDR output", size,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
    ).0
}

impl OutputRect {
    fn check(self, layer: &wgpu::Texture) -> Result<(), String> {
        let (x, y) = self.origin;
        let (width, height) = self.size;
        if width == 0 || height == 0 || x.saturating_add(width) > layer.width()
            || y.saturating_add(height) > layer.height()
        {
            return Err(format!("output rectangle {self:?} exceeds Slang layer"));
        }
        Ok(())
    }
}

pub(crate) struct LayerBlit {
    gpu: SlangDevice,
    pipeline: wgpu::RenderPipeline,
}

impl LayerBlit {
    pub fn new(gpu: &SlangDevice) -> Result<Self, String> {
        Self::for_format(gpu, &locate_shaders_dir()?, wgpu::TextureFormat::Rgba8Unorm)
    }

    pub fn for_format(
        gpu: &SlangDevice, shaders_dir: &Path, format: wgpu::TextureFormat,
    ) -> Result<Self, String> {
        let source = read_shader(shaders_dir, "slang_layer.wgsl")?;
        gpu.checked("Slang composition pipeline", || {
            let device = &gpu.device;
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Slang composition"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Slang opaque layer blit"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_main"),
                    targets: &[Some(format.into())],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview_mask: None,
                cache: None,
            });
            Ok(Self { gpu: gpu.clone(), pipeline })
        })
    }

    pub fn fallback(
        &self, input: &wgpu::Texture, layer: &wgpu::Texture, rect: OutputRect,
    ) -> Result<wgpu::SubmissionIndex, String> {
        rect.check(layer)?;
        self.gpu.checked("fallback blit", || {
            let mut encoder = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Slang probe fallback"),
            });
            self.encode(&mut encoder, input, layer, rect);
            Ok(self.gpu.queue.submit([encoder.finish()]))
        })
    }

    fn encode(
        &self, encoder: &mut wgpu::CommandEncoder, input: &wgpu::Texture,
        layer: &wgpu::Texture, rect: OutputRect,
    ) {
        let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
        let target = layer.create_view(&wgpu::TextureViewDescriptor::default());
        let group = self.gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Slang composition source"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&input_view),
            }],
        });
        let mut render = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Slang opaque SDR games layer"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        let (x, y) = rect.origin;
        let (width, height) = rect.size;
        render.set_viewport(x as f32, y as f32, width as f32, height as f32, 0.0, 1.0);
        render.set_scissor_rect(x, y, width, height);
        render.set_pipeline(&self.pipeline);
        render.set_bind_group(0, &group, &[]);
        render.draw(0..3, 0..1);
    }
}

pub(crate) struct SlangLoader(mpsc::Sender<LoadJob>);

struct LoadJob {
    path: PathBuf,
    prepared: Option<PreparedPreset>,
    cancelled: Arc<AtomicBool>,
    result: mpsc::Sender<Result<SlangChain, String>>,
}

pub(crate) struct LoadTicket {
    cancelled: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<SlangChain, String>>,
}

impl Drop for LoadTicket {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl LoadTicket {
    pub fn poll(&self) -> Option<Result<SlangChain, String>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("Slang loader stopped".into())),
        }
    }
}

impl SlangLoader {
    pub fn start(gpu: SlangDevice) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<LoadJob>();
        std::thread::Builder::new().name("slang-loader".into()).spawn(move || {
            while let Ok(job) = rx.recv() {
                if job.cancelled.load(Ordering::Relaxed) {
                    continue;
                }
                let result = match job.prepared {
                    Some(preset) => SlangChain::rebuild(&gpu, preset),
                    None => SlangChain::load(&gpu, &job.path),
                };
                if !job.cancelled.load(Ordering::Relaxed) {
                    let _ = job.result.send(result);
                }
            }
        }).map_err(|error| format!("Start Slang loader: {error}"))?;
        Ok(Self(tx))
    }

    pub fn request(&self, path: PathBuf, prepared: Option<PreparedPreset>) -> Result<LoadTicket, String> {
        let (result, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.0.send(LoadJob { path, prepared, cancelled: Arc::clone(&cancelled), result })
            .map_err(|_| "Slang loader stopped".to_owned())?;
        Ok(LoadTicket { cancelled, result: rx })
    }
}
