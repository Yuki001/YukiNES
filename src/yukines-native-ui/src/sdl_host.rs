use crate::UiEvent;
use sdl3_sys::events::*;
use sdl3_sys::hints::{SDL_SetHint, SDL_HINT_WINDOWS_ENABLE_MESSAGELOOP};
use sdl3_sys::init::{SDL_Init, SDL_QuitSubSystem, SDL_INIT_EVENTS, SDL_INIT_VIDEO};
use sdl3_sys::keyboard::SDL_GetKeyboardFocus;
use sdl3_sys::properties::SDL_GetPointerProperty;
use sdl3_sys::timer::SDL_DelayPrecise;
use sdl3_sys::video::{
    SDL_CreateWindow, SDL_DestroyWindow, SDL_GetWindowFlags, SDL_GetWindowID,
    SDL_GetWindowPosition, SDL_GetWindowProperties, SDL_GetWindowSize,
    SDL_GetWindowSizeInPixels, SDL_HideWindow, SDL_SetWindowAlwaysOnTop, SDL_SetWindowFullscreen,
    SDL_SetWindowPosition,
    SDL_SetWindowSize, SDL_ShowWindow, SDL_Window, SDL_WindowFlags,
    SDL_PROP_WINDOW_WIN32_HWND_POINTER, SDL_WINDOW_HIDDEN, SDL_WINDOW_RESIZABLE,
};
use std::ffi::{c_void, CString};

pub struct SdlApp {
    _private: (),
}

impl SdlApp {
    /// Initialize SDL3 with `SDL_HINT_WINDOWS_ENABLE_MESSAGELOOP = "0"` so Win32 owns the single pump.
    pub fn init() -> Result<Self, String> {
        unsafe {
            let zero = c"0".as_ptr();
            if !SDL_SetHint(SDL_HINT_WINDOWS_ENABLE_MESSAGELOOP, zero) {
                return Err("Failed to set SDL_HINT_WINDOWS_ENABLE_MESSAGELOOP=0".to_string());
            }
            if !SDL_Init(SDL_INIT_VIDEO | SDL_INIT_EVENTS) {
                return Err("SDL_Init(SDL_INIT_VIDEO | SDL_INIT_EVENTS) failed".to_string());
            }
        }
        Ok(Self { _private: () })
    }

    pub fn pump_and_drain(&self, out: &mut Vec<UiEvent>) {
        unsafe {
            SDL_PumpEvents();
            let mut ev = SDL_Event::default();
            while SDL_PollEvent(&mut ev) {
                let et = SDL_EventType(ev.r#type);
                match et {
                    SDL_EventType::QUIT => out.push(UiEvent::QuitRequested),
                    SDL_EventType::WINDOW_CLOSE_REQUESTED => out.push(UiEvent::CloseRequested),
                    SDL_EventType::WINDOW_RESIZED | SDL_EventType::WINDOW_PIXEL_SIZE_CHANGED => {
                        out.push(UiEvent::WindowResized {
                            width: ev.window.data1.max(0) as u32,
                            height: ev.window.data2.max(0) as u32,
                        });
                    }
                    SDL_EventType::WINDOW_FOCUS_GAINED => out.push(UiEvent::FocusGained),
                    SDL_EventType::WINDOW_FOCUS_LOST => out.push(UiEvent::FocusLost),
                    SDL_EventType::AUDIO_DEVICE_ADDED | SDL_EventType::AUDIO_DEVICE_REMOVED if !ev.adevice.recording => out.push(UiEvent::AudioDeviceChanged),
                    SDL_EventType::KEY_DOWN | SDL_EventType::KEY_UP => {
                        let down = et == SDL_EventType::KEY_DOWN;
                        let key = crate::sdl_input::international_key(ev.key.scancode).unwrap_or(ev.key.key);
                        out.push(UiEvent::LogicalKey { keycode: key.0, modifiers: ev.key.r#mod.0, down, repeat: ev.key.repeat });
                        if down {
                        out.push(UiEvent::KeyDown {
                            scancode: ev.key.scancode.0 as u32,
                            repeat: ev.key.repeat,
                        });
                        } else {
                        out.push(UiEvent::KeyUp {
                            scancode: ev.key.scancode.0 as u32,
                        });
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn delay_precise(&self, ns: u64) {
        unsafe {
            SDL_DelayPrecise(ns);
        }
    }
}

impl Drop for SdlApp {
    fn drop(&mut self) {
        unsafe {
            SDL_QuitSubSystem(SDL_INIT_VIDEO | SDL_INIT_EVENTS);
        }
    }
}

pub struct SdlWindow {
    raw: *mut SDL_Window,
}

pub struct SdlWindowOptions<'a> {
    pub title: &'a str,
    pub width: i32,
    pub height: i32,
    pub resizable: bool,
    pub hidden: bool,
    pub transparent: bool,
    pub borderless: bool,
}

impl SdlWindow {
    pub fn create(_app: &SdlApp, opts: SdlWindowOptions<'_>) -> Result<Self, String> {
        let c_title = CString::new(opts.title).map_err(|e| format!("invalid title: {e}"))?;
        let mut flags = SDL_WindowFlags(0);
        if opts.resizable {
            flags |= SDL_WINDOW_RESIZABLE;
        }
        if opts.hidden {
            flags |= SDL_WINDOW_HIDDEN;
        }
        if opts.transparent {
            flags |= SDL_WindowFlags::TRANSPARENT;
        }
        if opts.borderless {
            flags |= SDL_WindowFlags::BORDERLESS;
        }
        let raw = unsafe { SDL_CreateWindow(c_title.as_ptr(), opts.width, opts.height, flags) };
        if raw.is_null() {
            return Err("SDL_CreateWindow returned null".to_string());
        }
        Ok(Self { raw })
    }

    #[cfg(target_os = "windows")]
    pub fn win32_hwnd(&self) -> Option<isize> {
        unsafe {
            let props = SDL_GetWindowProperties(self.raw);
            if props == 0 {
                return None;
            }
            let ptr: *mut c_void =
                SDL_GetPointerProperty(props, SDL_PROP_WINDOW_WIN32_HWND_POINTER, std::ptr::null_mut());
            if ptr.is_null() {
                None
            } else {
                Some(ptr as isize)
            }
        }
    }

    pub fn window_id(&self) -> u32 {
        unsafe { SDL_GetWindowID(self.raw).into() }
    }

    pub fn show(&self) {
        unsafe {
            SDL_ShowWindow(self.raw);
        }
    }

    pub fn hide(&self) {
        unsafe {
            SDL_HideWindow(self.raw);
        }
    }

    /// SDL uses its own always-on-top flag when restoring the window from fullscreen.
    pub fn set_always_on_top(&self, enabled: bool) -> Result<(), String> {
        if !unsafe { SDL_SetWindowAlwaysOnTop(self.raw, enabled) } {
            return Err("SDL_SetWindowAlwaysOnTop failed".to_string());
        }
        #[cfg(target_os = "windows")]
        if let Some(hwnd) = self.win32_hwnd() {
            // SDL skips the native call if the requested flag was already set.
            if crate::win32::is_topmost(hwnd) != enabled {
                crate::win32::set_topmost(hwnd, enabled)?;
            }
        }
        Ok(())
    }

    pub fn set_fullscreen(&self, fullscreen: bool) -> Result<(), String> {
        let ok = unsafe { SDL_SetWindowFullscreen(self.raw, fullscreen) };
        if ok {
            Ok(())
        } else {
            Err("SDL_SetWindowFullscreen failed".to_string())
        }
    }

    pub fn is_fullscreen(&self) -> bool {
        let flags = unsafe { SDL_GetWindowFlags(self.raw) };
        (flags & SDL_WindowFlags::FULLSCREEN) != SDL_WindowFlags(0)
    }

    pub fn size_in_pixels(&self) -> (u32, u32) {
        let mut w = 0i32;
        let mut h = 0i32;
        unsafe {
            SDL_GetWindowSizeInPixels(self.raw, &mut w, &mut h);
        }
        (w.max(0) as u32, h.max(0) as u32)
    }

    pub fn size(&self) -> (i32, i32) {
        let mut w = 0i32;
        let mut h = 0i32;
        unsafe {
            SDL_GetWindowSize(self.raw, &mut w, &mut h);
        }
        (w, h)
    }

    pub fn set_size(&self, w: i32, h: i32) {
        unsafe {
            SDL_SetWindowSize(self.raw, w, h);
        }
    }

    pub fn position(&self) -> (i32, i32) {
        let mut x = 0i32;
        let mut y = 0i32;
        unsafe {
            SDL_GetWindowPosition(self.raw, &mut x, &mut y);
        }
        (x, y)
    }

    pub fn set_position(&self, x: i32, y: i32) {
        unsafe {
            SDL_SetWindowPosition(self.raw, x, y);
        }
    }

    pub fn has_keyboard_focus(&self) -> bool {
        unsafe { SDL_GetKeyboardFocus() == self.raw }
    }
}

impl Drop for SdlWindow {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                SDL_DestroyWindow(self.raw);
            }
            self.raw = std::ptr::null_mut();
        }
    }
}
impl SdlWindow {
    pub fn refresh_rate(&self) -> Option<f32> {
        unsafe {
            let display = sdl3_sys::video::SDL_GetDisplayForWindow(self.raw);
            sdl3_sys::video::SDL_GetCurrentDisplayMode(display).as_ref().map(|mode| mode.refresh_rate)
        }
    }
}
