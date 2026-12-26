//! Test access to the real UI. Common scenarios use the same controls as the
//! application. Optional native diagnostics are only offered by capable hosts.
use crate::{
    backend,
    host::{Dialog, MenuBar, MenuHandle, WindowId},
    sdl_host::{SdlApp, SdlWindow},
    DialogValue, RectI32,
};
use std::path::Path;

mod skin;
mod window;
pub use window::*;
pub use skin::*;

#[cfg(target_os = "macos")]
pub use backend::menu::menu_title;
#[cfg(windows)]
pub use backend::probe::capture_key_messages;

pub type Pixels = (u32, u32, Vec<u8>);

pub enum Image {
    Png(Vec<u8>),
    Rgba(Pixels),
}

/// Descriptive report metadata only. Behaviour is selected through capabilities.
pub const PLATFORM: &str = std::env::consts::OS;
pub const ARCHITECTURE: &str = std::env::consts::ARCH;

pub const OFFSCREEN: bool = cfg!(target_os = "macos");

pub fn initialize(hidden: bool) -> Result<SdlApp, String> {
    if hidden {
        #[cfg(target_os = "macos")]
        return backend::probe::init_background();
        #[cfg(windows)]
        return Err("Hidden windows are unsupported. Run the probe on an isolated desktop.".into());
    }
    SdlApp::init()
}

/// A command-line launch may start in the background. Request activation
/// once at startup so later focus changes are entirely up to the game hosts.
pub fn initialize_keyboard_probe() -> Result<SdlApp, String> {
    #[cfg(target_os = "macos")]
    {
        use sdl3_sys::hints::{SDL_SetHint, SDL_HINT_MAC_BACKGROUND_APP};
        // Both hint arguments are static C strings, set before SDL_Init.
        if !unsafe { SDL_SetHint(SDL_HINT_MAC_BACKGROUND_APP, c"0".as_ptr()) } {
            return Err("Cannot start the keyboard probe in the foreground".into());
        }
    }
    SdlApp::init()
}

pub fn check_background() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return backend::probe::check_background();
    #[cfg(windows)]
    Err("Background activation checks are unavailable on this host".into())
}

pub fn timing_window(window: &SdlWindow) -> Result<(), String> {
    // WindowServer stops supplying drawables when another app covers the window.
    if cfg!(target_os = "macos") {
        window.set_always_on_top(true)?;
    }
    Ok(())
}

/// A private helper process for checking cross-process click-through.
pub fn click_target(x: i32, y: i32, width: i32, height: i32, out: &Path) -> Result<(), String> {
    #[cfg(windows)]
    return backend::skin_host::run_click_target_window(x, y, width, height, out);
    #[cfg(not(windows))]
    {
        let _ = (x, y, width, height, out);
        Err("Cross-process click target unavailable on this host".into())
    }
}

#[derive(Clone, Copy)]
pub enum Shortcut {
    Open,
    Preferences,
    Fullscreen,
}

pub type ShortcutDriver = fn(WindowId, Shortcut) -> Result<(), String>;

/// Extra accelerators supplied by the native menu in addition to SDL bindings.
pub fn menu_shortcuts() -> Option<ShortcutDriver> {
    #[cfg(target_os = "macos")]
    return Some(backend::probe::shortcut);
    #[cfg(windows)]
    None
}

pub fn open_document(_owner: WindowId, path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return backend::probe::open_document(path);
    #[cfg(windows)]
    backend::probe::window::drop_files(_owner.raw(), &[path])
}

pub fn drop_on_viewport(target: crate::graphics::RenderTarget, paths: &[&Path]) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return backend::probe::drop_files(target.raw(), paths);
    #[cfg(windows)]
    backend::probe::window::drop_files(target.raw(), paths)
}

pub fn refresh_menu(owner: WindowId, bar: &MenuBar, id: u16) -> bool {
    backend::probe::refresh_menu(owner, bar, id)
}

pub fn perform_command(owner: WindowId, bar: &MenuBar, id: u16) -> bool {
    backend::probe::perform_command(owner, bar, id)
}

pub fn checked(handle: &MenuHandle, id: u16) -> Option<bool> {
    handle.item_checked(id)
}

pub fn capture_dialog(dialog: &Dialog, hidden: bool, switched: bool) -> Result<Image, String> {
    backend::probe::capture_dialog(dialog, hidden, switched)
}

pub enum BindingKey {
    Letter,
    ModifiedLetter,
    Clear,
}

pub fn binding_key(dialog: &Dialog, id: u16, key: BindingKey) -> Result<(), String> {
    backend::probe::binding_key(dialog, id, key)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus(pub(crate) isize);

pub enum Navigation {
    Next,
    Previous,
    Accept,
    Cancel,
}

/// Some systems expose child windows, forced native DPI and a walkable
/// keyboard focus chain. These checks supplement the portable UI scenarios.
pub trait ControlInspector {
    fn activate(&self, owner: WindowId);
    fn pump(&self, owner: WindowId);
    fn focus(&self, dialog: &Dialog) -> Option<Focus>;
    fn navigate(&self, dialog: &Dialog, action: Navigation);
    fn enabled(&self, owner: WindowId) -> bool;
    fn text(&self, dialog: &Dialog, id: u16) -> Option<String>;
    fn values(&self, dialog: &Dialog) -> Vec<(u16, DialogValue)>;
    fn colors(&self, dialog: &Dialog, id: u16) -> Option<[u32; 64]>;
    fn rects(&self, dialog: &Dialog) -> Vec<(u16, RectI32, usize, bool)>;
    fn viewport(&self, dialog: &Dialog, tab: usize) -> Option<(i32, i32)>;
    fn clipping(&self, dialog: &Dialog) -> Result<usize, String>;
    fn fits(&self, dialog: &Dialog) -> bool;
    fn check_pane(&self, dialog: &Dialog, id: u16, dpi: u32) -> bool;
    fn offset(&self, dialog: &Dialog, id: u16) -> Option<i32>;
    fn scroll_to(&self, dialog: &Dialog, id: u16, value: i32);
    fn wheel(&self, dialog: &Dialog, id: u16, delta: i32) -> Option<i32>;
}

pub fn control_inspector() -> Option<&'static dyn ControlInspector> {
    #[cfg(windows)]
    return Some(&backend::probe::Inspector);
    #[cfg(not(windows))]
    None
}

pub fn modified_letter() -> &'static str {
    if cfg!(windows) {
        "Shift+A"
    } else {
        "Ctrl+A"
    }
}

/// Hot-plug a process-local controller, sample it through the same SDL path
/// as real devices, then disconnect it while the gamepad handle is still open.
pub fn gamepad_samples() -> Result<[crate::sdl_input::GamepadState; 5], String> {
    use crate::sdl_input::Gamepads;
    use sdl3_sys::joystick::*;

    struct VirtualPad(SDL_JoystickID);
    impl Drop for VirtualPad {
        fn drop(&mut self) {
            unsafe { SDL_DetachVirtualJoystick(self.0) };
        }
    }

    let mut pads = Gamepads::open()?;
    let desc = SDL_VirtualJoystickDesc {
        r#type: SDL_JOYSTICK_TYPE_GAMEPAD.0 as u16,
        name: c"YukiNES probe controller".as_ptr(),
        nbuttons: 15,
        naxes: 2,
        ..Default::default()
    };
    let id = unsafe { SDL_AttachVirtualJoystick(&desc) };
    if id.0 == 0 {
        return Err("SDL virtual controller attachment failed".into());
    }
    let pad = VirtualPad(id);
    let mut sample = || {
        pads.sample(0.35)
            .into_iter()
            .find(|p| p.id == id.0)
            .ok_or_else(|| "Virtual controller was not enumerated".to_string())
    };
    let idle = sample()?;
    let mut input = |button, axis| {
        // The pad is attached and the sample above opened its SDL gamepad.
        // The virtual device maps button 1 to East and axis 0 to Left X.
        unsafe {
            let device = SDL_GetJoystickFromID(id);
            if device.is_null()
                || !SDL_SetJoystickVirtualButton(device, 1, button)
                || !SDL_SetJoystickVirtualAxis(device, 0, axis)
            {
                return Err("Cannot update virtual controller".to_string());
            }
            SDL_UpdateJoysticks();
        }
        sample()
    };
    let dead_zone = input(false, 5000)?;
    let pressed = input(true, 25000)?;
    let held = input(true, 25000)?;
    let released = input(false, 0)?;
    drop(pad);
    if pads.sample(0.35).iter().any(|p| p.id == id.0) {
        return Err("Detached controller still present".into());
    }
    Ok([idle, dead_zone, pressed, held, released])
}
