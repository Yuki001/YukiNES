//! SDL dispatches both Cocoa and SDL events. Only the two game windows are
//! input sources. AppKit editors and dialogs retain normal text key handling.
use super::{app, dialog, id, GameView, VIEWS};
use crate::{sdl_host::SdlApp, MouseBtn, UiEvent};
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSEvent, NSEventMask};
use sdl3_sys::{
    events::{SDL_Event, SDL_EventType},
    properties::SDL_GetPointerProperty,
    video::*,
};
use std::{
    cell::Cell,
    ptr::NonNull,
    rc::{Rc, Weak},
};

thread_local! {
    static PASSTHROUGH: Cell<bool> = const { Cell::new(false) };
    static RAW: Cell<bool> = const { Cell::new(false) };
    static MOTION: Cell<(f64, f64)> = const { Cell::new((0., 0.)) };
}

pub fn set_keyboard_passthrough(enabled: bool) {
    PASSTHROUGH.set(enabled);
}

/// Read native relative deltas without locking or warping the pointer. SDL
/// still supplies absolute coordinates for light guns, menus and skin hits.
#[derive(Default)]
pub struct RawMouse(Option<Retained<AnyObject>>);
impl RawMouse {
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), String> {
        if self.0.is_some() == enabled {
            return Ok(());
        }
        if enabled {
            let mask = NSEventMask::MouseMoved
                | NSEventMask::LeftMouseDragged
                | NSEventMask::RightMouseDragged
                | NSEventMask::OtherMouseDragged;
            let observe = block2::RcBlock::new(|event: NonNull<NSEvent>| {
                // AppKit owns this local event for the duration of the block.
                let e = unsafe { event.as_ref() };
                if e.window(super::mtm()).is_some_and(|w| w.isKeyWindow()) {
                    let (x, y) = MOTION.get();
                    MOTION.set((x + e.deltaX(), y + e.deltaY()));
                }
                event.as_ptr()
            });
            // Observe only events sent to this app. Return each one unchanged.
            self.0 = Some(
                unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &observe) }
                    .ok_or("Cannot observe relative mouse motion")?,
            );
        } else if let Some(token) = self.0.take() {
            // This is the active local monitor token, removed exactly once.
            unsafe { NSEvent::removeMonitor(&token) };
        }
        RAW.set(enabled);
        MOTION.set((0., 0.));
        Ok(())
    }
}
impl Drop for RawMouse {
    fn drop(&mut self) {
        let _ = self.set_enabled(false);
        super::platform::set_game_cursor_hidden(None);
    }
}

fn target(window_id: SDL_WindowID) -> Option<Rc<GameView>> {
    let handle = unsafe {
        let window = SDL_GetWindowFromID(window_id);
        if window.is_null() {
            return None;
        }
        SDL_GetPointerProperty(
            SDL_GetWindowProperties(window),
            SDL_PROP_WINDOW_COCOA_WINDOW_POINTER,
            std::ptr::null_mut(),
        ) as isize
    };
    VIEWS.with_borrow(|views| {
        views
            .values()
            .filter_map(Weak::upgrade)
            .find(|g| id(&*g.window) == handle)
    })
}

/// Called only for the corresponding member of the SDL event union.
pub(crate) unsafe fn mouse_event(kind: SDL_EventType, event: &SDL_Event, out: &mut Vec<UiEvent>) {
    let motion = kind == SDL_EventType::MOUSE_MOTION;
    let (window_id, x, y) = if motion {
        let m = event.motion;
        (m.windowID, m.x, m.y)
    } else {
        (event.button.windowID, event.button.x, event.button.y)
    };
    let Some(game) = target(window_id) else {
        return;
    };
    let (x, y) = (x as f64, y as f64);
    if !motion {
        if let Some(skin) = game.skin.borrow().as_ref() {
            let down = kind == SDL_EventType::MOUSE_BUTTON_DOWN;
            if skin.handle_button(
                x as i32,
                y as i32,
                event.button.button,
                down,
                RAW.get(),
                out,
            ) {
                return;
            }
        }
    }
    let frame = game.view.frame();
    let top = game
        .window
        .contentView()
        .map_or(0., |view| view.bounds().size.height)
        - frame.origin.y
        - frame.size.height;
    let x = ((x - frame.origin.x) * game.scale()).floor() as i32;
    let y = ((y - top) * game.scale()).floor() as i32;
    if motion {
        out.push(UiEvent::GameMouseMove { x, y });
        return;
    }
    let button = match event.button.button {
        1 => MouseBtn::Left,
        2 => MouseBtn::Middle,
        3 => MouseBtn::Right,
        _ => return,
    };
    if kind == SDL_EventType::MOUSE_BUTTON_DOWN {
        let (w, h) = game.size();
        if x >= 0 && x < w && y >= 0 && y < h {
            out.push(UiEvent::GameMouseDown { button, x, y });
        }
    } else {
        out.push(UiEvent::GameMouseUp { button, x, y });
    }
}

pub fn pump_once(sdl: &SdlApp, _active_dialog: Option<isize>, events: &mut Vec<UiEvent>) {
    sdl.pump_and_drain(events);
    let modal = dialog::modal_active();
    let focused = app().keyWindow().is_some_and(|win| {
        VIEWS.with_borrow(|views| {
            views
                .values()
                .filter_map(Weak::upgrade)
                .any(|g| g.window == win)
        })
    });
    if RAW.get() {
        let (x, y) = MOTION.take();
        if focused && !modal {
            MOTION.set((x.fract(), y.fract()));
            let (dx, dy) = (x as i32, y as i32);
            if dx != 0 || dy != 0 {
                events.push(UiEvent::GameMouseDelta { dx, dy });
            }
        }
    }
    events.retain(|event| match event {
        UiEvent::LogicalKey {
            keycode,
            modifiers,
            down,
            ..
        } => {
            if !focused || modal {
                return false;
            }
            // Command shortcuts go to AppKit. Always release keys held before
            // pressing Command, even if the modifier is released last.
            if *down && !PASSTHROUGH.get() && modifiers & 0xc00 != 0 {
                return *keycode == sdl3_sys::keycode::SDL_Keycode::LGUI.0
                    || *keycode == sdl3_sys::keycode::SDL_Keycode::RGUI.0;
            }
            true
        }
        UiEvent::GameMouseDown { .. }
        | UiEvent::GameMouseUp { .. }
        | UiEvent::GameMouseMove { .. }
        | UiEvent::SkinMenuRequested { .. }
        | UiEvent::OpenFile(_) => !modal,
        UiEvent::GameMouseDelta { .. } => focused && !modal,
        _ => true,
    });
}
