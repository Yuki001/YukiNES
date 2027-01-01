use super::nsf_renderer::NsfRenderer;
use super::readback::{DisplayParams, FrameGpu};
use super::shader_lib::{compile_wgsl_validated, read_shader};
use super::slang_chain::{FrameStep, OutputRect};
use super::slang_display::{SlangDisplay, SlangNotice};
use super::wgpu_renderer::{frame_texture, ActiveSurface, PresentContext};
use super::VideoLayout;
use std::path::Path;
use yukines_desktop::config::{Config, ShaderSource, DEFAULT_SHADER};
use yukines_desktop::ui::shader_parameters::ShaderParameterState;
use yukines_desktop::nsf_screen::{self, NsfFrame};
use yukines_desktop::video_frame::RgbaFrame;

pub const LAYER_W: u32 = 256;
pub const LAYER_H: u32 = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayMode {
    /// FPS + controller input OSD composited over the game frame.
    Osd,
    /// NSF player screen (no game frame; procedural background + spectrum).
    Nsf,
}

pub enum Overlay {
    Osd(yukines_native_ui::text_layer::RenderedLayer),
    Nsf(Box<NsfFrame>),
}

struct OverlayGpu {
    overlay_tex: wgpu::Texture,
    overlay_view: wgpu::TextureView,
    overlay_w: u32,
    overlay_h: u32,
    dirty_rows: [std::ops::Range<u32>; 2],
    overlay_bgl: wgpu::BindGroupLayout,
    osd_layer_pipe: wgpu::RenderPipeline,
    composite_tex: wgpu::Texture,
    composite_view: wgpu::TextureView,
    composite_w: u32,
    composite_h: u32,
    present_bind_composite: wgpu::BindGroup,
}

pub struct LiveDisplay {
    pub gpu: FrameGpu,
    pipeline: wgpu::RenderPipeline,
    default_pipeline: wgpu::RenderPipeline,
    slang_geometry_pipe: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    shader_source: ShaderSource,
    wgsl_source: ShaderSource,
    slang: SlangDisplay,
    slang_input: Option<wgpu::Texture>,
    slang_geometry: Option<InputGeometry>,
    source_frame: Option<RgbaFrame>,
    overlay: Option<Overlay>,
    nsf_renderer: NsfRenderer,
    overlay_gpu: Option<OverlayGpu>,
    layer_tex: wgpu::Texture,
    layer_view: wgpu::TextureView,
    layer_format: wgpu::TextureFormat,
    layer_w: u32,
    layer_h: u32,
    present_pipe: wgpu::RenderPipeline,
    present_bgl: wgpu::BindGroupLayout,
    present_sampler: wgpu::Sampler,
    present_bind: wgpu::BindGroup,
    present_uniform: wgpu::Buffer,
    capture_composite: bool,
}

#[derive(PartialEq)]
struct InputGeometry {
    size: (u32, u32),
    source_rect: [f32; 4],
    rotation: u32,
    flip: bool,
    nsf: bool,
}

#[derive(Default, Debug)]
pub struct DisplayCounts {
    pub submissions: u64,
    pub present_returns: u64,
    pub offscreen: u64,
}

impl LiveDisplay {
    pub fn new(context: &PresentContext) -> Result<Self, String> {
        let gpu = FrameGpu::on_device(context.device.clone(), context.queue.clone())?;
        let layer_format = context.surface_format();
        let pipeline = compile(&gpu, &gpu.shaders_dir, DEFAULT_SHADER, layer_format)?;
        let slang_geometry_pipe = compile(
            &gpu, &gpu.shaders_dir, DEFAULT_SHADER, wgpu::TextureFormat::Rgba8Unorm,
        )?;
        let slang = SlangDisplay::new(context, &gpu.shaders_dir);
        let uniform = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("display parameters"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let present_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("viewport present bindings"),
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
        let present_pl = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("viewport present layout"),
                bind_group_layouts: &[Some(&present_bgl)],
                immediate_size: 0,
            });
        let present_pipe = compile_pipeline(
            &gpu.device,
            &present_pl,
            &gpu.shaders_dir,
            "present.wgsl",
            layer_format,
        )?;
        let present_uniform = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("viewport present uniform"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let present_sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("viewport present sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let (layer_tex, layer_view) = create_layer_texture(&gpu.device, 1, 1, layer_format);
        let present_bind = make_present_bind(
            &gpu.device,
            &present_bgl,
            &layer_view,
            &present_sampler,
            &present_uniform,
        );

        Ok(Self {
            gpu,
            default_pipeline: pipeline.clone(),
            pipeline,
            slang_geometry_pipe,
            uniform,
            shader_source: ShaderSource::None,
            wgsl_source: ShaderSource::None,
            slang,
            slang_input: None,
            slang_geometry: None,
            source_frame: None,
            overlay: None,
            nsf_renderer: NsfRenderer::default(),
            overlay_gpu: None,
            layer_tex,
            layer_view,
            layer_format,
            layer_w: 1,
            layer_h: 1,
            present_pipe,
            present_bgl,
            present_sampler,
            present_bind,
            present_uniform,
            capture_composite: false,
        })
    }

    fn ensure_overlay_gpu(&mut self) -> Result<&mut OverlayGpu, String> {
        if self.overlay_gpu.is_none() {
            let device = &self.gpu.device;
            let overlay_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("osd overlay layer"),
                size: wgpu::Extent3d {
                    width: LAYER_W,
                    height: LAYER_H,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let overlay_view = overlay_tex.create_view(&wgpu::TextureViewDescriptor::default());
            let overlay_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("overlay compositor bindings"),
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
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
            let overlay_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("overlay compositor layout"),
                bind_group_layouts: &[Some(&overlay_bgl)],
                immediate_size: 0,
            });
            let osd_layer_pipe = compile_pipeline(
                device,
                &overlay_pl,
                &self.gpu.shaders_dir,
                "osd.wgsl",
                self.layer_format,
            )?;
            let (composite_tex, composite_view) =
                create_layer_texture(device, self.layer_w, self.layer_h, self.layer_format);
            let present_bind_composite = make_present_bind(
                device,
                &self.present_bgl,
                &composite_view,
                &self.present_sampler,
                &self.present_uniform,
            );
            self.overlay_gpu = Some(OverlayGpu {
                overlay_tex,
                overlay_view,
                overlay_w: LAYER_W,
                overlay_h: LAYER_H,
                dirty_rows: [0..LAYER_H, 0..0],
                overlay_bgl,
                osd_layer_pipe,
                composite_tex,
                composite_view,
                composite_w: self.layer_w,
                composite_h: self.layer_h,
                present_bind_composite,
            });
        }
        Ok(self.overlay_gpu.as_mut().expect("overlay_gpu initialized"))
    }

    pub fn shader(&mut self, source: ShaderSource, dir: &Path) -> Result<(), String> {
        let source = match source {
            ShaderSource::RetroArch(path) => ShaderSource::RetroArch(dir.join(path)),
            ShaderSource::CustomWgsl(path) => {
                let portable = dir.join(&path);
                let path = if path.is_relative() && !portable.is_file() && path.is_file() {
                    std::path::absolute(path).map_err(|error| error.to_string())?
                } else {
                    portable
                };
                ShaderSource::CustomWgsl(path)
            }
            ShaderSource::Inherit => ShaderSource::None,
            source => source,
        };
        if self.shader_source == source {
            return Ok(());
        }
        self.slang.gpu.check_device()?;
        self.shader_source = source.clone();
        if let ShaderSource::RetroArch(path) = source {
            return self.slang.select(path);
        }
        if let ShaderSource::BuiltIn(ref name) = source {
            if let Some(path) =
                crate::video::shader_lib::resolve_builtin_slangp(&self.gpu.shaders_dir, name)
            {
                return self.slang.select(path);
            }
        }
        self.slang.disable();
        let result = match &source {
            ShaderSource::BuiltIn(name) => {
                let base = crate::video::shader_lib::preset_dir(&self.gpu.shaders_dir, name);
                compile(&self.gpu, &base, name, self.layer_format)
            }
            ShaderSource::CustomWgsl(path) => match (path.parent(), path.file_name().and_then(|name| name.to_str())) {
                (Some(dir), Some(name)) => compile(&self.gpu, dir, name, self.layer_format),
                _ => Err(format!("Invalid custom WGSL path {}", path.display())),
            },
            _ => Ok(self.default_pipeline.clone()),
        };
        self.slang.gpu.check_device()?;
        match result {
            Ok(pipe) => {
                self.pipeline = pipe;
                self.wgsl_source = source;
            }
            Err(error) => {
                self.pipeline = self.default_pipeline.clone();
                self.wgsl_source = ShaderSource::None;
                return Err(format!("{error}. Using display.wgsl for this session."));
            }
        }
        Ok(())
    }

    pub fn active_shader(&self) -> ShaderSource {
        self.slang.active_path().map_or_else(
            || self.wgsl_source.clone(),
            |path| {
                if let ShaderSource::BuiltIn(name) = &self.shader_source {
                    if crate::video::shader_lib::resolve_builtin_slangp(&self.gpu.shaders_dir, name)
                        .as_deref()
                        == Some(path)
                    {
                        return ShaderSource::BuiltIn(name.clone());
                    }
                }
                ShaderSource::RetroArch(path.to_owned())
            },
        )
    }

    pub fn shader_generation(&self) -> Option<u64> {
        self.slang.generation()
    }

    pub fn has_shader_parameters(&self) -> bool {
        self.slang.has_parameters()
    }

    pub fn shader_parameter_editor(&self) -> Option<ShaderParameterState> {
        self.slang.parameter_editor()
    }

    pub fn preview_shader_parameters(&self, state: &ShaderParameterState) -> bool {
        self.slang.preview_parameters(state)
    }

    pub fn shader_parameter_config(&mut self, config: &Config, dir: &Path) {
        self.slang.parameter_config(config, dir);
    }

    pub fn reload_path(&self) -> Option<std::path::PathBuf> {
        self.slang
            .failed
            .clone()
            .or_else(|| self.slang.active_path().map(Path::to_owned))
            .or_else(|| match &self.shader_source {
                ShaderSource::RetroArch(path) => Some(path.clone()),
                ShaderSource::BuiltIn(name) => {
                    crate::video::shader_lib::resolve_builtin_slangp(&self.gpu.shaders_dir, name)
                }
                _ => None,
            })
    }

    pub fn reload_shader(&mut self) -> Result<(), String> {
        if let Some(path) = self.reload_path() {
            self.slang.select(path)?;
        }
        Ok(())
    }

    pub fn reset_history(&mut self) -> Result<(), String> {
        self.slang.reset_history()
    }

    pub fn poll_shader(&mut self) -> Result<bool, String> {
        self.slang.poll()
    }

    pub fn take_shader_notice(&mut self) -> Option<SlangNotice> {
        self.slang.take_notice()
    }

    /// Spectrum, channel levels and time arrive with a new frame and don't require
    /// invalidating a paused viewport.
    pub fn set_overlay(&mut self, overlay: Option<Overlay>) -> Result<bool, String> {
        if let (Some(Overlay::Nsf(old)), Some(Overlay::Nsf(new))) = (&mut self.overlay, &overlay) {
            if old.panel == new.panel {
                old.spectrum = new.spectrum;
                old.channel_levels = new.channel_levels;
                old.elapsed_ms = new.elapsed_ms;
                return Ok(false);
            }
        }
        if let Some(Overlay::Osd(new)) = &overlay {
            self.ensure_overlay_gpu()?;
            let og = self.overlay_gpu.as_mut().expect("overlay_gpu");
            // Diff only against a layer already uploaded. Two updates before
            // a present (e.g. while occluded) require a complete replacement.
            og.dirty_rows = match &self.overlay {
                Some(Overlay::Osd(old)) if og.dirty_rows.iter().all(|r| r.is_empty()) => {
                    new.changed_bands(old)
                }
                _ => [0..og.overlay_h, 0..0],
            };
        }
        if matches!(self.overlay, Some(Overlay::Nsf(_))) && !matches!(overlay, Some(Overlay::Nsf(_))) {
            self.nsf_renderer = NsfRenderer::default();
        }
        self.overlay = overlay;
        Ok(true)
    }

    pub fn overlay_present(&self) -> bool {
        self.overlay.is_some()
    }

    pub fn overlay_mode(&self) -> OverlayMode {
        match self.overlay {
            Some(Overlay::Nsf(_)) => OverlayMode::Nsf,
            _ => OverlayMode::Osd,
        }
    }

    fn sync_overlay_texture(&mut self) {
        let Some(Overlay::Osd(layer)) = &self.overlay else { return };
        let layer_w = self.layer_w.max(1);
        let layer_h = self.layer_h.max(1);
        let (w, h) = yukines_desktop::osd::raster_size((layer_w, layer_h));
        let layer_format = self.layer_format;
        let og = self.overlay_gpu.as_mut().expect("overlay_gpu");
        if og.composite_w != layer_w || og.composite_h != layer_h {
            let (ctex, cview) = create_layer_texture(&self.gpu.device, layer_w, layer_h, layer_format);
            og.composite_tex = ctex;
            og.composite_view = cview;
            og.composite_w = layer_w;
            og.composite_h = layer_h;
            og.present_bind_composite = make_present_bind(
                &self.gpu.device,
                &self.present_bgl,
                &og.composite_view,
                &self.present_sampler,
                &self.present_uniform,
            );
        }
        if og.overlay_w != w || og.overlay_h != h {
            let tex = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("osd overlay layer"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            og.overlay_view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            og.overlay_tex = tex;
            og.overlay_w = w;
            og.overlay_h = h;
            og.dirty_rows = [0..h, 0..0];
        }
        // The caller rasterizes at the current layer size; if it is one frame behind a resize,
        // skip the OSD for this frame instead of failing the presentation.
        if layer.size() != (w, h) {
            og.dirty_rows = [0..h, 0..0];
            return;
        }
        for rows in og.dirty_rows.iter().filter(|r| !r.is_empty()) {
            let height = rows.end - rows.start;
            let stride = (w * 4) as usize;
            self.gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &og.overlay_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y: rows.start, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &layer.pixels()[rows.start as usize * stride..rows.end as usize * stride],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width: w,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
        og.dirty_rows = [0..0, 0..0];
    }

    #[allow(clippy::too_many_arguments)]
    pub fn present(
        &mut self,
        active: &ActiveSurface,
        layout: &VideoLayout,
        params: DisplayParams,
        frame_pixels: Option<&RgbaFrame>,
        step: FrameStep,
        seed: FrameStep,
        counts: &mut DisplayCounts,
        viewport_opacity: f32,
        premultiplied: bool,
        crosshair: Option<yukines_desktop::osd::Crosshair>,
    ) -> Result<bool, String> {
        self.slang.gpu.check_device()?;
        if let Some(error) = self.slang.gpu.take_owner_error() {
            return Err(format!("Display GPU error: {error}"));
        }
        if !active.configured {
            return Ok(false);
        }
        let frame = match active.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => Some(frame),
            // Some backends stop supplying drawables when covered. Keep the
            // offscreen viewport and shader history current until the next expose.
            wgpu::CurrentSurfaceTexture::Occluded
                if super::wgpu_renderer::active_gpu_backend().render_when_occluded() => None,
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("Display surface validation failed".into())
            }
            _ => return Ok(false),
        };
        let geometry = InputGeometry {
            size: frame_pixels.or(self.source_frame.as_ref())
                .map_or((LAYER_W, LAYER_H), |frame| frame.size),
            source_rect: params.source_rect,
            rotation: layout.rotation,
            flip: layout.flip_horizontal,
            nsf: self.overlay_mode() == OverlayMode::Nsf,
        };
        if self.slang_geometry.as_ref() != Some(&geometry) {
            self.reset_history()?;
        }
        self.slang_geometry = Some(geometry);
        if self.layer_w != active.width || self.layer_h != active.height {
            let (tex, view) = self.slang.gpu.checked("viewport resize", || Ok(
                create_layer_texture(&self.gpu.device, active.width, active.height, self.layer_format)
            ))?;
            self.layer_tex = tex;
            self.layer_view = view;
            self.layer_w = active.width;
            self.layer_h = active.height;
            self.present_bind = make_present_bind(
                &self.gpu.device,
                &self.present_bgl,
                &self.layer_view,
                &self.present_sampler,
                &self.present_uniform,
            );
        }
        self.sync_overlay_texture();

        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("desktop display"),
            });
        let rect = OutputRect {
            origin: (layout.output_rect.x as u32, layout.output_rect.y as u32),
            size: (layout.output_rect.w as u32, layout.output_rect.h as u32),
        };
        let try_slang = self.slang.active_path().is_some() || self.slang.has_ready_load();
        if let Some(frame) = frame_pixels {
            self.source_frame = Some(frame.clone());
            self.upload_frame()?;
        }
        let nsf = self.overlay_mode() == OverlayMode::Nsf;
        let slang_rendered = if try_slang {
            let input = if self.slang.needs_input(step) {
                self.prepare_slang_input(layout, params, nsf)
            } else {
                Ok(self.gpu.src_texture().clone())
            };
            match input {
                Ok(input) => self.slang.render(&input, &self.layer_tex, rect, step, seed)?,
                Err(error) => {
                    self.slang.input_failed(error)?;
                    false
                }
            }
        } else {
            false
        };
        if slang_rendered && self.wgsl_source != ShaderSource::None {
            self.pipeline = self.default_pipeline.clone();
            self.wgsl_source = ShaderSource::None;
        }
        if !slang_rendered {
            let source_view = if let Some(Overlay::Nsf(frame)) = &self.overlay {
                let scale = nsf_screen::display_scale(layout);
                self.nsf_renderer.encode(&self.gpu, &mut encoder, frame, scale)?
                    .create_view(&Default::default())
            } else {
                self.gpu.src_view()
            };
            self.encode_display_pass(&mut encoder, &self.pipeline, &source_view, &self.layer_view, params);
        }

        // OSD (FPS + controller input) is composited onto the finished viewport layer, after the
        // display pass: 2x filters are never downscaled and CRT/rotation/flip never distort it.
        self.capture_composite = self.encode_osd_layer_pass(&mut encoder)?;

        // The sight is drawn only on the swap chain, downstream of all capture paths.
        let mut params = [0u8; 16];
        params[0..4].copy_from_slice(&viewport_opacity.clamp(0.0, 1.0).to_le_bytes());
        params[4..8].copy_from_slice(&u32::from(premultiplied).to_le_bytes());
        if let Some(aim) = crosshair.filter(|_| !nsf) {
            params[8..12].copy_from_slice(&aim.style.to_le_bytes());
            params[12..14].copy_from_slice(&aim.x.to_le_bytes());
            params[14..16].copy_from_slice(&aim.y.to_le_bytes());
        }
        self.gpu.queue.write_buffer(&self.present_uniform, 0, &params);
        if let Some(frame) = frame {
            let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
            self.encode_presentation(&mut encoder, &view);
            self.gpu.queue.submit(Some(encoder.finish()));
            counts.submissions += 1;
            self.gpu.queue.present(frame);
            counts.present_returns += 1;
        } else {
            self.gpu.queue.submit(Some(encoder.finish()));
            counts.offscreen += 1;
        }
        Ok(true)
    }

    fn encode_presentation(&self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("desktop presentation"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.present_pipe);
        let present_bg = if self.capture_composite {
            &self
                .overlay_gpu
                .as_ref()
                .expect("overlay_gpu")
                .present_bind_composite
        } else {
            &self.present_bind
        };
        pass.set_bind_group(0, present_bg, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Probe the final pass without requiring COPY_SRC support on the swap chain.
    pub(crate) fn probe_presentation(&self) -> Result<(u32, u32, Vec<u8>), String> {
        let (w, h) = (self.layer_w, self.layer_h);
        let (tex, view) = create_layer_texture(&self.gpu.device, w, h, self.layer_format);
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        self.encode_presentation(&mut encoder, &view);
        self.gpu.queue.submit(Some(encoder.finish()));
        self.gpu.read_texture_rgba(&tex, w, h, self.layer_format)
    }

    fn upload_frame(&mut self) -> Result<(), String> {
        let Some(frame) = &self.source_frame else { return Ok(()) };
        self.gpu.upload_source(&frame.pixels, frame.size)?;
        Ok(())
    }

    fn prepare_slang_input(
        &mut self, layout: &VideoLayout, mut params: DisplayParams, nsf: bool,
    ) -> Result<wgpu::Texture, String> {
        let transform = params.source_rect != [0.0, 0.0, 1.0, 1.0]
            || layout.rotation != 0 || layout.flip_horizontal;
        if !transform && !nsf {
            return Ok(self.gpu.src_texture().clone());
        }
        let mut size = (layout.source_w, layout.source_h);
        if layout.rotation & 1 != 0 {
            size = (size.1, size.0);
        }
        let gpu = self.slang.gpu.clone();
        gpu.checked("Slang input preparation", || {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Slang native input"),
            });
            let source = if let Some(Overlay::Nsf(frame)) = &self.overlay {
                // Slang presets rely on the native OriginalSize for their pass geometry.
                self.nsf_renderer.encode(&self.gpu, &mut encoder, frame, 1)?
            } else {
                self.gpu.src_texture().clone()
            };
            let input = if transform {
                if self.slang_input.as_ref().is_none_or(|tex| (tex.width(), tex.height()) != size) {
                    self.slang_input = Some(frame_texture(
                        &gpu.device, "Slang cropped and oriented input", size,
                        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING
                            | wgpu::TextureUsages::COPY_SRC,
                    ).0);
                }
                let input = self.slang_input.as_ref().expect("Slang input");
                params.viewport_origin = [0.0, 0.0];
                params.output_size = [size.0 as f32, size.1 as f32];
                params.smooth_sampling = 0;
                // The shared display transform pairs with VideoLayout's pointer inverse.
                // Slang sees the oriented pixel grid and applies no host rotation.
                self.encode_display_pass(
                    &mut encoder, &self.slang_geometry_pipe,
                    &source.create_view(&Default::default()), &input.create_view(&Default::default()),
                    params,
                );
                input.clone()
            } else {
                source
            };
            gpu.queue.submit([encoder.finish()]);
            Ok(input)
        })
    }

    fn encode_display_pass(
        &self, encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::RenderPipeline,
        source: &wgpu::TextureView, target: &wgpu::TextureView, mut params: DisplayParams,
    ) {
        params.opacity = 1.0;
        self.gpu.queue.write_buffer(&self.uniform, 0, &params.to_le_bytes());
        let bind = self.gpu.display_bind_group_for(source, &self.uniform);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("desktop viewport layer"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        let [x, y] = params.viewport_origin;
        let [width, height] = params.output_size;
        pass.set_viewport(x, y, width, height, 0.0, 1.0);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Composites the OSD overlay onto the finished viewport layer (LoadOp::Load semantics by
    /// re-compositing the layer through the OSD shader into the composite target).
    fn encode_osd_layer_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<bool, String> {
        let (w, h) = yukines_desktop::osd::raster_size((self.layer_w, self.layer_h));
        if !matches!(&self.overlay, Some(Overlay::Osd(layer)) if layer.size() == (w, h)) {
            return Ok(false);
        }
        let Some(og) = self.overlay_gpu.as_ref() else {
            return Ok(false);
        };
        let source = self.layer_view.clone();
        let bind = self.overlay_bind(og, &source);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("osd layer composite pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &og.composite_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&og.osd_layer_pipe);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
        Ok(true)
    }

    fn overlay_bind(&self, og: &OverlayGpu, source: &wgpu::TextureView) -> wgpu::BindGroup {
        self.gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("overlay composite"),
            layout: &og.overlay_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&og.overlay_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(self.gpu.nearest()),
                },
            ],
        })
    }

    /// Reads back the last rendered viewport layer (game + bars + OSD) as straight RGBA8.
    pub fn capture_rgba(&self) -> Result<(u32, u32, Vec<u8>), String> {
        let texture = if self.capture_composite {
            &self.overlay_gpu.as_ref().expect("overlay_gpu").composite_tex
        } else {
            &self.layer_tex
        };
        self.gpu.read_texture_rgba(
            texture,
            self.layer_w,
            self.layer_h,
            self.layer_format,
        )
    }
}

fn make_present_bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    uniform: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("viewport present group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: uniform.as_entire_binding(),
            },
        ],
    })
}

fn create_layer_texture(
    device: &wgpu::Device,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("viewport layer"),
        size: wgpu::Extent3d {
            width: w.max(1),
            height: h.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

fn compile(
    gpu: &FrameGpu,
    dir: &Path,
    name: &str,
    format: wgpu::TextureFormat,
) -> Result<wgpu::RenderPipeline, String> {
    compile_pipeline(&gpu.device, &gpu.display_pl, dir, name, format)
}

fn compile_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    dir: &Path,
    name: &str,
    format: wgpu::TextureFormat,
) -> Result<wgpu::RenderPipeline, String> {
    let source = read_shader(dir, name)?;
    let module = compile_wgsl_validated(device, name, &source)?;
    FrameGpu::create_display_pipeline_checked(device, layout, &module, format, name)
}
