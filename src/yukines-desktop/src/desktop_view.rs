use crate::app_session::MediaStatus;
use crate::emu_thread::session_worker::SessionWorker;
use crate::video::live_display::{DisplayCounts, LiveDisplay, Overlay};
use crate::video::readback::DisplayParams;
use crate::video::slang_chain::FrameStep;
use crate::video::slang_display::SlangNotice;
use crate::video::wgpu_renderer::{ActiveSurface, PresentContext};
use crate::video::VideoLayout;
use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use yukines_desktop::config::Config;
use yukines_desktop::osd::MovieOsdStatus;
use yukines_desktop::skin::definition::LoadedSkin;
use yukines_desktop::skin::manager::{self, CanvasPlan};
use yukines_desktop::video_frame::{RgbaFrame, NES_SIZE};
use yukines_desktop::video_layout::FrameCrop;
use yukines_native_ui::graphics::RenderTarget;
use yukines_native_ui::skin::{SkinSpec, SkinWindow, ViewportBlend};
use yukines_native_ui::{RectI32, SkinGeometrySpec, UiEvent};

/// Atomic snapshot of one published video frame and its matching OSD metadata.
pub struct PresentSnapshot {
    pub revision: u64,
    pub frame: Option<RgbaFrame>,
    pub video_epoch: u64,
    pub video_sequence: u64,
    pub video_direction: i32,
    pub vs_dual: bool,
    pub seed: FrameStep,
    pub frame_count: u64,
    pub lag_count: u64,
    pub last_frame_lagged: bool,
    pub movie_osd: MovieOsdStatus,
    pub active_pads: [u8; 4],
    pub active_turbo: [(bool, bool); 4],
    pub active_regular: [u8; 4],
    pub media_epoch: u64,
    pub spectrum: [f32; yukines_desktop::nsf_screen::SPECTRUM_BAR_COUNT],
    pub media: MediaStatus,
}

pub struct DesktopView {
    surface: Option<ActiveSurface>,
    pub skin: Option<SkinWindow>,
    display: LiveDisplay,
    context: PresentContext,
    pub layout: VideoLayout,
    params: DisplayParams,
    crop: (u32, u32),
    source_size: (u32, u32),
    vs_dual: bool,
    display_size: (f64, f64),
    config: Config,
    stretch: bool,
    last_revision: Option<u64>,
    pub crosshair: Option<yukines_desktop::osd::Crosshair>,
    video_epoch: u64,
    video_sequence: u64,
    pub counters: DisplayCounts,
    opacity: f32,
    premultiplied: bool,
    plan: Option<CanvasPlan>,
    limit: u32,
    last_present_opacity: f32,
}

impl DesktopView {
    pub fn new() -> Result<Self, String> {
        let context = PresentContext::new(false)?;
        let display = LiveDisplay::new(&context)?;
        let limit = context.device.limits().max_texture_dimension_2d;
        Ok(Self {
            surface: None,
            skin: None,
            context,
            display,
            layout: VideoLayout::compute(1, 1, NES_SIZE.0, NES_SIZE.1, 1.0, 0, false, false),
            params: DisplayParams::default(),
            crop: (0, 0),
            source_size: NES_SIZE,
            vs_dual: false,
            display_size: (f64::from(NES_SIZE.0), f64::from(NES_SIZE.1)),
            config: Config::default(),
            stretch: false,
            last_revision: None,
            crosshair: None,
            video_epoch: 0,
            video_sequence: 0,
            counters: DisplayCounts::default(),
            opacity: 1.0,
            premultiplied: false,
            plan: None,
            limit,
            last_present_opacity: 1.0,
        })
    }

    pub fn gpu_texture_limit(&self) -> u32 {
        self.limit
    }

    /// Probe hook: inject a small adapter limit to exercise the §4.2 guard.
    pub fn set_texture_limit_override(&mut self, limit: u32) {
        self.limit = limit;
    }

    pub fn premultiplied(&self) -> bool {
        self.premultiplied
    }

    pub fn last_present_opacity(&self) -> f32 {
        self.last_present_opacity
    }


    /// Test hook: re-runs the §4.2 canvas guard with an injected adapter limit.
    pub fn check_skin_limits(&self, skin: &LoadedSkin, scale: f64) -> Result<CanvasPlan, String> {
        manager::canvas_plan(
            skin.width,
            skin.height,
            skin.definition.viewport.width as u32,
            skin.definition.viewport.height as u32,
            scale,
            96,
            self.limit,
        )
    }

    pub fn normal(
        &mut self,
        target: RenderTarget,
        width: u32,
        height: u32,
        vsync: bool,
    ) -> Result<(), String> {
        // Release the surface before destroying the skin viewport it references.
        self.surface = None;
        self.skin = None;
        self.plan = None;
        self.attach_normal_surface(target, width, height, vsync)
    }

    /// Points the renderer at the ordinary game viewport while *keeping* the skin host alive,
    /// which is what the skin -> fullscreen round-trip needs.
    pub fn attach_normal_surface(
        &mut self,
        target: RenderTarget,
        width: u32,
        height: u32,
        vsync: bool,
    ) -> Result<(), String> {
        self.surface = None;
        self.premultiplied = false;
        self.opacity = 1.0;
        self.surface = Some(
            self.context
                .create_surface(target, width, height, false, vsync)?,
        );
        self.last_revision = None;
        Ok(())
    }

    pub fn install_skin(
        &mut self,
        skin: &LoadedSkin,
        cfg: &Config,
        tx: Sender<UiEvent>,
        pos: (i32, i32),
    ) -> Result<(), String> {
        self.install_skin_with(skin, cfg, tx, pos, SkinWindow::create)
    }

    pub(crate) fn install_skin_with(
        &mut self,
        skin: &LoadedSkin,
        cfg: &Config,
        tx: Sender<UiEvent>,
        pos: (i32, i32),
        create: impl FnOnce(SkinSpec, Sender<UiEvent>) -> Result<SkinWindow, String>,
    ) -> Result<(), String> {
        let d = &skin.definition;
        let scale = cfg
            .number("Scale", d.scale.default)
            .clamp(d.scale.min, d.scale.max);
        let opacity = cfg.number("Opacity", d.viewport.opacity).clamp(0.0, 1.0);
        // §4.2 canvas guard before any large allocation or swapchain creation.
        let plan = manager::canvas_plan(
            skin.width,
            skin.height,
            d.viewport.width as u32,
            d.viewport.height as u32,
            scale,
            96,
            self.limit,
        )?;
        let rect = |r: &yukines_desktop::skin::definition::SkinRect| RectI32 {
            x: r.x,
            y: r.y,
            w: r.width,
            h: r.height,
        };
        let host = create(
            SkinSpec {
                geometry: SkinGeometrySpec {
                    design_w: skin.width,
                    design_h: skin.height,
                    rgba: Arc::clone(&skin.rgba),
                    viewport_design: rect(&d.viewport.as_rect()),
                    menu_button_design: rect(&d.menu_button),
                    drag_regions_design: d.drag_regions.iter().map(rect).collect(),
                },
                skin_scale: scale,
                max_scale: d.scale.max,
                viewport_opacity: opacity,
                skin_opacity: cfg.number("SkinOpacity", 1.0).clamp(0.0, 1.0),
                pos_x: pos.0,
                pos_y: pos.1,
                max_texture_dim: self.limit,
            },
            tx,
        )?;
        host.set_always_on_top(cfg.always_on_top())?;
        // The host rounds the viewport corners independently, so size the swapchain from the
        // measured client rect rather than the pre-computed plan.
        let vp = host.viewport_rect_client();
        let surface = self.context.create_surface(
            host.render_target(),
            vp.w.max(1) as u32,
            vp.h.max(1) as u32,
            true,
            cfg.flag("VideoVSync", false),
        )?;
        self.premultiplied = surface.alpha_mode == wgpu::CompositeAlphaMode::PreMultiplied;
        self.surface = Some(surface);
        self.skin = Some(host);
        self.opacity = opacity as f32;
        self.plan = Some(plan);
        if let Some(host) = self.skin.as_mut() {
            let alpha = ViewportBlend::new(opacity as f32, self.premultiplied).window_alpha;
            host.set_viewport_window_alpha(alpha)?;
        }
        self.last_revision = None;
        Ok(())
    }

    pub fn skin_plan(&self) -> Option<CanvasPlan> {
        self.plan
    }

    pub fn set_skin_visuals(
        &mut self,
        scale: f64,
        viewport_opacity: f64,
        skin_opacity: f64,
    ) -> Result<(), String> {
        if let Some(host) = self.skin.as_mut() {
            let opacity = viewport_opacity.clamp(0.0, 1.0) as f32;
            let alpha = ViewportBlend::new(opacity, self.premultiplied).window_alpha;
            host.set_visuals(scale, viewport_opacity, skin_opacity, alpha)?;
            let rect = host.viewport_rect_client();
            if let Some(plan) = &mut self.plan {
                plan.viewport_w = rect.w;
                plan.viewport_h = rect.h;
            }
            // The menu can edit the hidden skin while fullscreen uses the normal view.
            if self.surface.as_ref().is_some_and(|s| s.target != host.render_target()) {
                return Ok(());
            }
            self.opacity = opacity;
            if let Some(surface) = &mut self.surface {
                self.context.configure_surface(
                    surface,
                    rect.w.max(1) as u32,
                    rect.h.max(1) as u32,
                    true,
                    self.config.flag("VideoVSync", false),
                )?;
            } else {
                let surface = self.context.create_surface(
                    host.render_target(),
                    rect.w.max(1) as u32,
                    rect.h.max(1) as u32,
                    true,
                    self.config.flag("VideoVSync", false),
                )?;
                self.premultiplied =
                    surface.alpha_mode == wgpu::CompositeAlphaMode::PreMultiplied;
                let new_alpha = ViewportBlend::new(self.opacity, self.premultiplied).window_alpha;
                if new_alpha != alpha {
                    host.set_viewport_window_alpha(new_alpha)?;
                }
                self.surface = Some(surface);
            }
            self.last_revision = None;
        }
        Ok(())
    }

    /// Re-creates the skin viewport swapchain after a fullscreen round-trip.
    pub fn restore_skin_surface(&mut self, cfg: &Config) -> Result<(), String> {
        let Some(host) = self.skin.as_ref() else {
            return Err("no active skin".to_string());
        };
        let rect = host.viewport_rect_client();
        let surface = self.context.create_surface(
            host.render_target(),
            rect.w as u32,
            rect.h as u32,
            true,
            cfg.flag("VideoVSync", false),
        )?;
        self.premultiplied = surface.alpha_mode == wgpu::CompositeAlphaMode::PreMultiplied;
        self.surface = Some(surface);
        self.opacity = cfg
            .number("Opacity", host.viewport_opacity())
            .clamp(0.0, 1.0) as f32;
        let alpha = ViewportBlend::new(self.opacity, self.premultiplied).window_alpha;
        if let Some(host) = self.skin.as_mut() {
            host.set_viewport_window_alpha(alpha)?;
        }
        self.last_revision = None;
        Ok(())
    }

    pub fn set_skin_visible(&mut self, visible: bool) {
        if let Some(host) = self.skin.as_mut() {
            host.set_visible(visible);
        }
    }

    pub fn resize(&mut self, width: u32, height: u32, vsync: bool) -> Result<(), String> {
        let Some(surface) = &mut self.surface else {
            return Err("display surface is not attached".to_string());
        };
        // Keep `surface` in place (marked `configured = false` on error) so `present()` skips
        // rendering while subsequent `resize()` / rollback calls can still reconfigure it.
        let skin_surface = self.skin.as_ref().is_some_and(|skin| skin.render_target() == surface.target);
        self.context.configure_surface(surface, width, height, skin_surface, vsync)?;
        self.last_revision = None;
        self.update_layout();
        Ok(())
    }

    pub fn settings(&mut self, cfg: &Config, stretch: bool) -> Result<(), String> {
        self.settings_at(cfg, stretch, &yukines_desktop::installation::Installation::current()?.data)
    }

    pub fn settings_at(&mut self, cfg: &Config, stretch: bool, dir: &Path) -> Result<(), String> {
        self.config = cfg.clone();
        self.stretch = stretch;
        self.update_layout();
        self.last_revision = None;
        self.shader_parameter_config(cfg, dir);
        self.display.shader(cfg.effective_shader(None), dir)
    }

    pub fn shader_parameter_config(&mut self, cfg: &Config, dir: &Path) {
        self.display.shader_parameter_config(cfg, dir);
    }

    pub fn preview_shader_parameters(
        &mut self,
        state: &yukines_desktop::ui::shader_parameters::ShaderParameterState,
    ) {
        if self.display.preview_shader_parameters(state) {
            self.last_revision = None;
        }
    }

    fn update_layout(&mut self) {
        let cfg = &self.config;
        let (width, height) = self
            .surface
            .as_ref()
            .map(|s| (s.width, s.height))
            .unwrap_or((1, 1));
        let overscan = if cfg.flag("OverscanCrop", false) {
            [
                ("OverscanTop", 8),
                ("OverscanBottom", 8),
                ("OverscanLeft", 8),
                ("OverscanRight", 9),
            ]
            .map(|(key, value)| cfg.int(key, value).max(0) as u32)
        } else {
            [0; 4]
        };
        let crop = FrameCrop::from_overscan(self.source_size, overscan);
        let aspect = match cfg.int("AspectRatio", 0) {
            1 => 8.0 / 7.0,
            2 => 5.0 / 4.0,
            3 => 11.0 / 8.0,
            _ => 1.0,
        };
        // Non-uniform oversampling (e.g., 512x240 composite video) keeps the logical
        // 256x240 display aspect while preserving full horizontal sample resolution.
        let screens = if self.vs_dual { 2.0 } else { 1.0 };
        let effective_aspect = aspect * screens
            * (f64::from(NES_SIZE.0) / f64::from(self.source_size.0.max(1)))
            * (f64::from(self.source_size.1.max(1)) / f64::from(NES_SIZE.1));
        let rotation = match cfg.int("Rotation", 0) {
            90 => 1,
            180 => 2,
            270 => 3,
            n @ 0..=3 => n as u32,
            _ => 0,
        };
        self.display_size =
            VideoLayout::display_size(crop.width, crop.height, effective_aspect, rotation);
        self.layout = VideoLayout::compute(
            width,
            height,
            crop.width,
            crop.height,
            effective_aspect,
            rotation,
            cfg.flag("FlipHorizontal", false),
            self.stretch,
        );
        self.crop = (crop.x, crop.y);
        let rect = self.layout.output_rect;
        self.params = DisplayParams {
            // The VS monitors are cropped separately before the GPU upload.
            source_rect: if self.vs_dual { [0.0, 0.0, 1.0, 1.0] } else { crop.uv(self.source_size) },
            viewport_origin: [rect.x as f32, rect.y as f32],
            output_size: [rect.w as f32, rect.h as f32],
            rotation,
            flip_horizontal: u32::from(self.layout.flip_horizontal),
            smooth_sampling: u32::from(cfg.flag("SmoothFilter", false)),
            opacity: 1.0,
        };
    }

    pub fn set_overlay(&mut self, overlay: Option<&Overlay>) -> Result<(), String> {
        self.last_revision = None;
        self.display.set_overlay(overlay)
    }

    pub fn update_spectrum(
        &mut self,
        spectrum: &[f32; yukines_desktop::nsf_screen::SPECTRUM_BAR_COUNT],
    ) {
        self.display.update_spectrum(spectrum);
    }

    /// Physical pixel size of the viewport layer (game + letterbox bars).
    pub fn target_size(&self) -> (u32, u32) {
        (self.layout.target_w, self.layout.target_h)
    }

    pub fn display_size(&self) -> (f64, f64) {
        self.display_size
    }

    pub fn present_mode(&self) -> Option<wgpu::PresentMode> {
        self.surface.as_ref().map(|surface| surface.present_mode)
    }

    pub fn pointer(&self, x: i32, y: i32) -> Option<(u16, u16)> {
        self.layout.client_to_nes(x, y).map(|(x, y)| {
            (
                if self.vs_dual {
                    (u32::from(x) % (self.layout.source_w / 2) + self.crop.0 / 2) as u16
                } else {
                    ((u32::from(x) + self.crop.0) * NES_SIZE.0 / self.source_size.0) as u16
                },
                ((u32::from(y) + self.crop.1) * NES_SIZE.1 / self.source_size.1) as u16,
            )
        })
    }

    pub fn render_target(&self) -> Option<RenderTarget> {
        self.surface.as_ref().map(|surface| surface.target)
    }

    pub fn reload_shader(&mut self) -> Result<(), String> {
        self.display.reload_shader()
    }

    pub fn take_shader_notice(&mut self) -> Option<SlangNotice> {
        self.display.take_shader_notice()
    }

    pub(crate) fn presented_video_sequence(&self) -> u64 {
        self.video_sequence
    }

    /// Captures the latest published video frame and synchronized OSD metadata
    /// under a single lock so overlay rasterization and presentation always
    /// correspond to the exact same emulated frame.
    pub fn snapshot_published(&self, worker: &SessionWorker) -> PresentSnapshot {
        let published = worker.published.lock().expect("published frame poisoned");
        PresentSnapshot {
            revision: published.revision,
            frame: (Some(published.revision) != self.last_revision)
                .then(|| published.frame.clone()),
            video_epoch: published.video_epoch,
            video_sequence: published.video_sequence,
            video_direction: published.video_direction,
            vs_dual: published.media.is_vs_dual
                && published.frame.size == (2 * NES_SIZE.0, NES_SIZE.1),
            seed: FrameStep::Simulation {
                count: published.video_count,
                fps: if published.media.target_fps > 0.0 {
                    published.media.target_fps as f32
                } else {
                    60.0
                },
                direction: if published.video_direction < 0 { -1 } else { 1 },
            },
            frame_count: published.frame_count,
            lag_count: published.lag_count,
            last_frame_lagged: published.last_frame_lagged,
            movie_osd: published.movie_osd,
            active_pads: published.active_pads,
            active_turbo: published.active_turbo,
            active_regular: published.active_regular,
            media_epoch: published.media_epoch,
            spectrum: published.spectrum,
            media: published.media.clone(),
        }
    }

    /// Returns whether the visible frame geometry changed.
    pub fn present(&mut self, worker: &SessionWorker, repeat: bool) -> Result<bool, String> {
        let snapshot = self.snapshot_published(worker);
        self.present_snapshot(snapshot, repeat)
    }

    /// Presents a previously captured [`PresentSnapshot`], returning whether
    /// the visible frame geometry changed.
    pub fn present_snapshot(
        &mut self,
        snapshot: PresentSnapshot,
        repeat: bool,
    ) -> Result<bool, String> {
        let ready = self.display.poll_shader()?;
        let PresentSnapshot {
            revision,
            frame,
            video_epoch: epoch,
            video_sequence: sequence,
            video_direction: direction,
            vs_dual,
            seed,
            ..
        } = snapshot;
        let previous_size = self.display_size;
        if let Some(frame) = frame.as_ref().filter(|frame| {
            self.source_size != frame.size || self.vs_dual != vs_dual
        }) {
            self.vs_dual = vs_dual;
            self.source_size = frame.size;
            self.update_layout();
        }
        if epoch != self.video_epoch {
            self.display.reset_history()?;
            self.video_epoch = epoch;
        }
        // FrameCount follows the core frame number. The history ring contains
        // only the forward or rewind steps actually submitted for presentation.
        let step = if direction == 0 || sequence == self.video_sequence {
            FrameStep::Redraw
        } else {
            seed
        };
        // set_overlay can invalidate a paused frame after the snapshot was
        // taken. Redraw immediately, without advancing temporal effects.
        let redraw = repeat || frame.is_some() || ready || self.last_revision.is_none();
        if redraw && self.render(frame.as_ref(), step, seed)? {
            self.last_revision = Some(revision);
            self.video_sequence = sequence;
        }
        Ok(self.display_size != previous_size)
    }

    /// Renders an explicit standard-size probe frame without the emulation thread.
    pub fn present_frame(&mut self, rgba: Option<&[u8]>) -> Result<(), String> {
        let frame = rgba.map(|pixels| RgbaFrame { size: NES_SIZE, pixels: pixels.into() });
        self.present_probe_frame(frame.as_ref(), rgba.is_some())
    }

    pub(crate) fn present_probe_frame(&mut self, frame: Option<&RgbaFrame>, advance: bool) -> Result<(), String> {
        self.display.poll_shader()?;
        if let Some(frame) = frame {
            self.vs_dual = false;
            self.source_size = frame.size;
            self.update_layout();
        }
        let seed = FrameStep::Advance(self.video_sequence as usize);
        let step = if advance { seed } else { FrameStep::Redraw };
        if self.render(frame, step, seed)? && advance {
            self.video_sequence += 1;
        }
        Ok(())
    }

    fn render(&mut self, frame: Option<&RgbaFrame>, step: FrameStep, seed: FrameStep) -> Result<bool, String> {
        let opacity = ViewportBlend::new(self.opacity, self.premultiplied).shader_opacity;
        let Some(surface) = self.surface.as_ref() else {
            return Ok(false);
        };
        let cropped;
        let frame = if let Some(raw) = frame.filter(|_| self.vs_dual) {
            cropped = raw.crop_vs_dual(FrameCrop {
                x: self.crop.0,
                y: self.crop.1,
                width: self.layout.source_w,
                height: self.layout.source_h,
            })?;
            Some(&cropped)
        } else {
            frame
        };
        let presented = self.display.present(
            surface,
            &self.layout,
            self.params,
            frame,
            step,
            seed,
            &mut self.counters,
            opacity,
            self.premultiplied,
            self.crosshair,
        )?;
        if presented {
            self.last_present_opacity = opacity;
        }
        Ok(presented)
    }

    /// Composed viewport layer (game + bars + OSD) for normal screenshots.
    pub fn capture(&self) -> Result<(u32, u32, Vec<u8>), String> {
        self.display.capture_rgba()
    }

    pub fn display(&self) -> &LiveDisplay {
        &self.display
    }
}
