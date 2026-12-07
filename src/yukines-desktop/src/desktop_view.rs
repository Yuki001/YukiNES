use crate::emu_thread::session_worker::SessionWorker;
use crate::video::live_display::{DisplayCounts, LiveDisplay, Overlay};
use crate::video::readback::{DisplayParams, FilterMode};
use crate::video::wgpu_renderer::{ActiveSurface, PresentContext};
use crate::video::VideoLayout;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use yukines_desktop::config::Config;
use yukines_desktop::skin::definition::LoadedSkin;
use yukines_desktop::skin::manager::{self, CanvasPlan};
use yukines_desktop::video_frame::NES_SIZE;
use yukines_desktop::video_layout::FrameCrop;
use yukines_native_ui::win32::skin_host::{SkinCreateParams, SkinHostWindow};
use yukines_native_ui::{RectI32, SkinGeometrySpec, SkinHostMode, UiEvent};

pub struct DesktopView {
    surface: Option<ActiveSurface>,
    pub skin: Option<SkinHostWindow>,
    display: LiveDisplay,
    context: PresentContext,
    pub layout: VideoLayout,
    params: DisplayParams,
    crop: (u32, u32),
    source_size: (u32, u32),
    display_size: (f64, f64),
    config: Config,
    stretch: bool,
    last_revision: Option<u64>,
    pub counters: DisplayCounts,
    filter: FilterMode,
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
            display_size: (f64::from(NES_SIZE.0), f64::from(NES_SIZE.1)),
            config: Config::default(),
            stretch: false,
            last_revision: None,
            counters: DisplayCounts::default(),
            filter: FilterMode::None,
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
        hwnd: isize,
        width: u32,
        height: u32,
        vsync: bool,
    ) -> Result<(), String> {
        // Release the surface before destroying the skin viewport HWND it references.
        self.surface = None;
        self.skin = None;
        self.plan = None;
        self.attach_normal_surface(hwnd, width, height, vsync)
    }

    /// Points the renderer at the ordinary game child HWND while *keeping* the skin host alive,
    /// which is what the skin -> fullscreen round-trip needs.
    pub fn attach_normal_surface(
        &mut self,
        hwnd: isize,
        width: u32,
        height: u32,
        vsync: bool,
    ) -> Result<(), String> {
        self.surface = None;
        self.premultiplied = false;
        self.opacity = 1.0;
        self.surface = Some(
            self.context
                .create_surface_for_hwnd(hwnd, width, height, false, vsync)?,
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
        let host = SkinHostWindow::create(
            SkinCreateParams {
                mode: SkinHostMode::OptionBDualHostLayered,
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
        // The host rounds the viewport corners independently, so size the swapchain from the
        // measured client rect rather than the pre-computed plan.
        let vp = host.viewport_rect_client();
        let surface = self.context.create_surface_for_hwnd(
            host.render_surface_hwnd(),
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
            // Single opacity multiply: GPU when premultiplied, layered-window compositor otherwise.
            let alpha = if self.premultiplied {
                255
            } else {
                (opacity.max(0.01) * 255.0).round() as u8
            };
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
            self.opacity = viewport_opacity.clamp(0.0, 1.0) as f32;
            let alpha = if self.premultiplied {
                255
            } else {
                (self.opacity.max(0.01) * 255.0).round() as u8
            };
            host.set_visuals(scale, viewport_opacity, skin_opacity, alpha)?;
            let rect = host.viewport_rect_client();
            if let Some(plan) = &mut self.plan {
                plan.viewport_w = rect.w;
                plan.viewport_h = rect.h;
            }
            if let Some(surface) = &mut self.surface {
                self.context.configure_surface(
                    surface,
                    rect.w.max(1) as u32,
                    rect.h.max(1) as u32,
                    true,
                    false,
                )?;
            } else {
                let surface = self.context.create_surface_for_hwnd(
                    host.render_surface_hwnd(),
                    rect.w.max(1) as u32,
                    rect.h.max(1) as u32,
                    true,
                    false,
                )?;
                self.premultiplied =
                    surface.alpha_mode == wgpu::CompositeAlphaMode::PreMultiplied;
                let new_alpha = if self.premultiplied {
                    255
                } else {
                    (self.opacity.max(0.01) * 255.0).round() as u8
                };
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
        let surface = self.context.create_surface_for_hwnd(
            host.render_surface_hwnd(),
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
        let alpha = if self.premultiplied {
            255
        } else {
            (self.opacity.max(0.01) * 255.0).round() as u8
        };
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
        self.context
            .configure_surface(surface, width, height, self.skin.is_some(), vsync)?;
        self.last_revision = None;
        self.update_layout();
        Ok(())
    }

    pub fn settings(&mut self, cfg: &Config, stretch: bool) -> Result<(), String> {
        self.config = cfg.clone();
        self.stretch = stretch;
        self.update_layout();
        self.filter = filter(cfg);
        self.last_revision = None;
        self.display.shader(
            cfg.text("PresentationShader", "display.wgsl"),
            cfg.text("CustomShaderPath", ""),
        )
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
        let rotation = match cfg.int("Rotation", 0) {
            90 => 1,
            180 => 2,
            270 => 3,
            n @ 0..=3 => n as u32,
            _ => 0,
        };
        self.display_size = VideoLayout::display_size(crop.width, crop.height, aspect, rotation);
        self.layout = VideoLayout::compute(
            width,
            height,
            crop.width,
            crop.height,
            aspect,
            rotation,
            cfg.flag("FlipHorizontal", false),
            self.stretch,
        );
        self.crop = (crop.x, crop.y);
        let rect = self.layout.output_rect;
        self.params = DisplayParams {
            source_rect: crop.uv(self.source_size),
            viewport_origin: [rect.x as f32, rect.y as f32],
            output_size: [rect.w as f32, rect.h as f32],
            rotation,
            flip_horizontal: u32::from(self.layout.flip_horizontal),
            smooth_sampling: u32::from(cfg.flag("SmoothFilter", false)),
            opacity: 1.0,
        };
    }

    pub fn set_overlay(&mut self, overlay: Option<&Overlay>) -> Result<(), String> {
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
                ((u32::from(x) + self.crop.0) * NES_SIZE.0 / self.source_size.0) as u16,
                ((u32::from(y) + self.crop.1) * NES_SIZE.1 / self.source_size.1) as u16,
            )
        })
    }

    /// Returns whether the visible frame geometry changed.
    pub fn present(&mut self, worker: &SessionWorker, repeat: bool) -> Result<bool, String> {
        let (revision, frame) = {
            let published = worker.published.lock().expect("published frame poisoned");
            (
                published.revision,
                (Some(published.revision) != self.last_revision).then(|| published.frame.clone()),
            )
        };
        let previous_size = self.display_size;
        if let Some(frame) = frame.as_ref().filter(|frame| self.source_size != frame.size) {
            self.source_size = frame.size;
            self.update_layout();
        }
        if (repeat || frame.is_some())
            && self.render(frame.as_ref().map(|frame| (frame.size, &*frame.pixels)))?
        {
            self.last_revision = Some(revision);
        }
        Ok(self.display_size != previous_size)
    }

    /// Renders an explicit standard-size probe frame without the emulation thread.
    pub fn present_frame(&mut self, rgba: Option<&[u8]>) -> Result<(), String> {
        self.render(rgba.map(|pixels| (NES_SIZE, pixels)))?;
        Ok(())
    }

    fn render(&mut self, frame: Option<((u32, u32), &[u8])>) -> Result<bool, String> {
        let opacity = if self.premultiplied {
            self.opacity
        } else {
            1.0
        };
        let Some(surface) = self.surface.as_ref() else {
            return Ok(false);
        };
        let presented = self.display.present(
            surface,
            &self.layout,
            self.params,
            self.filter,
            frame,
            &mut self.counters,
            opacity,
            self.premultiplied,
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

pub fn filter(cfg: &Config) -> FilterMode {
    match cfg.int("FilterMode", 0) {
        1 => FilterMode::Scale2x,
        2 => FilterMode::Hq2x,
        3 => FilterMode::Xbrz,
        _ => FilterMode::None,
    }
}
