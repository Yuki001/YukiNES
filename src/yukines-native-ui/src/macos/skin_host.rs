//! One transparent SDL window contains the PNG artwork and a separate Metal
//! game view. SDL copies the alpha mask for cross-application click-through.
use super::{id, mtm, rect, text_layer::rgba_bitmap, window, GameView};
use crate::{
    sdl_host::{SdlWindow, SdlWindowOptions},
    skin::SkinSpec, RectI32, SkinGeometrySpec, SkinHitResult, UiEvent,
};
use objc2::{define_class, msg_send, rc::Retained, DefinedClass, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::NSPoint;
use objc2_quartz_core::{CALayer, CATransaction};
use sdl3_sys::{
    pixels::SDL_PIXELFORMAT_RGBA32,
    surface::{SDL_CreateSurfaceFrom, SDL_DestroySurface},
    video::SDL_SetWindowShape,
};
use std::{cell::Cell, rc::Rc, sync::mpsc::Sender};

define_class!(
    #[unsafe(super = NSView)]
    #[name = "YukiNESArtwork"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Rc<SkinInput>]
    struct Artwork;
    impl Artwork {
        // Choose the drag target on mouse-down, even with no preceding hover.
        // AppKit keeps sending the drag to that view until the button is up.
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            // hitTest: receives points in SDL's unflipped content view.
            let frame = self.frame();
            let x = (point.x - frame.origin.x).floor() as i32;
            let y = (frame.origin.y + frame.size.height - point.y).floor() as i32;
            let view: &NSView = self;
            (self.ivars().hit(x, y) == SkinHitResult::Drag).then(|| view.retain())
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn down(&self, event: &NSEvent) {
            self.ivars().anchor.set(Some(event.locationInWindow()));
        }

        #[unsafe(method(mouseDragged:))]
        fn dragged(&self, event: &NSEvent) {
            self.follow_cursor(event);
        }

        #[unsafe(method(mouseUp:))]
        fn up(&self, event: &NSEvent) {
            self.follow_cursor(event);
            self.ivars().anchor.set(None);
        }

        // Use the native release point since SDL hasn't tracked this artwork click.
        #[unsafe(method(rightMouseDown:))]
        fn right_down(&self, _event: &NSEvent) {
            self.ivars().right_pressed.set(true);
        }
        #[unsafe(method(rightMouseUp:))]
        fn right_up(&self, event: &NSEvent) {
            let input = self.ivars();
            if input.right_pressed.take() {
                let p = event.locationInWindow();
                let _ = input.tx.send(UiEvent::SkinMenuRequested {
                    client_x: p.x.floor() as i32,
                    client_y: (self.frame().size.height - p.y).floor() as i32,
                });
            }
        }
    }
);

impl Artwork {
    fn follow_cursor(&self, event: &NSEvent) {
        if let (Some(anchor), Some(window)) = (self.ivars().anchor.get(), self.window()) {
            // The artwork and Metal viewport share a borderless window.
            // Preserve the grab point in AppKit points across DPI changes.
            let p = window.convertPointToScreen(event.locationInWindow());
            let scale = window.backingScaleFactor();
            let align = |v: f64| (v * scale).round() / scale;
            window.setFrameOrigin(NSPoint::new(align(p.x - anchor.x), align(p.y - anchor.y)));
        }
    }
}

pub(super) struct SkinInput {
    geometry: SkinGeometrySpec,
    tx: Sender<UiEvent>,
    size: Cell<(i32, i32)>,
    opacity: Cell<f64>,
    anchor: Cell<Option<NSPoint>>,
    menu_pressed: Cell<bool>,
    right_pressed: Cell<bool>,
}

impl SkinInput {
    fn scaled(&self, r: RectI32) -> RectI32 {
        let (w, h) = self.size.get();
        let sx = |x: i32| (x as f64 * w as f64 / self.geometry.design_w as f64).round() as i32;
        let sy = |y: i32| (y as f64 * h as f64 / self.geometry.design_h as f64).round() as i32;
        RectI32::new(
            sx(r.x),
            sy(r.y),
            (sx(r.right()) - sx(r.x)).max(1),
            (sy(r.bottom()) - sy(r.y)).max(1),
        )
    }

    pub(super) fn menu_rect(&self) -> RectI32 {
        self.scaled(self.geometry.menu_button_design)
    }

    pub(super) fn handle_button(
        &self,
        x: i32,
        y: i32,
        button: u8,
        down: bool,
        mouse_device: bool,
        out: &mut Vec<UiEvent>,
    ) -> bool {
        let menu = self.menu_rect();
        let on_button = menu.contains(x, y);
        // Open on release. Moving out of the button before release cancels
        // the action. A connected emulated mouse owns the viewport right click.
        match button {
            1 if down => {
                self.menu_pressed.set(on_button);
                on_button
            }
            1 if self.menu_pressed.take() => {
                if on_button {
                    out.push(UiEvent::SkinMenuRequested {
                        client_x: menu.x,
                        client_y: menu.bottom(),
                    });
                }
                true
            }
            3 if down => {
                let game =
                    mouse_device && self.scaled(self.geometry.viewport_design).contains(x, y);
                self.right_pressed.set(!game);
                !game
            }
            3 if self.right_pressed.take() => {
                out.push(UiEvent::SkinMenuRequested {
                    client_x: x,
                    client_y: y,
                });
                true
            }
            _ => false,
        }
    }

    fn hit(&self, x: i32, y: i32) -> SkinHitResult {
        let (w, h) = self.size.get();
        self.geometry.hit_test(x, y, w, h, self.opacity.get())
    }
}

pub struct SkinHostWindow {
    game: Rc<GameView>,
    art: Retained<NSView>,
    bezel: Retained<CALayer>,
    pixels: Retained<CALayer>,
    input: Rc<SkinInput>,
    window: SdlWindow,
    scale: f64,
    limit: u32,
    max_scale: f64,
    alpha: u8,
    visible: bool,
    updates: u64,
}

impl SkinHostWindow {
    pub fn create(params: SkinSpec, tx: Sender<UiEvent>) -> Result<Self, String> {
        let mut host = Self::create_hidden(params, tx)?;
        host.set_visible(true);
        Ok(host)
    }

    pub(crate) fn create_hidden(params: SkinSpec, tx: Sender<UiEvent>) -> Result<Self, String> {
        let g = params.geometry;
        let artwork = rgba_bitmap(g.design_w, g.design_h, &g.rgba)?
            .CGImage()
            .ok_or("Cannot create skin image")?;
        let window_sdl = SdlWindow::create_window(SdlWindowOptions {
            title: "YukiNES",
            width: g.design_w as _,
            height: g.design_h as _,
            resizable: false,
            hidden: true,
            transparent: true,
            borderless: true,
        })?;
        let w = window_sdl
            .native_handle()
            .and_then(window)
            .ok_or("Missing skin window")?;
        w.setOpaque(false);
        w.setAnimationBehavior(NSWindowAnimationBehavior::None);
        w.setHasShadow(false);
        w.setBackgroundColor(Some(&NSColor::clearColor()));
        let input = Rc::new(SkinInput {
            geometry: g,
            tx,
            size: Cell::default(),
            opacity: Cell::new(-1.),
            anchor: Cell::default(),
            menu_pressed: Cell::default(),
            right_pressed: Cell::default(),
        });
        let game = GameView::new(&w, input.tx.clone())?;
        let this = Artwork::alloc(mtm()).set_ivars(input.clone());
        let artwork_view: Retained<Artwork> =
            unsafe { msg_send![super(this), initWithFrame:game.container.bounds()] };
        let art = artwork_view.into_super();
        // Keep the PNG as one immutable image. Moving the window must never
        // redraw tiles or change the relative position of the two surfaces.
        let layer = CALayer::new();
        layer.setMasksToBounds(true);
        layer.setAllowsGroupOpacity(true);
        let bezel = CALayer::new();
        bezel.setBorderColor(Some(&NSColor::blackColor().CGColor()));
        let pixels = CALayer::new();
        // CALayer accepts and retains CGImage as its contents.
        unsafe { pixels.setContents(Some((**artwork).as_ref())) };
        layer.addSublayer(&bezel);
        layer.addSublayer(&pixels);
        art.setLayer(Some(&layer));
        art.setWantsLayer(true);
        game.container.addSubview_positioned_relativeTo(
            &art, NSWindowOrderingMode::Below, Some(&game.view),
        );
        game.skin.replace(Some(input.clone()));
        let mut host = Self {
            game,
            art,
            bezel,
            pixels,
            input,
            window: window_sdl,
            scale: 0.,
            limit: params.max_texture_dim,
            max_scale: params.max_scale,
            alpha: 255,
            visible: false,
            updates: 0,
        };
        host.window.set_position(params.pos_x, params.pos_y);
        host.set_visuals(
            params.skin_scale,
            params.viewport_opacity,
            params.skin_opacity,
            255,
        )?;
        Ok(host)
    }

    pub(super) fn artwork_view(&self) -> &NSView {
        &self.art
    }

    fn update_shape(&mut self) -> Result<(), String> {
        let g = &self.input.geometry;
        let (w, h) = (g.design_w as i32, g.design_h as i32);
        let mut pixels = (*g.rgba).clone();
        for region in [
            Some(g.menu_button_design),
            (self.input.opacity.get() > 0.).then_some(g.viewport_design),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(r) = region.intersect(RectI32::new(0, 0, w, h)) {
                for y in r.y..r.bottom() {
                    for x in r.x..r.right() {
                        pixels[((y * w + x) * 4 + 3) as usize] = 255;
                    }
                }
            }
        }
        // SDL_SetWindowShape copies the complete surface before returning.
        unsafe {
            let mask = SDL_CreateSurfaceFrom(
                w,
                h,
                SDL_PIXELFORMAT_RGBA32,
                pixels.as_mut_ptr().cast(),
                w * 4,
            );
            if mask.is_null() {
                return Err("Cannot allocate skin hit mask".into());
            }
            let ok = SDL_SetWindowShape(self.window.raw, mask);
            SDL_DestroySurface(mask);
            if !ok {
                return Err("Cannot set SDL skin shape".into());
            }
        }
        self.updates += 1;
        Ok(())
    }

    pub fn set_visuals(
        &mut self,
        scale: f64,
        opacity: f64,
        skin_opacity: f64,
        alpha: u8,
    ) -> Result<(), String> {
        if !scale.is_finite() || scale <= 0. || scale > self.max_scale {
            return Err("Invalid skin scale".into());
        }
        let g = &self.input.geometry;
        let (w, h) = (
            (g.design_w as f64 * scale).round() as i32,
            (g.design_h as f64 * scale).round() as i32,
        );
        if w <= 0 || h <= 0 || (w.max(h) as f64 * self.game.scale()) > f64::from(self.limit) {
            return Err(format!(
                "Skin exceeds the Metal texture limit {}",
                self.limit
            ));
        }
        if self.input.size.replace((w, h)) != (w, h) {
            self.window.set_size(w, h);
        }
        self.scale = scale;
        let vp = self.input.scaled(g.viewport_design);
        let viewport = rect(
            vp.x.into(),
            (h - vp.bottom()).into(),
            vp.w.into(),
            vp.h.into(),
        );
        // Back both sides of the antialiased aperture with two physical
        // pixels of black. The transparent center, input and Metal geometry
        // remain independent of the bezel, including on Retina displays.
        let margin = 2. / self.game.scale();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.game.view.setFrame(viewport);
        self.art.setFrame(rect(0., 0., w.into(), h.into()));
        self.pixels.setFrame(self.art.bounds());
        self.bezel.setFrame(rect(
            viewport.origin.x - margin,
            viewport.origin.y - margin,
            viewport.size.width + margin * 2.,
            viewport.size.height + margin * 2.,
        ));
        self.bezel.setBorderWidth(margin * 2.);
        self.art.setAlphaValue(skin_opacity.clamp(0., 1.));
        CATransaction::commit();
        let old = self.input.opacity.replace(opacity);
        if old < 0. || (old > 0.) != (opacity > 0.) {
            self.update_shape()?;
        }
        self.set_viewport_window_alpha(alpha)
    }

    pub fn set_viewport_window_alpha(&mut self, alpha: u8) -> Result<(), String> {
        self.alpha = alpha;
        self.game
            .view
            .setAlphaValue(if self.viewport_opacity() > 0. {
                alpha as f64 / 255.
            } else {
                0.
            });
        Ok(())
    }
    pub fn set_always_on_top(&self, enabled: bool) -> Result<(), String> {
        self.window.set_always_on_top(enabled)
    }
    pub fn set_visible(&mut self, visible: bool) {
        if visible != self.visible {
            super::pump::host_changed();
        }
        self.visible = visible;
        if visible {
            self.window.show();
            self.game.window.makeKeyAndOrderFront(None);
        } else {
            self.input.anchor.set(None);
            self.window.hide();
        }
    }
    pub fn is_visible(&self) -> bool {
        self.visible && self.game.window.isVisible()
    }
    pub fn scale(&self) -> f64 {
        self.scale
    }
    pub fn viewport_opacity(&self) -> f64 {
        self.input.opacity.get()
    }
    pub fn skin_opacity(&self) -> f64 {
        self.art.alphaValue()
    }
    pub fn viewport_window_alpha(&self) -> u8 {
        self.alpha
    }
    pub fn layered_update_count(&self) -> u64 {
        self.updates
    }
    pub(crate) fn window_id(&self) -> u32 {
        self.window.window_id()
    }
    pub(crate) fn artwork_hwnd(&self) -> isize {
        id(&*self.game.window)
    }
    pub fn artwork_position(&self) -> (i32, i32) {
        self.window.position()
    }
    pub(crate) fn render_surface_hwnd(&self) -> isize {
        self.game.handle()
    }
    /// Window input coordinates are points, render targets are backing pixels.
    pub fn input_scale(&self) -> f64 {
        self.scale
    }
    pub fn artwork_size(&self) -> (i32, i32) {
        self.window.size()
    }
    pub fn move_to(&self, x: i32, y: i32) -> bool {
        self.window.set_position(x, y);
        self.artwork_position() == (x, y)
    }
    pub fn viewport_position(&self) -> (i32, i32) {
        let (x, y) = self.artwork_position();
        let frame = self.game.view.frame();
        let top = self.art.frame().size.height - frame.origin.y - frame.size.height;
        (x + frame.origin.x.round() as i32, y + top.round() as i32)
    }
    pub fn viewport_input_rect(&self) -> RectI32 {
        self.input.scaled(self.input.geometry.viewport_design)
    }
    pub fn viewport_rect_client(&self) -> RectI32 {
        let vp = self.viewport_input_rect();
        let scale = self.game.scale();
        let (w, h) = self.game.size();
        RectI32::new(
            (vp.x as f64 * scale).round() as i32,
            (vp.y as f64 * scale).round() as i32,
            w,
            h,
        )
    }
    pub fn hit_test(&self, x: i32, y: i32) -> SkinHitResult {
        self.input.hit(x, y)
    }
    pub fn menu_button_rect_client(&self) -> RectI32 {
        self.input.menu_rect()
    }
}

impl Drop for SkinHostWindow {
    fn drop(&mut self) {
        self.art.removeFromSuperview();
    }
}
