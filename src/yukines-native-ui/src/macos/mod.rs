//! SDL owns the application, windows and event loop. AppKit supplies the native
//! menu, controls and views hosted inside the SDL Cocoa windows.
pub mod controls;
pub mod dialog;
mod file_drop;
pub mod frame_deadline;
pub mod menu;
pub mod platform;
#[doc(hidden)]
pub mod probe;
pub mod pump;
pub mod skin_host;
pub mod status_bar;
pub mod subclass;
pub mod text_layer;

use dispatch2::MainThreadBound;
use objc2::{define_class, msg_send, rc::Retained, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSFloatingWindowLevel, NSNormalWindowLevel, NSView, NSWindow,
    NSWindowOrderingMode,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{CALayer, CAMetalLayer};
use raw_window_handle::{
    AppKitWindowHandle, DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle,
    RawWindowHandle, WindowHandle,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("AppKit requires the main thread")
}

pub(crate) fn prepare_sdl() -> Result<(), String> {
    use sdl3_sys::hints::*;
    MainThreadMarker::new().ok_or("Start the SDL desktop on the main thread")?;
    // The host switches between a normal and a skin window synchronously.
    // A Spaces animation would leave SDL's focus and drawable size in flight.
    unsafe {
        SDL_SetHint(SDL_HINT_VIDEO_MAC_FULLSCREEN_SPACES, c"0".as_ptr());
        SDL_SetHint(SDL_HINT_MAC_PRESS_AND_HOLD, c"0".as_ptr());
        SDL_SetHint(SDL_HINT_MAC_OPTION_AS_ALT, c"both".as_ptr());
        SDL_SetHint(SDL_HINT_MAC_CTRL_CLICK_EMULATE_RIGHT_CLICK, c"0".as_ptr());
    }
    Ok(())
}

fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn app() -> Retained<NSApplication> {
    NSApplication::sharedApplication(mtm())
}

fn id<T>(obj: &T) -> isize {
    std::ptr::from_ref(obj) as isize
}

// Resolve opaque identifiers against live objects. Never dereference a handle
// passed back by desktop code (a window may already have closed).
fn window(handle: isize) -> Option<Retained<NSWindow>> {
    app().windows().iter().find(|w| id(&**w) == handle)
}

thread_local! {
    static VIEWS: RefCell<HashMap<isize, Weak<GameView>>> = RefCell::default();
}

// Keep the Metal layer transparent to input. The parent handles file drops
// and passes mouse events on to SDL's Cocoa content view.
define_class!(
    #[unsafe(super = NSView)]
    #[name = "YukiNESGameView"]
    #[thread_kind = MainThreadOnly]
    struct Canvas;
    impl Canvas {
        // Reuse one drawable layer when wgpu surfaces are reattached after
        // switching between the normal window, skins and fullscreen.
        #[unsafe(method_id(makeBackingLayer))]
        fn backing_layer(&self) -> Retained<CALayer> {
            CAMetalLayer::new().into_super()
        }

        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> Option<Retained<NSView>> {
            None
        }
    }
);

struct GameView {
    view: Retained<NSView>,
    container: Retained<NSView>,
    window: Retained<NSWindow>,
    skin: RefCell<Option<Rc<skin_host::SkinInput>>>,
}

impl GameView {
    fn new(
        window: &NSWindow,
        tx: std::sync::mpsc::Sender<crate::UiEvent>,
    ) -> Result<Rc<Self>, String> {
        let container = file_drop::attach(window, tx)?;
        let canvas: Retained<Canvas> =
            unsafe { msg_send![Canvas::alloc(mtm()), initWithFrame: container.bounds()] };
        let view = canvas.into_super();
        view.setWantsLayer(true);
        container.addSubview(&view);
        let target = Rc::new(Self {
            view,
            container,
            skin: RefCell::default(),
            window: objc2::Message::retain(window),
        });
        VIEWS.with_borrow_mut(|views| views.insert(target.handle(), Rc::downgrade(&target)));
        Ok(target)
    }

    fn handle(&self) -> isize {
        id(&*self.view)
    }

    fn lookup(handle: isize) -> Option<Rc<Self>> {
        VIEWS.with_borrow(|views| views.get(&handle)?.upgrade())
    }

    fn scale(&self) -> f64 {
        self.window.backingScaleFactor()
    }

    fn size(&self) -> (i32, i32) {
        let size = self.view.convertRectToBacking(self.view.bounds()).size;
        (
            size.width.round().max(1.) as i32,
            size.height.round().max(1.) as i32,
        )
    }

    fn pointer(&self) -> (i32, i32) {
        let p = self
            .view
            .convertPoint_fromView(self.window.mouseLocationOutsideOfEventStream(), None);
        let scale = self.scale();
        (
            (p.x * scale).floor() as i32,
            ((self.view.bounds().size.height - p.y) * scale).floor() as i32,
        )
    }
}

impl Drop for GameView {
    fn drop(&mut self) {
        VIEWS.with_borrow_mut(|views| views.remove(&self.handle()));
        self.container.removeFromSuperview();
    }
}

/// wgpu retains this token for the lifetime of its surface. AppKit objects
/// are accessed and finally released only on their owning thread.
pub struct SurfaceHostHandle(MainThreadBound<Retained<NSView>>);

impl SurfaceHostHandle {
    pub fn from_hwnd(handle: isize) -> Option<Self> {
        let game = GameView::lookup(handle)?;
        Some(Self(MainThreadBound::new(game.view.clone(), mtm())))
    }
}

impl HasWindowHandle for SurfaceHostHandle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let thread = MainThreadMarker::new().ok_or(HandleError::Unavailable)?;
        let ptr = NonNull::from(&**self.0.get(thread)).cast();
        // The retained NSView outlives this borrow.
        unsafe {
            Ok(WindowHandle::borrow_raw(RawWindowHandle::AppKit(
                AppKitWindowHandle::new(ptr),
            )))
        }
    }
}

impl HasDisplayHandle for SurfaceHostHandle {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::appkit())
    }
}

pub fn bring_to_front(handle: isize, topmost: bool) {
    if let Some(w) = window(handle) {
        if topmost {
            w.setLevel(NSFloatingWindowLevel);
        }
        w.makeKeyAndOrderFront(None);
    }
}

pub fn set_topmost(handle: isize, enabled: bool) -> Result<(), String> {
    let w = window(handle).ok_or("Window already closed")?;
    w.setLevel(if enabled {
        NSFloatingWindowLevel
    } else {
        NSNormalWindowLevel
    });
    Ok(())
}

fn detach(w: &NSWindow) {
    if let Some(parent) = w.parentWindow() {
        parent.removeChildWindow(w);
    }
}

pub fn set_popup_owner(handle: isize, owner: isize) {
    if let Some(w) = window(handle) {
        detach(&w);
        if let Some(parent) = window(owner).filter(|p| *p != w) {
            // Both windows remain retained by their hosts until detached.
            unsafe {
                parent.addChildWindow_ordered(&w, NSWindowOrderingMode::Above);
            }
        }
    }
}

pub fn set_clipboard_text(text: &str) {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    unsafe {
        board.setString_forType(&ns(text), NSPasteboardTypeString);
    }
}

pub use text_layer::measure_text_width;
