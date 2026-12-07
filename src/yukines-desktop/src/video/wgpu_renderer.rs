use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, Wake, Waker};
use yukines_native_ui::win32::SurfaceHostHandle;

pub(crate) fn frame_texture(
    device: &wgpu::Device,
    label: &str,
    (width, height): (u32, u32),
    usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuBackend {
    Dx12,
    Gl,
}

pub fn active_gpu_backend() -> GpuBackend {
    #[cfg(all(feature = "dx12", feature = "gl"))]
    {
        if matches!(option_env!("CARGO_BIN_NAME"), Some("yukines-desktop-gl")) {
            GpuBackend::Gl
        } else {
            GpuBackend::Dx12
        }
    }
    #[cfg(all(feature = "dx12", not(feature = "gl")))]
    {
        GpuBackend::Dx12
    }
    #[cfg(all(feature = "gl", not(feature = "dx12")))]
    {
        GpuBackend::Gl
    }
    #[cfg(not(any(feature = "dx12", feature = "gl")))]
    {
        compile_error!("yukines-desktop requires either the `dx12` or `gl` feature")
    }
}

pub fn preferred_surface_format() -> wgpu::TextureFormat {
    match active_gpu_backend() {
        GpuBackend::Dx12 => wgpu::TextureFormat::Bgra8Unorm,
        GpuBackend::Gl => wgpu::TextureFormat::Rgba8Unorm,
    }
}

pub fn configure_instance_desc(visual_swapchain: bool) -> Result<wgpu::InstanceDescriptor, String> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    match active_gpu_backend() {
        GpuBackend::Dx12 => {
            desc.backends = wgpu::Backends::DX12;
            desc.backend_options.dx12.presentation_system = if visual_swapchain {
                wgpu::Dx12SwapchainKind::DxgiFromVisual
            } else {
                wgpu::Dx12SwapchainKind::DxgiFromHwnd
            };
        }
        GpuBackend::Gl => {
            if visual_swapchain {
                return Err(
                    "DirectComposition visual swapchain is unsupported on the OpenGL backend"
                        .to_string(),
                );
            }
            desc.backends = wgpu::Backends::GL;
        }
    }
    Ok(desc)
}

pub fn device_limits_for(adapter: &wgpu::Adapter) -> wgpu::Limits {
    let supported = adapter.limits();
    match active_gpu_backend() {
        GpuBackend::Dx12 => wgpu::Limits {
            // wgpu-hal allocates this shader-visible CBV/SRV/UAV heap up front.
            // Keep 4096 slots until the Slang probe can measure workload headroom.
            max_non_sampler_bindings: supported.max_non_sampler_bindings.min(4096),
            ..wgpu::Limits::default()
        },
        // GL reports downlevel or zero limits for features absent on older drivers.
        GpuBackend::Gl => supported,
    }
}

fn device_features_for(adapter: &wgpu::Adapter) -> wgpu::Features {
    adapter.features()
        & (wgpu::Features::FLOAT32_FILTERABLE
            | wgpu::Features::CLEAR_TEXTURE
            | wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER
            | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
}

pub fn device_memory_hints() -> wgpu::MemoryHints {
    match active_gpu_backend() {
        GpuBackend::Dx12 => {
            // Cuts DX12 gpu-allocator initial UPLOAD block from 64 MB -> 4 MB and DEFAULT block
            // from 128 MB -> 4 MB.
            const MB: u64 = 1024 * 1024;
            wgpu::MemoryHints::Manual {
                suballocated_device_memory_block_size: (4 * MB)..(16 * MB),
            }
        }
        GpuBackend::Gl => wgpu::MemoryHints::MemoryUsage,
    }
}

struct ThreadWaker(std::thread::Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

pub fn capture_device_errors<T>(
    device: &wgpu::Device,
    op: impl FnOnce() -> T,
) -> Result<T, String> {
    let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let value = op();
    let err_val = block_on(validation.pop());
    let err_int = block_on(internal.pop());
    let err_oom = block_on(oom.pop());
    if let Some(error) = err_val.or(err_int).or(err_oom) {
        return Err(error.to_string());
    }
    Ok(value)
}

pub fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut pinned = std::pin::pin!(fut);
    loop {
        match pinned.as_mut().poll(&mut cx) {
            Poll::Ready(val) => return val,
            Poll::Pending => std::thread::park(),
        }
    }
}

const PRESENT_WGSL: &str = r#"
struct Params {
    opacity: f32,
    is_premultiplied: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_smp: sampler;
@group(0) @binding(2) var<uniform> params: Params;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var out: VsOut;
    let x = f32((idx & 1u) * 2u) - 1.0;
    let y = 1.0 - f32(((idx >> 1u) & 1u) * 2u);
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(f32(idx & 1u), f32((idx >> 1u) & 1u));
    // Fullscreen triangle covering (-1..3)
    if idx == 0u {
        out.pos = vec4<f32>(-1.0, 1.0, 0.0, 1.0);
        out.uv = vec2<f32>(0.0, 0.0);
    } else if idx == 1u {
        out.pos = vec4<f32>(3.0, 1.0, 0.0, 1.0);
        out.uv = vec2<f32>(2.0, 0.0);
    } else {
        out.pos = vec4<f32>(-1.0, -3.0, 0.0, 1.0);
        out.uv = vec2<f32>(0.0, 2.0);
    }
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSample(src_tex, src_smp, in.uv);
    let a = c.a * params.opacity;
    if params.is_premultiplied != 0u {
        return vec4<f32>(c.rgb * a, a);
    }
    return vec4<f32>(c.rgb, a);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct PresentUniform {
    opacity: f32,
    is_premultiplied: u32,
    pad0: u32,
    pad1: u32,
}

impl PresentUniform {
    fn to_bytes(self) -> [u8; 16] {
        let mut b = [0u8; 16];
        b[0..4].copy_from_slice(&self.opacity.to_le_bytes());
        b[4..8].copy_from_slice(&self.is_premultiplied.to_le_bytes());
        b[8..12].copy_from_slice(&self.pad0.to_le_bytes());
        b[12..16].copy_from_slice(&self.pad1.to_le_bytes());
        b
    }
}

struct M0ProbeResources {
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    frame_tex: wgpu::Texture,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    pipeline_opaque: wgpu::RenderPipeline,
    pipeline_premul: wgpu::RenderPipeline,
}

pub struct PresentContext {
    pub instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    pub adapter_name: String,
    pub backend_name: String,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    surface_format: wgpu::TextureFormat,
    m0_probe: OnceLock<M0ProbeResources>,
}

pub struct ActiveSurface {
    pub surface: wgpu::Surface<'static>,
    pub hwnd: isize,
    pub width: u32,
    pub height: u32,
    pub alpha_mode: wgpu::CompositeAlphaMode,
    pub present_mode: wgpu::PresentMode,
    pub configured: bool,
}

impl PresentContext {
    pub fn new(visual_swapchain: bool) -> Result<Self, String> {
        let desc = configure_instance_desc(visual_swapchain)?;
        let instance = wgpu::Instance::new(desc);
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("request_adapter failed: {e:?}"))?;

        let info = adapter.get_info();
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("yukines_present_device"),
            required_features: device_features_for(&adapter),
            required_limits: device_limits_for(&adapter),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: device_memory_hints(),
            trace: wgpu::Trace::Off,
        }))
        .map_err(|e| format!("request_device failed: {e:?}"))?;

        Ok(Self {
            instance,
            adapter,
            adapter_name: info.name,
            backend_name: format!("{:?}", info.backend),
            device,
            queue,
            surface_format: preferred_surface_format(),
            m0_probe: OnceLock::new(),
        })
    }

    pub fn surface_format(&self) -> wgpu::TextureFormat {
        self.surface_format
    }

    pub fn adapter(&self) -> &wgpu::Adapter {
        &self.adapter
    }

    fn m0_resources(&self) -> &M0ProbeResources {
        self.m0_probe.get_or_init(|| {
            let device = &self.device;
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("m0_present_wgsl"),
                source: wgpu::ShaderSource::Wgsl(PRESENT_WGSL.into()),
            });

            let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("m0_present_bgl"),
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
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                ],
            });

            let pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("m0_present_pl_layout"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });

            let surface_format = self.surface_format;
            let mk_pipeline = |blend: wgpu::BlendState| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("m0_present_pipeline"),
                    layout: Some(&pl_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs_main"),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: surface_format,
                            blend: Some(blend),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            };

            let pipeline_opaque = mk_pipeline(wgpu::BlendState::REPLACE);
            let pipeline_premul = mk_pipeline(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);

            let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("m0_nearest"),
                mag_filter: wgpu::FilterMode::Nearest,
                min_filter: wgpu::FilterMode::Nearest,
                ..Default::default()
            });

            let frame_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("m0_nes_source"),
                size: wgpu::Extent3d {
                    width: 256,
                    height: 240,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let frame_view = frame_tex.create_view(&wgpu::TextureViewDescriptor::default());

            let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("m0_present_uniform"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });

            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("m0_present_bg"),
                layout: &bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&frame_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: uniform_buf.as_entire_binding(),
                    },
                ],
            });

            M0ProbeResources {
                bgl,
                sampler,
                frame_tex,
                uniform_buf,
                bind_group,
                pipeline_opaque,
                pipeline_premul,
            }
        })
    }

    pub fn create_surface_for_hwnd(
        &self,
        hwnd: isize,
        width: u32,
        height: u32,
        prefer_premul: bool,
        vsync: bool,
    ) -> Result<ActiveSurface, String> {
        let handle = SurfaceHostHandle::from_hwnd(hwnd)
            .ok_or_else(|| "Invalid null HWND for surface creation".to_string())?;
        let surface = self
            .instance
            .create_surface(wgpu::SurfaceTarget::DisplayAndWindow(Box::new(handle)))
            .map_err(|e| format!("create_surface failed: {e:?}"))?;

        let mut active = ActiveSurface {
            surface,
            hwnd,
            width: width.max(1),
            height: height.max(1),
            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
            present_mode: wgpu::PresentMode::Fifo,
            configured: false,
        };
        self.configure_surface(&mut active, width, height, prefer_premul, vsync)?;
        Ok(active)
    }

    pub fn configure_surface(
        &self,
        active: &mut ActiveSurface,
        width: u32,
        height: u32,
        prefer_premul: bool,
        vsync: bool,
    ) -> Result<(), String> {
        let caps = active.surface.get_capabilities(&self.adapter);
        if !caps.formats.contains(&self.surface_format) {
            return Err(format!(
                "Surface does not support required format {:?} (available: {:?})",
                self.surface_format, caps.formats
            ));
        }
        let alpha_mode = if prefer_premul
            && caps
                .alpha_modes
                .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::Opaque)
        {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes[0]
        };

        let present_mode = if vsync {
            wgpu::PresentMode::Fifo
        } else if caps.present_modes.contains(&wgpu::PresentMode::Immediate) {
            wgpu::PresentMode::Immediate
        } else if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::Fifo
        };

        let config_w = width.max(1);
        let config_h = height.max(1);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: self.surface_format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: config_w,
            height: config_h,
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
        };
        // `Surface::configure` tears down any prior swapchain state before invoking the backend,
        // so mark the surface unconfigured until the call succeeds.
        active.configured = false;
        capture_device_errors(&self.device, || {
            active.surface.configure(&self.device, &config);
        })
        .map_err(|e| format!("surface.configure failed: {e}"))?;

        active.width = config_w;
        active.height = config_h;
        active.alpha_mode = alpha_mode;
        active.present_mode = present_mode;
        active.configured = true;
        Ok(())
    }

    pub fn upload_nes_rgba(&self, rgba_256x240: &[u8]) {
        let m0 = self.m0_resources();
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &m0.frame_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba_256x240,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256 * 4),
                rows_per_image: Some(240),
            },
            wgpu::Extent3d {
                width: 256,
                height: 240,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Render the NES texture (in viewport_rect) into the swapchain surface.
    /// In Option A skin mode, also renders the transparent skin PNG overlay around it.
    pub fn render_frame(
        &self,
        active: &ActiveSurface,
        viewport_rect: (i32, i32, i32, i32),
        viewport_opacity: f32,
        skin_overlay: Option<(u32, u32, &[u8], f32)>,
    ) -> Result<(), String> {
        if !active.configured {
            return Ok(());
        }
        let frame = match active.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Lost
            | wgpu::CurrentSurfaceTexture::Outdated
            | wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("get_current_texture failed: Validation".to_string());
            }
        };
        let target_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let is_premul = active.alpha_mode == wgpu::CompositeAlphaMode::PreMultiplied;
        let clear_color = if skin_overlay.is_some() && is_premul {
            wgpu::Color::TRANSPARENT
        } else {
            wgpu::Color::BLACK
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("m0_present_encoder"),
            });

        // Prepare uniform for viewport pass
        let m0 = self.m0_resources();
        let vp_uni = PresentUniform {
            opacity: viewport_opacity,
            is_premultiplied: u32::from(is_premul),
            pad0: 0,
            pad1: 0,
        };
        self.queue
            .write_buffer(&m0.uniform_buf, 0, &vp_uni.to_bytes());

        // Optional temporary skin overlay resources (used only in Option A test)
        let skin_res = skin_overlay.map(|(sw, sh, rgba, s_alpha)| {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("m0_skin_tex"),
                size: wgpu::Extent3d {
                    width: sw,
                    height: sh,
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
                    bytes_per_row: Some(sw * 4),
                    rows_per_image: Some(sh),
                },
                wgpu::Extent3d {
                    width: sw,
                    height: sh,
                    depth_or_array_layers: 1,
                },
            );
            let tv = tex.create_view(&wgpu::TextureViewDescriptor::default());
            let ub = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("m0_skin_u"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let su = PresentUniform {
                opacity: s_alpha,
                is_premultiplied: 1,
                pad0: 0,
                pad1: 0,
            };
            self.queue.write_buffer(&ub, 0, &su.to_bytes());
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("m0_skin_bg"),
                layout: &m0.bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&tv),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&m0.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: ub.as_entire_binding(),
                    },
                ],
            });
            bg
        });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("m0_present_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });

            if viewport_opacity > 0.0 && viewport_rect.2 > 0 && viewport_rect.3 > 0 {
                let vx = viewport_rect.0.max(0) as f32;
                let vy = viewport_rect.1.max(0) as f32;
                let vw = (viewport_rect.2 as f32).min(active.width as f32 - vx).max(1.0);
                let vh = (viewport_rect.3 as f32).min(active.height as f32 - vy).max(1.0);
                pass.set_viewport(vx, vy, vw, vh, 0.0, 1.0);
                pass.set_pipeline(if is_premul {
                    &m0.pipeline_premul
                } else {
                    &m0.pipeline_opaque
                });
                pass.set_bind_group(0, &m0.bind_group, &[]);
                pass.draw(0..3, 0..1);
            }

            if let Some(skin_bg) = skin_res.as_ref() {
                pass.set_viewport(0.0, 0.0, active.width as f32, active.height as f32, 0.0, 1.0);
                pass.set_pipeline(&m0.pipeline_premul);
                pass.set_bind_group(0, skin_bg, &[]);
                pass.draw(0..3, 0..1);
            }
        }

        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);
        Ok(())
    }
}
