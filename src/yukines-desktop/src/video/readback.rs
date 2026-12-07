use crate::output::avi_recorder::{
    AviVolumeMeta, CompanionWavContinuity, SplitAviRecorder,
};
use crate::video::shader_lib::{
    compile_wgsl_validated, load_display_shader_with_fallback, locate_shaders_dir, read_shader,
};
use crate::video::wgpu_renderer::{
    block_on, capture_device_errors, configure_instance_desc, device_limits_for,
    device_memory_hints, frame_texture,
};
use crate::video::xbrz_cpu::{XbrzClassifier, XbrzClassifyStats};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use yukines_desktop::video_frame::NES_SIZE;
use yukines_native_ui::{pause_bits, PauseWakeHandle};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterMode {
    None,
    Scale2x,
    Hq2x,
    Xbrz,
}

impl FilterMode {
    fn for_source(self, size: (u32, u32)) -> Self {
        if self == Self::Xbrz && size != NES_SIZE {
            Self::Scale2x
        } else {
            self
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DisplayParams {
    pub source_rect: [f32; 4],
    pub viewport_origin: [f32; 2],
    pub output_size: [f32; 2],
    pub rotation: u32,
    pub flip_horizontal: u32,
    pub smooth_sampling: u32,
    pub opacity: f32,
}

impl Default for DisplayParams {
    fn default() -> Self {
        Self {
            source_rect: [0.0, 0.0, 1.0, 1.0],
            viewport_origin: [0.0, 0.0],
            output_size: [256.0, 240.0],
            rotation: 0,
            flip_horizontal: 0,
            smooth_sampling: 0,
            opacity: 1.0,
        }
    }
}

impl DisplayParams {
    pub fn to_le_bytes(self) -> [u8; 48] {
        let mut b = [0u8; 48];
        b[0..4].copy_from_slice(&self.source_rect[0].to_le_bytes());
        b[4..8].copy_from_slice(&self.source_rect[1].to_le_bytes());
        b[8..12].copy_from_slice(&self.source_rect[2].to_le_bytes());
        b[12..16].copy_from_slice(&self.source_rect[3].to_le_bytes());
        b[16..20].copy_from_slice(&self.viewport_origin[0].to_le_bytes());
        b[20..24].copy_from_slice(&self.viewport_origin[1].to_le_bytes());
        b[24..28].copy_from_slice(&self.output_size[0].to_le_bytes());
        b[28..32].copy_from_slice(&self.output_size[1].to_le_bytes());
        b[32..36].copy_from_slice(&self.rotation.to_le_bytes());
        b[36..40].copy_from_slice(&self.flip_horizontal.to_le_bytes());
        b[40..44].copy_from_slice(&self.smooth_sampling.to_le_bytes());
        b[44..48].copy_from_slice(&self.opacity.to_le_bytes());
        b
    }
}

#[derive(Debug, Clone)]
pub struct WrittenSummary {
    pub last_seq: u64,
    pub total_frames: u64,
    pub bad_seq_errors: Vec<String>,
    pub bad_pixel_errors: Vec<String>,
    pub volumes: Vec<AviVolumeMeta>,
    pub aborted_first_unwritten_seq: Option<u64>,
    pub failure_reason: Option<String>,
}

enum DiskMsg {
    Frame {
        frame_seq: u64,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Finish {
        expected_last_seq: u64,
        reply: Sender<Result<WrittenSummary, String>>,
    },
}

#[derive(Clone)]
pub struct AviStreamConfig {
    pub base_path: PathBuf,
    pub filter: FilterMode,
    pub factor: u32,
    pub source_size: (u32, u32),
    pub fps: u32,
    pub max_volume_bytes: u64,
    pub wav_continuity: CompanionWavContinuity,
    pub pause_wake: PauseWakeHandle,
    pub simulated_disk_fail_at_seq: Option<u64>,
}

struct ReadbackSlot {
    buffer: wgpu::Buffer,
    in_flight: bool,
    mapped_ready: Arc<Mutex<Option<Result<(), wgpu::BufferAsyncError>>>>,
    frame_seq: u64,
    width: u32,
    height: u32,
}

fn staging_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("AVI readback staging"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    })
}

#[inline]
fn padded_row_bytes(w: u32) -> u32 {
    let raw = w * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    (raw + (align - 1)) & !(align - 1)
}

/// Shared offscreen GPU engine (filters from external WGSL + `DisplayAbiV1` render-to-RGBA).
pub struct OffscreenGpu(FrameGpu);

impl std::ops::Deref for OffscreenGpu {
    type Target = FrameGpu;
    fn deref(&self) -> &FrameGpu { &self.0 }
}

impl std::ops::DerefMut for OffscreenGpu {
    fn deref_mut(&mut self) -> &mut FrameGpu { &mut self.0 }
}

struct FilterPassGpu {
    pipe: wgpu::RenderPipeline,
    bg: wgpu::BindGroup,
}

fn filter_source_bind(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    source: &wgpu::TextureView,
    commands: Option<&wgpu::TextureView>,
) -> wgpu::BindGroup {
    let source = wgpu::BindGroupEntry {
        binding: 0,
        resource: wgpu::BindingResource::TextureView(source),
    };
    let layout = pipeline.get_bind_group_layout(0);
    let command_entry;
    let entries = if let Some(commands) = commands {
        command_entry = [
            source,
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(commands),
            },
        ];
        &command_entry[..]
    } else {
        std::slice::from_ref(&source)
    };
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("filter source"),
        layout: &layout,
        entries,
    })
}

pub struct FrameGpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub shaders_dir: PathBuf,
    src_tex: wgpu::Texture,
    src_view: wgpu::TextureView,
    source_size: (u32, u32),
    xbrz_cmd: Option<(wgpu::Texture, wgpu::TextureView)>,
    target_2x: Option<(wgpu::Texture, wgpu::TextureView)>,
    bgl_single_tex: Option<wgpu::BindGroupLayout>,
    scale2x: Option<FilterPassGpu>,
    hq2x: Option<FilterPassGpu>,
    xbrz: Option<FilterPassGpu>,
    display_bgl: wgpu::BindGroupLayout,
    pub(super) display_pl: wgpu::PipelineLayout,
    linear_sampler: wgpu::Sampler,
    nearest_sampler: wgpu::Sampler,
    pub xbrz_classifier: XbrzClassifier,
}

impl OffscreenGpu {
    pub fn new() -> Result<Self, String> {
        let desc = configure_instance_desc(false)?;
        let instance = wgpu::Instance::new(desc);
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("offscreen request_adapter failed: {e:?}"))?;

        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("yukines_offscreen_device"),
            required_features: wgpu::Features::empty(),
            required_limits: device_limits_for(&adapter),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: device_memory_hints(),
            trace: wgpu::Trace::Off,
        }))
        .map_err(|e| format!("offscreen request_device failed: {e:?}"))?;

        FrameGpu::on_device(device, queue).map(Self)
    }
}

impl FrameGpu {
    pub fn on_device(device: wgpu::Device, queue: wgpu::Queue) -> Result<Self, String> {
        let shaders_dir = locate_shaders_dir()?;

        let (src_tex, src_view) = Self::source_texture(&device, NES_SIZE);

        let display_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("m1_display_abi_v1_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let display_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("m1_display_abi_v1_pl"),
            bind_group_layouts: &[Some(&display_bgl)],
            immediate_size: 0,
        });

        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("m1_linear_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let nearest_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("m1_nearest_sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        Ok(Self {
            device,
            queue,
            shaders_dir,
            src_tex,
            src_view,
            source_size: NES_SIZE,
            xbrz_cmd: None,
            target_2x: None,
            bgl_single_tex: None,
            scale2x: None,
            hq2x: None,
            xbrz: None,
            display_bgl,
            display_pl,
            linear_sampler,
            nearest_sampler,
            xbrz_classifier: XbrzClassifier::new(),
        })
    }

    fn mk_filter_pipe(
        device: &wgpu::Device,
        label: &str,
        bgl: &wgpu::BindGroupLayout,
        module: &wgpu::ShaderModule,
    ) -> wgpu::RenderPipeline {
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[Some(bgl)],
            immediate_size: 0,
        });
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    }

    fn ensure_xbrz_cmd(&mut self) -> &(wgpu::Texture, wgpu::TextureView) {
        self.xbrz_cmd.get_or_insert_with(|| {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("m1_xbrz_cmds_r16uint"),
                size: wgpu::Extent3d {
                    width: 256,
                    height: 240,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R16Uint,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            (tex, view)
        })
    }

    fn source_texture(
        device: &wgpu::Device,
        size: (u32, u32),
    ) -> (wgpu::Texture, wgpu::TextureView) {
        frame_texture(
            device,
            "frame source",
            size,
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
        )
    }

    fn resize_source(&mut self, size: (u32, u32)) {
        if self.source_size == size {
            return;
        }
        self.source_size = size;
        (self.src_tex, self.src_view) = Self::source_texture(&self.device, size);
        self.target_2x = None;
        for (filter, commands) in [
            (&mut self.scale2x, None),
            (&mut self.hq2x, None),
            (&mut self.xbrz, self.xbrz_cmd.as_ref().map(|(_, view)| view)),
        ] {
            if let Some(filter) = filter {
                filter.bg =
                    filter_source_bind(&self.device, &filter.pipe, &self.src_view, commands);
            }
        }
    }

    fn ensure_target_2x(&mut self) {
        self.target_2x.get_or_insert_with(|| {
            frame_texture(
                &self.device,
                "2x filtered frame",
                (self.source_size.0 * 2, self.source_size.1 * 2),
                wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::TEXTURE_BINDING,
            )
        });
    }

    fn ensure_bgl_single_tex(&mut self) {
        if self.bgl_single_tex.is_none() {
            self.bgl_single_tex = Some(self.device.create_bind_group_layout(
                &wgpu::BindGroupLayoutDescriptor {
                    label: Some("m1_filter_single_tex_bgl"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    }],
                },
            ));
        }
    }

    fn ensure_filter_pass(&mut self, effective: FilterMode) -> Result<(), String> {
        match effective {
            FilterMode::None | FilterMode::Scale2x => {
                if self.scale2x.is_some() {
                    return Ok(());
                }
                self.ensure_bgl_single_tex();
                let bgl = self.bgl_single_tex.as_ref().expect("bgl");
                let wgsl = read_shader(&self.shaders_dir, "scale2x.wgsl")?;
                let module = compile_wgsl_validated(&self.device, "scale2x.wgsl", &wgsl)?;
                let pipe = Self::mk_filter_pipe(&self.device, "scale2x_pipe", bgl, &module);
                let bg = filter_source_bind(&self.device, &pipe, &self.src_view, None);
                self.scale2x = Some(FilterPassGpu { pipe, bg });
            }
            FilterMode::Hq2x => {
                if self.hq2x.is_some() {
                    return Ok(());
                }
                self.ensure_bgl_single_tex();
                let bgl = self.bgl_single_tex.as_ref().expect("bgl");
                let wgsl = read_shader(&self.shaders_dir, "hq2x.wgsl")?;
                let module = compile_wgsl_validated(&self.device, "hq2x.wgsl", &wgsl)?;
                let pipe = Self::mk_filter_pipe(&self.device, "hq2x_pipe", bgl, &module);
                let bg = filter_source_bind(&self.device, &pipe, &self.src_view, None);
                self.hq2x = Some(FilterPassGpu { pipe, bg });
            }
            FilterMode::Xbrz => {
                if self.xbrz.is_some() {
                    return Ok(());
                }
                self.ensure_xbrz_cmd();
                let bgl_xbrz = self.device.create_bind_group_layout(
                    &wgpu::BindGroupLayoutDescriptor {
                        label: Some("m1_filter_xbrz_bgl"),
                        entries: &[
                            wgpu::BindGroupLayoutEntry {
                                binding: 0,
                                visibility: wgpu::ShaderStages::FRAGMENT,
                                ty: wgpu::BindingType::Texture {
                                    sample_type: wgpu::TextureSampleType::Float {
                                        filterable: false,
                                    },
                                    view_dimension: wgpu::TextureViewDimension::D2,
                                    multisampled: false,
                                },
                                count: None,
                            },
                            wgpu::BindGroupLayoutEntry {
                                binding: 1,
                                visibility: wgpu::ShaderStages::FRAGMENT,
                                ty: wgpu::BindingType::Texture {
                                    sample_type: wgpu::TextureSampleType::Uint,
                                    view_dimension: wgpu::TextureViewDimension::D2,
                                    multisampled: false,
                                },
                                count: None,
                            },
                        ],
                    },
                );
                let wgsl = read_shader(&self.shaders_dir, "xbrz.wgsl")?;
                let module = compile_wgsl_validated(&self.device, "xbrz.wgsl", &wgsl)?;
                let pipe = Self::mk_filter_pipe(&self.device, "xbrz_pipe", &bgl_xbrz, &module);
                let (_, cmd_view) = self.xbrz_cmd.as_ref().expect("xbrz_cmd");
                let bg = filter_source_bind(&self.device, &pipe, &self.src_view, Some(cmd_view));
                self.xbrz = Some(FilterPassGpu { pipe, bg });
            }
        }
        Ok(())
    }

    pub(super) fn create_display_pipeline_checked(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        module: &wgpu::ShaderModule,
        format: wgpu::TextureFormat,
        name: &str,
    ) -> Result<wgpu::RenderPipeline, String> {
        capture_device_errors(device, || {
            Self::create_display_pipeline_from_module(device, layout, module, format)
        })
        .map_err(|error| format!("WGSL display ABI for {name}: {error}"))
    }

    pub(super) fn create_display_pipeline_from_module(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        module: &wgpu::ShaderModule,
        format: wgpu::TextureFormat,
    ) -> wgpu::RenderPipeline {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("m1_display_pipe"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    }

    pub(super) fn upload_source_and_optional_xbrz(
        &mut self,
        rgba: &[u8],
        size: (u32, u32),
        mode: FilterMode,
    ) -> Result<Option<XbrzClassifyStats>, String> {
        let (width, height) = size;
        let limit = self.device.limits().max_texture_dimension_2d;
        if width == 0
            || height == 0
            || width > limit
            || height > limit
            || rgba.len() as u64 != u64::from(width) * u64::from(height) * 4
        {
            return Err(format!(
                "Invalid RGBA source frame {width}x{height} ({} bytes)",
                rgba.len()
            ));
        }
        self.resize_source(size);
        let mut xbrz_stats = None;
        if mode.for_source(size) == FilterMode::Xbrz {
            let mut cmds = Vec::with_capacity(256 * 240);
            let st = self
                .xbrz_classifier
                .classify_rgba(rgba, NES_SIZE.0, NES_SIZE.1, &mut cmds)?;
            xbrz_stats = Some(st);
            let mut cmd_bytes = Vec::with_capacity(cmds.len() * 2);
            for c in cmds {
                cmd_bytes.extend_from_slice(&c.to_le_bytes());
            }
            self.ensure_xbrz_cmd();
            let (cmd_tex, _) = self.xbrz_cmd.as_ref().expect("xbrz_cmd");
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: cmd_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &cmd_bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256 * 2),
                    rows_per_image: Some(240),
                },
                wgpu::Extent3d {
                    width: 256,
                    height: 240,
                    depth_or_array_layers: 1,
                },
            );
        }

        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.src_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        Ok(xbrz_stats)
    }

    pub(super) fn encode_filter_pass(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        mode: FilterMode,
        factor: u32,
    ) -> Result<(&wgpu::Texture, u32, u32), String> {
        let (width, height) = self.source_size;
        if factor <= 1 {
            Ok((&self.src_tex, width, height))
        } else {
            let limit = self.device.limits().max_texture_dimension_2d;
            if width * 2 > limit || height * 2 > limit {
                return Err(format!(
                    "2x filtered frame exceeds the device texture limit: {width}x{height}"
                ));
            }
            let effective = match mode.for_source(self.source_size) {
                FilterMode::None => FilterMode::Scale2x,
                other => other,
            };
            self.ensure_target_2x();
            self.ensure_filter_pass(effective)?;
            let (target_2x_tex, target_2x_view) = self.target_2x.as_ref().expect("target_2x");
            let filter_gpu = match effective {
                FilterMode::None | FilterMode::Scale2x => self.scale2x.as_ref().expect("scale2x"),
                FilterMode::Hq2x => self.hq2x.as_ref().expect("hq2x"),
                FilterMode::Xbrz => self.xbrz.as_ref().expect("xbrz"),
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("m1_pass_2x"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_2x_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&filter_gpu.pipe);
            pass.set_bind_group(0, &filter_gpu.bg, &[]);
            pass.draw(0..3, 0..1);
            Ok((target_2x_tex, width * 2, height * 2))
        }
    }

    fn readback_texture_rgba(&self, tex: &wgpu::Texture, w: u32, h: u32) -> Result<Vec<u8>, String> {
        let stride = padded_row_bytes(w);
        let byte_size = u64::from(stride) * u64::from(h);
        let max_buf = self.device.limits().max_buffer_size;
        if byte_size > max_buf {
            return Err(format!(
                "Readback target {w}x{h} ({byte_size} bytes) exceeds GPU max_buffer_size ({max_buf} bytes)"
            ));
        }
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("m1_sync_readback"),
            size: byte_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("m1_sync_copy"),
            });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(enc.finish()));
        let ready = Arc::new(Mutex::new(None));
        let ready_c = Arc::clone(&ready);
        buf.slice(..).map_async(wgpu::MapMode::Read, move |res| {
            if let Ok(mut g) = ready_c.lock() {
                *g = Some(res);
            }
        });
        let _ = self.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        let map_res = ready
            .lock()
            .ok()
            .and_then(|mut g| g.take())
            .ok_or_else(|| "sync readback missing callback".to_string())?;
        map_res.map_err(|e| format!("sync map_async error: {e:?}"))?;

        let view = buf
            .slice(..)
            .get_mapped_range()
            .map_err(|e| format!("sync get_mapped_range: {e:?}"))?;
        let row_bytes = (w * 4) as usize;
        let mut out = Vec::with_capacity(row_bytes * (h as usize));
        for y in 0..h as usize {
            let start = y * (stride as usize);
            out.extend_from_slice(&view[start..start + row_bytes]);
        }
        drop(view);
        buf.unmap();
        Ok(out)
    }

    pub fn apply_filter_once(
        &mut self,
        rgba_256x240: &[u8],
        mode: FilterMode,
    ) -> Result<(Vec<u8>, Option<XbrzClassifyStats>), String> {
        let stats = self.upload_source_and_optional_xbrz(rgba_256x240, NES_SIZE, mode)?;
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("m1_filter_once"),
            });
        let (tex, w, h) = self.encode_filter_pass(&mut enc, mode, 2)?;
        let tex_clone = tex.clone();
        self.queue.submit(Some(enc.finish()));
        let rgba = self.readback_texture_rgba(&tex_clone, w, h)?;
        Ok((rgba, stats))
    }

    /// Renders `src_rgba` (`src_w`×`src_h`, or filtered 2× first via `pre_filter`) through
    /// external `shader_name` (`DisplayAbiV1`) into `dst_w`×`dst_h` RGBA8.
    #[allow(clippy::too_many_arguments)]
    pub fn render_display_once(
        &mut self,
        src_rgba: &[u8],
        src_w: u32,
        src_h: u32,
        pre_filter: Option<FilterMode>,
        dst_w: u32,
        dst_h: u32,
        shader_name: &str,
        params: DisplayParams,
    ) -> Result<(Vec<u8>, bool, Option<String>), String> {
        let (module, mut used_fallback, mut fallback_err) =
            load_display_shader_with_fallback(&self.shaders_dir, &self.device, shader_name)?;
        let pipe = match Self::create_display_pipeline_checked(
            &self.device,
            &self.display_pl,
            &module,
            wgpu::TextureFormat::Rgba8Unorm,
            shader_name,
        ) {
            Ok(pipe) => pipe,
            Err(error) => {
                if shader_name == "display.wgsl" {
                    return Err(error);
                }
                let (fb_mod, _, _) = load_display_shader_with_fallback(
                    &self.shaders_dir,
                    &self.device,
                    "display.wgsl",
                )?;
                let fb_pipe = Self::create_display_pipeline_checked(
                    &self.device,
                    &self.display_pl,
                    &fb_mod,
                    wgpu::TextureFormat::Rgba8Unorm,
                    "display.wgsl",
                )?;
                used_fallback = true;
                fallback_err = Some(error);
                fb_pipe
            }
        };

        let src_tex_owned;
        let bound_view: wgpu::TextureView = if let Some(filter) = pre_filter {
            if filter != FilterMode::None {
                self.upload_source_and_optional_xbrz(src_rgba, (src_w, src_h), filter)?;
                let mut fenc =
                    self.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("m1_display_prefilter"),
                        });
                self.encode_filter_pass(&mut fenc, filter, 2)?;
                self.queue.submit(Some(fenc.finish()));
                self.filtered_view()
            } else {
                src_tex_owned = self.upload_custom_rgba_tex(src_rgba, src_w, src_h);
                src_tex_owned.create_view(&wgpu::TextureViewDescriptor::default())
            }
        } else {
            src_tex_owned = self.upload_custom_rgba_tex(src_rgba, src_w, src_h);
            src_tex_owned.create_view(&wgpu::TextureViewDescriptor::default())
        };

        let uni = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("m1_disp_uni"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&uni, 0, &params.to_le_bytes());

        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("m1_disp_bg"),
            layout: &self.display_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&bound_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.linear_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.nearest_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uni.as_entire_binding(),
                },
            ],
        });

        let out_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("m1_disp_target"),
            size: wgpu::Extent3d {
                width: dst_w.max(1),
                height: dst_h.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("m1_disp_pass_enc"),
            });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("m1_disp_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            pass.set_viewport(0.0, 0.0, dst_w as f32, dst_h as f32, 0.0, 1.0);
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit(Some(enc.finish()));
        let rgba = self.readback_texture_rgba(&out_tex, dst_w.max(1), dst_h.max(1))?;
        Ok((rgba, used_fallback, fallback_err))
    }

    fn upload_custom_rgba_tex(&self, rgba: &[u8], w: u32, h: u32) -> wgpu::Texture {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("m1_custom_src"),
            size: wgpu::Extent3d {
                width: w.max(1),
                height: h.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        tex
    }
}

/// Long-lived offscreen GPU recorder + async staging pool + independent disk writer thread.
/// Completely decoupled from Swapchain presentation and unaffected by window mode switches.
pub struct OffscreenRecorder {
    gpu: OffscreenGpu,
    filter: FilterMode,
    factor: u32,
    slots: Vec<ReadbackSlot>,
    pending_order: VecDeque<usize>,
    disk_tx: Option<SyncSender<DiskMsg>>,
    pending_disk: Option<DiskMsg>,
    disk_thread: Option<JoinHandle<()>>,
    submitted_count: u64,
    completed_count: u64,
    async_failure: Arc<Mutex<Option<(u64, String)>>>,
    pause_wake: Option<PauseWakeHandle>,
    simulated_device_lost_at_seq: Option<u64>,
}

impl OffscreenRecorder {
    /// M0-compatible in-memory sequence/marker verification recorder.
    pub fn new() -> Result<Self, String> {
        Self::new_inner(FilterMode::Scale2x, 2, None, None, true, std::time::Duration::ZERO)
    }

    /// M1 Split-AVI offscreen recorder with external WGSL filter selection (`1×` / `2×`)
    /// and failure-triggered immediate producer cancellation.
    pub fn new_avi(
        cfg: AviStreamConfig,
        simulated_device_lost_at_seq: Option<u64>,
    ) -> Result<Self, String> {
        Self::start_avi(cfg, simulated_device_lost_at_seq, true, std::time::Duration::ZERO)
    }

    pub fn new_session_avi(cfg: AviStreamConfig, disk_delay: std::time::Duration) -> Result<Self, String> {
        Self::start_avi(cfg, None, false, disk_delay)
    }

    fn start_avi(cfg: AviStreamConfig, simulated_device_lost_at_seq: Option<u64>, check_markers: bool, disk_delay: std::time::Duration) -> Result<Self, String> {
        let factor = if cfg.factor <= 1 { 1 } else { 2 };
        let filter = cfg.filter;
        let pw = cfg.pause_wake.clone();
        Self::new_inner(filter, factor, Some(cfg), simulated_device_lost_at_seq, check_markers, disk_delay).map(|mut r| {
            r.pause_wake = Some(pw);
            r
        })
    }

    fn new_inner(
        filter: FilterMode,
        factor: u32,
        avi_cfg: Option<AviStreamConfig>,
        simulated_device_lost_at_seq: Option<u64>,
        check_markers: bool,
        disk_delay: std::time::Duration,
    ) -> Result<Self, String> {
        let gpu = OffscreenGpu::new()?;
        let (width, height) = avi_cfg.as_ref().map_or(NES_SIZE, |cfg| cfg.source_size);
        let base_size = u64::from(padded_row_bytes(width * factor)) * u64::from(height * factor);
        let slots = (0..4)
            .map(|_| ReadbackSlot {
                buffer: staging_buffer(&gpu.device, base_size),
                in_flight: false,
                mapped_ready: Arc::new(Mutex::new(None)),
                frame_seq: 0,
                width: 0,
                height: 0,
            })
            .collect();

        let async_failure = Arc::new(Mutex::new(None));
        let fail_c = Arc::clone(&async_failure);
        let (disk_tx, disk_rx) = mpsc::sync_channel(8);
        let (ready_tx, ready_rx) = mpsc::sync_channel(0);
        let pause_wake_opt = avi_cfg.as_ref().map(|c| c.pause_wake.clone());
        let disk_thread = std::thread::Builder::new()
            .name("yukines-disk-writer".to_string())
            .spawn(move || {
                run_disk_writer(disk_rx, avi_cfg, fail_c, check_markers, disk_delay, ready_tx)
            })
            .map_err(|e| format!("spawn disk writer failed: {e}"))?;
        // Complete file creation and header writes before the caller starts producing frames.
        if let Err(error) = ready_rx
            .recv()
            .map_err(|_| "AVI writer stopped during startup".to_owned())
            .and_then(|result| result)
        {
            let _ = disk_thread.join();
            return Err(error);
        }

        Ok(Self {
            gpu,
            filter,
            factor,
            slots,
            pending_order: VecDeque::new(),
            disk_tx: Some(disk_tx),
            pending_disk: None,
            disk_thread: Some(disk_thread),
            submitted_count: 0,
            completed_count: 0,
            async_failure,
            pause_wake: pause_wake_opt,
            simulated_device_lost_at_seq,
        })
    }

    pub fn has_free_slot(&self) -> bool {
        self.pending_disk.is_none() && self.slots.iter().any(|s| !s.in_flight)
    }

    pub fn in_flight_count(&self) -> usize {
        self.pending_order.len()
    }

    pub fn completed_count(&self) -> u64 {
        self.completed_count
    }

    pub fn check_failure(&self) -> Option<(u64, String)> {
        self.async_failure.lock().ok().and_then(|g| g.clone())
    }

    fn trigger_abort(&self, first_unwritten_seq: u64, reason: String) {
        if let Ok(mut g) = self.async_failure.lock() {
            if g.is_none() {
                *g = Some((first_unwritten_seq, reason));
            }
        }
        if let Some(pw) = self.pause_wake.as_ref() {
            pw.set_bits(pause_bits::CANCEL_RECORD_WAIT);
        }
    }

    pub fn submit_frame(&mut self, frame_seq: u64, rgba: &[u8]) -> Result<bool, String> {
        self.submit_native_frame(frame_seq, NES_SIZE, rgba)
    }

    pub fn submit_native_frame(
        &mut self,
        frame_seq: u64,
        size: (u32, u32),
        rgba: &[u8],
    ) -> Result<bool, String> {
        if let Some((seq, msg)) = self.check_failure() {
            return Err(format!("Recording aborted at first_unwritten_seq={seq}: {msg}"));
        }
        if self.simulated_device_lost_at_seq == Some(frame_seq) {
            let reason = "Simulated GPU DeviceLost during offscreen readback".to_string();
            self.trigger_abort(frame_seq, reason.clone());
            return Err(format!("Recording aborted at first_unwritten_seq={frame_seq}: {reason}"));
        }

        if self.pending_disk.is_some() {
            return Ok(false);
        }
        let Some(slot_idx) = self.slots.iter().position(|s| !s.in_flight) else {
            return Ok(false);
        };

        let upload_mode = if self.factor <= 1 {
            FilterMode::None
        } else if self.filter == FilterMode::None {
            FilterMode::Scale2x
        } else {
            self.filter
        };
        let _ = self
            .gpu
            .upload_source_and_optional_xbrz(rgba, size, upload_mode)?;

        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("m1_rec_encoder"),
            });
        let (tex, w, h) = self
            .gpu
            .encode_filter_pass(&mut encoder, self.filter, self.factor)?;
        let tex_copy = tex.clone();

        let slot = &mut self.slots[slot_idx];
        let stride = padded_row_bytes(w);
        let size = u64::from(stride) * u64::from(h);
        if slot.buffer.size() < size {
            slot.buffer = staging_buffer(&self.gpu.device, size);
        }
        slot.width = w;
        slot.height = h;
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &tex_copy,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &slot.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.gpu.queue.submit(Some(encoder.finish()));

        if let Ok(mut guard) = slot.mapped_ready.lock() {
            *guard = None;
        }
        slot.in_flight = true;
        slot.frame_seq = frame_seq;
        let ready_flag = Arc::clone(&slot.mapped_ready);
        slot.buffer
            .slice(..size)
            .map_async(wgpu::MapMode::Read, move |res| {
                if let Ok(mut guard) = ready_flag.lock() {
                    *guard = Some(res);
                }
            });
        self.pending_order.push_back(slot_idx);
        self.submitted_count += 1;
        Ok(true)
    }

    pub fn poll_completions(&mut self, wait: bool) -> Result<usize, String> {
        if let Some(msg) = self.pending_disk.take() {
            self.send_disk(msg, wait)?;
            if self.pending_disk.is_some() { return Ok(0); }
        }
        let poll_mode = if wait {
            wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            }
        } else {
            wgpu::PollType::Poll
        };
        let _ = self
            .gpu
            .device
            .poll(poll_mode)
            .map_err(|e| format!("offscreen device poll failed: {e:?}"))?;

        let mut drained = 0usize;
        while let Some(&front_idx) = self.pending_order.front() {
            let status = self.slots[front_idx]
                .mapped_ready
                .lock()
                .ok()
                .and_then(|mut g| g.take());
            let Some(res) = status else {
                break;
            };
            self.pending_order.pop_front();
            let slot = &mut self.slots[front_idx];
            if let Err(e) = res {
                let seq = slot.frame_seq;
                slot.in_flight = false;
                let msg = format!("staging map_async failed: {e:?}");
                self.trigger_abort(seq, msg.clone());
                return Err(msg);
            }

            let message = {
                let (width, height) = (slot.width, slot.height);
                let stride = padded_row_bytes(width) as usize;
                let view = slot
                    .buffer
                    .slice(..(stride * height as usize) as u64)
                    .get_mapped_range()
                    .map_err(|e| format!("get_mapped_range failed: {e:?}"))?;
                let mut unpadded = Vec::with_capacity((width * height * 4) as usize);
                let row_bytes = (width * 4) as usize;
                for y in 0..height as usize {
                    let start = y * stride;
                    unpadded.extend_from_slice(&view[start..start + row_bytes]);
                }
                DiskMsg::Frame {
                    frame_seq: slot.frame_seq,
                    width,
                    height,
                    rgba: unpadded,
                }
            };
            slot.buffer.unmap();
            slot.in_flight = false;
            self.completed_count += 1;
            drained += 1;
            self.send_disk(message, wait)?;
            if self.pending_disk.is_some() { break; }
        }
        Ok(drained)
    }

    fn send_disk(&mut self, message: DiskMsg, wait: bool) -> Result<(), String> {
        let tx = self.disk_tx.as_ref().ok_or("Disk writer closed")?;
        if wait {
            return tx.send(message).map_err(|_| "Disk writer closed".into());
        }
        match tx.try_send(message) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(message)) => {
                self.pending_disk = Some(message);
                Ok(())
            }
            Err(TrySendError::Disconnected(_)) => Err("Disk writer closed".into()),
        }
    }

    pub fn drain_and_close(mut self, expected_last_seq: u64) -> Result<WrittenSummary, String> {
        while !self.pending_order.is_empty() || self.pending_disk.is_some() {
            self.poll_completions(true)?;
        }
        let (reply_tx, reply_rx) = mpsc::channel();
        if let Some(tx) = self.disk_tx.take() {
            tx.send(DiskMsg::Finish {
                expected_last_seq,
                reply: reply_tx,
            })
            .map_err(|_| "disk writer disappeared before Finish".to_string())?;
        }
        let mut summary = reply_rx
            .recv()
            .map_err(|_| "disk writer dropped before closing volume".to_string())??;
        if let Some(h) = self.disk_thread.take() {
            let _ = h.join();
        }
        if let Some((seq, msg)) = self.check_failure() {
            summary.aborted_first_unwritten_seq = Some(seq);
            summary.failure_reason = Some(msg);
        }
        Ok(summary)
    }
}

fn run_disk_writer(
    rx: Receiver<DiskMsg>,
    avi_cfg: Option<AviStreamConfig>,
    async_failure: Arc<Mutex<Option<(u64, String)>>>,
    check_markers: bool,
    disk_delay: std::time::Duration,
    ready: SyncSender<Result<(), String>>,
) {
    let mut expected_seq = 1u64;
    let mut total_frames = 0u64;
    let mut last_seq = 0u64;
    let mut bad_seq_errors = Vec::new();
    let mut bad_pixel_errors = Vec::new();

    let sim_fail_at = avi_cfg.as_ref().and_then(|c| c.simulated_disk_fail_at_seq);
    let pause_wake = avi_cfg.as_ref().map(|c| c.pause_wake.clone());
    let split_recorder = avi_cfg
        .map(|c| {
            let factor = c.factor.clamp(1, 2);
            let (w, h) = (c.source_size.0 * factor, c.source_size.1 * factor);
            SplitAviRecorder::new(
                &c.base_path,
                w,
                h,
                c.fps,
                c.max_volume_bytes,
                c.wav_continuity,
            )
        })
        .transpose();
    let mut split_recorder = match split_recorder {
        Ok(writer) => {
            if ready.send(Ok(())).is_err() {
                return;
            }
            writer
        }
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };

    while let Ok(msg) = rx.recv() {
        match msg {
            DiskMsg::Frame {
                frame_seq,
                width,
                height,
                rgba,
            } => {
                let already_failed = async_failure.lock().map(|g| g.is_some()).unwrap_or(false);
                if already_failed {
                    continue;
                }
                if frame_seq != expected_seq {
                    bad_seq_errors.push(format!(
                        "expected frame_seq={expected_seq}, got {frame_seq}"
                    ));
                }

                // Verify sequence marker embedded by `generate_deterministic_frame`
                let scale_step = (width / NES_SIZE.0) as usize;
                if check_markers && rgba.len() >= 16 {
                    let b0 = rgba[0];
                    let b1 = rgba[1];
                    let b2 = rgba[2];
                    let b3 = rgba[scale_step * 4];
                    let encoded_low = u32::from_le_bytes([b0, b1, b2, b3]);
                    if encoded_low != (frame_seq as u32) {
                        bad_pixel_errors.push(format!(
                            "frame_seq={frame_seq} pixel marker mismatch: decoded {encoded_low} (dims {width}x{height})"
                        ));
                    }
                }

                if sim_fail_at == Some(frame_seq) {
                    if let Ok(mut g) = async_failure.lock() {
                        *g = Some((frame_seq, "Simulated disk full / write I/O error".to_string()));
                    }
                    if let Some(pw) = pause_wake.as_ref() {
                        pw.set_bits(pause_bits::CANCEL_RECORD_WAIT);
                    }
                    continue;
                }

                if !disk_delay.is_zero() { std::thread::sleep(disk_delay); }
                if let Some(rec) = split_recorder.as_mut() {
                    if let Err(e) = rec.write_frame(frame_seq, (width, height), &rgba) {
                        if let Ok(mut g) = async_failure.lock() {
                            *g = Some((frame_seq, e));
                        }
                        if let Some(pw) = pause_wake.as_ref() {
                            pw.set_bits(pause_bits::CANCEL_RECORD_WAIT);
                        }
                        continue;
                    }
                }

                last_seq = frame_seq;
                expected_seq = frame_seq + 1;
                total_frames += 1;
            }
            DiskMsg::Finish {
                expected_last_seq,
                reply,
            } => {
                let failed = async_failure.lock().ok().and_then(|g| g.clone());
                if failed.is_none() && (last_seq != expected_last_seq || total_frames != expected_last_seq) {
                    bad_seq_errors.push(format!(
                        "final volume count mismatch: expected_last_seq={expected_last_seq}, actual last_seq={last_seq}, total={total_frames}"
                    ));
                }
                let volumes = split_recorder
                    .take()
                    .map_or_else(|| Ok(Vec::new()), SplitAviRecorder::finish);
                let _ = reply.send(volumes.map(|volumes| WrittenSummary {
                    last_seq,
                    total_frames,
                    bad_seq_errors,
                    bad_pixel_errors,
                    volumes,
                    aborted_first_unwritten_seq: failed.as_ref().map(|x| x.0),
                    failure_reason: failed.map(|x| x.1),
                }));
                break;
            }
        }
    }
}
impl FrameGpu {
    pub(super) fn display_bind_group_for(
        &self,
        view: &wgpu::TextureView,
        uniform: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("live display bindings"),
            layout: &self.display_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.linear_sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.nearest_sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: uniform.as_entire_binding() },
            ],
        })
    }

    pub(super) fn src_view(&self) -> wgpu::TextureView {
        self.src_view.clone()
    }

    pub(super) fn filtered_view(&self) -> wgpu::TextureView {
        self.target_2x
            .as_ref()
            .map(|(_, view)| view.clone())
            .unwrap_or_else(|| self.src_view.clone())
    }

    pub(super) fn nearest(&self) -> &wgpu::Sampler {
        &self.nearest_sampler
    }

    /// Reads back a `Bgra8Unorm` or `Rgba8Unorm` render target as straight RGBA8 (used for screenshots).
    pub(super) fn read_texture_rgba(
        &self,
        tex: &wgpu::Texture,
        w: u32,
        h: u32,
        format: wgpu::TextureFormat,
    ) -> Result<(u32, u32, Vec<u8>), String> {
        let mut rgba = self.readback_texture_rgba(tex, w, h)?;
        if format == wgpu::TextureFormat::Bgra8Unorm {
            for px in rgba.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
        }
        Ok((w, h, rgba))
    }
}
