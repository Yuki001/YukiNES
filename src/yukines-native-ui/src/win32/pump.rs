use crate::sdl_host::SdlApp;
use crate::win32::hwnd_from_isize;
use crate::UiEvent;
use std::ptr::null_mut;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, IsDialogMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
};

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
            if let Some(dlg) = active_dialog_hwnd {
                if dlg != 0 && IsDialogMessageW(hwnd_from_isize(dlg), &msg) != 0 {
                    continue;
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    sdl_app.pump_and_drain(events);
}
