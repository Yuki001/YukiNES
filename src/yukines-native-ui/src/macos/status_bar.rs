use super::{id, menu::MenuBarHost, mtm, ns, rect, window, GameView};
use crate::{sdl_host::SdlWindow, RectI32, UiEvent};
use objc2::{define_class, msg_send, rc::Retained, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSRect, NSSize};
use std::{rc::Rc, sync::mpsc::Sender};

// SDL paints its content view black. Draw a native background so the status
// labels follow both light and dark appearances, independently of the game.
define_class!(
    #[unsafe(super = NSView)]
    #[name = "YukiNESStatusBar"]
    #[thread_kind = MainThreadOnly]
    struct StatusBar;
    impl StatusBar {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            NSColor::windowBackgroundColor().setFill();
            NSBezierPath::fillRect(self.bounds());
            NSColor::separatorColor().setFill();
            let h = self.bounds().size.height;
            for field in self.subviews().iter().filter(|f| !f.isHidden()) {
                let x = field.frame().origin.x;
                if x > 0. {
                    NSBezierPath::fillRect(rect(x.floor(), h * 0.2, 1., h * 0.6));
                }
            }
        }
    }
);

/// A status row is measured in points. The surface and all pointer positions
/// are always in backing pixels, even when dragging between different screens.
pub struct NormalHost {
    game: Rc<GameView>,
    status: Retained<NSView>,
    fields: Vec<Retained<NSTextField>>,
    texts: Vec<String>,
    writes: u64,
    fullscreen: bool,
}

fn row_height() -> f64 {
    (NSFont::smallSystemFontSize() * 1.4).ceil() + 8.
}

pub(super) fn set_aspect(owner: &NSWindow, ratio: Option<f64>) {
    let Some(ratio) = ratio else { return };
    if let Some(content) = owner.contentView() {
        let h = content.bounds().size.height;
        if h > row_height() {
            owner.setContentAspectRatio(NSSize::new((h - row_height()) * ratio, h));
        }
    }
}

impl NormalHost {
    pub(crate) fn create(
        handle: isize,
        _menu: &MenuBarHost,
        tx: Sender<UiEvent>,
    ) -> Result<Self, String> {
        let owner = window(handle).ok_or("Missing SDL window")?;
        let game = GameView::new(&owner, tx)?;
        let status: Retained<StatusBar> = unsafe { msg_send![StatusBar::alloc(mtm()), init] };
        let status = status.into_super();
        status.setWantsLayer(true);
        game.container.addSubview(&status);
        let fields = (0..6)
            .map(|i| {
                let field = NSTextField::labelWithString(&ns(""), mtm());
                field.setFont(Some(&NSFont::systemFontOfSize(
                    NSFont::smallSystemFontSize(),
                )));
                field.setLineBreakMode(if i == 0 {
                    NSLineBreakMode::ByTruncatingMiddle
                } else {
                    NSLineBreakMode::ByTruncatingTail
                });
                if i == 4 {
                    field.setTextColor(Some(&NSColor::systemRedColor()));
                }
                field.setAlignment(NSTextAlignment::Center);
                status.addSubview(&field);
                field
            })
            .collect();
        let mut host = Self {
            game,
            status,
            fields,
            texts: Vec::new(),
            writes: 0,
            fullscreen: false,
        };
        host.sync_layout();
        Ok(host)
    }
    pub(crate) fn game_hwnd(&self) -> isize {
        self.game.handle()
    }
    pub(crate) fn status_hwnd(&self) -> isize {
        id(&*self.status)
    }
    pub fn status_write_count(&self) -> u64 {
        self.writes
    }

    pub fn set_status_segments(&mut self, texts: &[&str]) {
        if self.texts == texts {
            return;
        }
        self.texts = texts.iter().map(|s| s.to_string()).collect();
        for (field, text) in self.fields.iter().zip(texts) {
            let string = ns(text);
            field.setStringValue(&string);
            field.setToolTip(Some(&string));
        }
        self.writes += 1;
        self.arrange_status();
    }

    fn arrange_status(&self) {
        let bounds = self.status.bounds().size;
        let mut widths: Vec<_> = self
            .fields
            .iter()
            .map(|f| {
                if f.stringValue().is_empty() {
                    0.
                } else {
                    f.fittingSize().width.ceil() + 12.
                }
            })
            .collect();
        let fixed = widths[2..].iter().sum::<f64>();
        let remaining = (bounds.width - fixed).max(0.);
        widths[1] = widths[1].min(remaining * 0.55);
        widths[0] = remaining - widths[1];
        let scale = (bounds.width / widths.iter().sum::<f64>().max(1.)).min(1.);
        let mut x = 0.;
        for (field, w) in self.fields.iter().zip(widths) {
            let h = field.fittingSize().height.min(bounds.height);
            field.setFrame(rect(x, ((bounds.height - h) / 2.).floor(), w * scale, h));
            field.setHidden(w == 0.);
            x += w * scale;
        }
        self.status.setNeedsDisplay(true);
    }

    pub fn set_window_fullscreen(
        &mut self,
        window: &SdlWindow,
        fullscreen: bool,
        _menu: &MenuBarHost,
    ) -> Result<(), String> {
        if self.fullscreen != fullscreen || window.is_fullscreen() != fullscreen {
            self.game
                .window
                .setContentResizeIncrements(NSSize::new(1., 1.));
            window.set_fullscreen(fullscreen)?;
            unsafe {
                sdl3_sys::video::SDL_SyncWindow(window.raw);
            }
            self.fullscreen = window.is_fullscreen();
            if self.fullscreen != fullscreen {
                return Err("SDL did not complete the fullscreen transition".into());
            }
        }
        self.sync_layout();
        Ok(())
    }

    pub fn resize_game_area(&mut self, width: i32, height: i32, preset: bool) -> Option<RectI32> {
        let w = &self.game.window;
        if self.fullscreen || w.isMiniaturized() {
            return None;
        }
        let scale = self.game.scale();
        let size = NSSize::new(
            f64::from(width) / scale,
            f64::from(height) / scale + row_height(),
        );
        let mut frame = w.frameRectForContentRect(rect(0., 0., size.width, size.height));
        let old = w.frame();
        frame.origin.x = old.origin.x;
        frame.origin.y = old.origin.y + old.size.height - frame.size.height;
        if preset {
            if let Some(screen) = w.screen() {
                let work = screen.visibleFrame();
                let left = work.origin.x;
                let top = work.origin.y + work.size.height;
                frame.origin.x = frame
                    .origin
                    .x
                    .clamp(left, left + (work.size.width - frame.size.width).max(0.));
                let bottom = top - frame.size.height;
                frame.origin.y = frame.origin.y.clamp(work.origin.y.min(bottom), bottom);
            }
            // AppKit shortens titled windows to the visible screen, even for
            // setFrame:. Keep the requested pixel size for this resize only.
            // The previous aspect includes the status row at the old scale.
            let minimum = w.contentMinSize();
            w.setContentResizeIncrements(NSSize::new(1., 1.));
            w.setContentMinSize(size);
            w.setFrame_display(frame, true);
            w.setContentMinSize(minimum);
            w.setContentAspectRatio(size);
        } else {
            frame = w.constrainFrameRect_toScreen(frame, w.screen().as_deref());
            w.setFrame_display(frame, true);
        }
        Some(self.sync_layout().0)
    }

    pub fn game_to_client(&self, x: i32, y: i32) -> (i32, i32) {
        let scale = self.game.scale();
        ((x as f64 / scale).round() as i32, (y as f64 / scale).round() as i32)
    }

    pub fn sync_layout(&mut self) -> (RectI32, Option<RectI32>) {
        if !self.fullscreen {
            // Scale 1× must still fit a 256×240 (or rotated 240×256) drawable
            // when two backing pixels share a point on a Retina screen.
            let scale = self.game.scale();
            let min = NSSize::new(230. / scale, 120. / scale + row_height());
            if self.game.window.contentMinSize() != min {
                self.game.window.setContentMinSize(min);
            }
        }
        let bounds = self
            .game
            .window
            .contentView()
            .expect("SDL content view")
            .bounds()
            .size;
        let row = if self.fullscreen { 0. } else { row_height() };
        let h = (bounds.height - row).max(1.);
        self.game.view.setFrame(rect(0., row, bounds.width, h));
        self.status.setHidden(self.fullscreen);
        self.status.setFrame(rect(0., 0., bounds.width, row));
        self.arrange_status();
        let (width, height) = self.game.size();
        let status = (!self.fullscreen)
            .then(|| RectI32::new(0, height, width, (row * self.game.scale()).round() as i32));
        (RectI32::new(0, 0, width, height), status)
    }
}

impl Drop for NormalHost {
    fn drop(&mut self) {
        self.status.removeFromSuperview();
    }
}
