use crate::sdl_host::SdlApp;
use crate::win32::hwnd_from_isize;
use crate::UiEvent;
use sdl3_sys::keycode::{SDL_Keycode, SDL_Keymod};
use std::cell::Cell;
use std::mem::size_of;
use std::ptr::null_mut;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_RETURN, VK_SHIFT};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTDEVICE,
    RAWINPUTHEADER, RIDEV_REMOVE, RID_INPUT, RIM_TYPEMOUSE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, IsChild, IsDialogMessageW, PeekMessageW, TranslateMessage, KF_ALTDOWN,
    KF_EXTENDED, KF_REPEAT, MSG, PM_REMOVE, WM_INPUT, WM_SYSCHAR, WM_SYSKEYDOWN,
};

thread_local! {
    static KEYBOARD_PASSTHROUGH: Cell<bool> = const { Cell::new(false) };
    static RAW_MOUSE_ACTIVE: Cell<bool> = const { Cell::new(false) };
}

pub fn set_keyboard_passthrough(enabled: bool) {
    KEYBOARD_PASSTHROUGH.set(enabled);
}

pub(super) fn keyboard_passthrough() -> bool {
    KEYBOARD_PASSTHROUGH.get()
}

pub(super) fn raw_mouse_active() -> bool {
    RAW_MOUSE_ACTIVE.get()
}

/// Foreground mouse registration without disabling ordinary pointer messages.
#[derive(Default)]
pub struct RawMouse(bool, std::marker::PhantomData<std::rc::Rc<()>>);

impl RawMouse {
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), String> {
        if self.0 != enabled {
            let mouse = RAWINPUTDEVICE {
                usUsagePage: 1,
                usUsage: 2,
                dwFlags: if enabled { 0 } else { RIDEV_REMOVE },
                hwndTarget: null_mut(),
            };
            if unsafe { RegisterRawInputDevices(&mouse, 1, size_of::<RAWINPUTDEVICE>() as u32) } == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            self.0 = enabled;
            RAW_MOUSE_ACTIVE.set(enabled);
        }
        Ok(())
    }
}

impl Drop for RawMouse {
    fn drop(&mut self) {
        let _ = self.set_enabled(false);
    }
}

fn raw_mouse_message(msg: &MSG) -> Option<UiEvent> {
    let mut raw: RAWINPUT = unsafe { std::mem::zeroed() };
    let mut size = size_of::<RAWINPUT>() as u32;
    let read = unsafe {
        GetRawInputData(
            msg.lParam as _, RID_INPUT, (&mut raw as *mut RAWINPUT).cast(), &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if read == u32::MAX || raw.header.dwType != RIM_TYPEMOUSE {
        return None;
    }
    let mouse = unsafe { raw.data.mouse };
    (mouse.usFlags & MOUSE_MOVE_ABSOLUTE == 0).then_some(UiEvent::GameMouseDelta {
        dx: mouse.lLastX,
        dy: mouse.lLastY,
    })
}

// Alt can go down on a different host from Enter. Use the key message's
// own Alt and repeat bits instead of SDL's per-focus keyboard state.
fn alt_enter(msg: &MSG) -> Option<UiEvent> {
    let flags = (msg.lParam as u32) >> 16;
    if msg.message != WM_SYSKEYDOWN
        || msg.wParam != VK_RETURN as usize
        || flags & KF_ALTDOWN == 0
        || keyboard_passthrough()
        || unsafe { GetKeyState(VK_CONTROL.into()) < 0 || GetKeyState(VK_SHIFT.into()) < 0 }
    {
        return None;
    }
    let key = if flags & KF_EXTENDED != 0 {
        SDL_Keycode::KP_ENTER
    } else {
        SDL_Keycode::RETURN
    };
    Some(UiEvent::LogicalKey {
        keycode: key.0,
        modifiers: SDL_Keymod::ALT.0,
        down: true,
        repeat: flags & KF_REPEAT != 0,
    })
}

/// Single unified application message pump (`SDL_HINT_WINDOWS_ENABLE_MESSAGELOOP="0"`).
/// Routes Win32 messages through `IsDialogMessageW` for active pseudo-modal dialogs before
/// `TranslateMessage`/`DispatchMessageW`, then runs `SDL_PumpEvents` and drains SDL events.
pub fn pump_once(sdl_app: &SdlApp, active_dialog_hwnd: Option<isize>, events: &mut Vec<UiEvent>) {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        for _ in 0..256 {
            if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) == 0 {
                break;
            }
            let in_dialog = active_dialog_hwnd.is_some_and(|dlg| {
                let dlg = hwnd_from_isize(dlg);
                !dlg.is_null() && (msg.hwnd == dlg || IsChild(dlg, msg.hwnd) != 0)
            });
            if let Some(dlg) = active_dialog_hwnd {
                if dlg != 0 && IsDialogMessageW(hwnd_from_isize(dlg), &msg) != 0 {
                    continue;
                }
            }
            if !in_dialog {
                if let Some(key) = alt_enter(&msg) {
                    // Route once through InputRouter. Translating this key would
                    // also send WM_SYSCHAR to the native menu.
                    events.push(key);
                    continue;
                }
            }
            if msg.message == WM_INPUT && raw_mouse_active() {
                events.extend(raw_mouse_message(&msg));
            }
            if active_dialog_hwnd.is_none() && keyboard_passthrough() && msg.message == WM_SYSCHAR {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    sdl_app.pump_and_drain(events);
}
