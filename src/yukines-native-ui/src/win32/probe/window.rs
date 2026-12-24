use super::super::{
    client_rect_screen, comctl32_version, current_focus_hwnd, desktop_input_mode,
    dismiss_active_menu, is_per_monitor_v2_or_aware, send_mouse_click_screen,
    trigger_menu_bar_mnemonic,
};
use crate::{
    host::{GameWindow, MenuBar, WindowEvents, WindowId},
    probe::WindowInspector,
    RectI32,
};
use std::time::Duration;

pub fn environment() -> Result<String, String> {
    if !is_per_monitor_v2_or_aware() {
        return Err("Process is not PerMonitorV2 DPI aware".into());
    }
    let ver = comctl32_version().ok_or("DllGetVersion on comctl32.dll failed")?;
    if ver.0 < 6 {
        return Err(format!("Expected ComCtl32 v6+, got {ver:?}"));
    }
    let (interactive, thread, input) = desktop_input_mode();
    let routing = if interactive {
        "SendInput"
    } else {
        "WindowFromPoint+PostMessageW"
    };
    Ok(format!("PerMonitorV2=true, ComCtl32={ver:?}, desktop=(thread={thread}, input={input}, routing={routing})"))
}

pub fn click_game(game: &GameWindow) -> Result<(), String> {
    let (x, y, w, h) = client_rect_screen(game.game_hwnd()).ok_or("Missing child screen rect")?;
    send_mouse_click_screen(x + w / 2, y + h / 2, false);
    Ok(())
}

impl WindowInspector for super::Inspector {
    fn drag(&self, events: &WindowEvents, proposal: RectI32) -> RectI32 {
        events.0.probe_bottom_right_sizing(proposal)
    }

    fn open_first_menu(
        &self,
        owner: WindowId,
        bar: &MenuBar,
        pump: &mut dyn FnMut(),
    ) -> Result<(), String> {
        let parent = owner.raw();
        let (x, y, w, h) = bar
            .bar_item_screen_rect(parent, 0)
            .ok_or("GetMenuItemRect failed")?;
        let dismiss = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(160));
            dismiss_active_menu(parent);
        });
        if desktop_input_mode().0 {
            send_mouse_click_screen(x + w / 2, y + h / 2, false);
        } else {
            trigger_menu_bar_mnemonic(parent, b'f');
        }
        pump();
        dismiss.join().map_err(|_| "Menu dismissal failed".into())
    }

    fn check_focus(&self, owner: WindowId, game: &GameWindow) -> Result<(), String> {
        super::check_key_window(owner.raw(), "Game window")?;
        let focus = current_focus_hwnd();
        if focus == game.game_hwnd() || (desktop_input_mode().0 && focus != owner.raw()) {
            return Err(format!(
                "Child stole focus (parent={:#x}, child={:#x}, focus={focus:#x})",
                owner.raw(),
                game.game_hwnd()
            ));
        }
        Ok(())
    }
}

pub fn post_alt_enter(owner: WindowId, down: bool, change_alt: bool) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetActiveWindow, MapVirtualKeyW, MAPVK_VK_TO_VSC, VK_MENU, VK_RETURN,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        PostMessageW, KF_ALTDOWN, KF_REPEAT, KF_UP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };
    let focus = current_focus_hwnd();
    let active = unsafe { GetActiveWindow() } as isize;
    if focus != owner.raw() || active != owner.raw() || !owner.has_foreground() {
        return Err(format!("Expected {owner:?}, active={active:#x}, focus={focus:#x}"));
    }
    // Press on one host and release on the newly focused one without
    // activating either window on the probe's behalf.
    let (msg, keys) = if down {
        (WM_SYSKEYDOWN, [VK_MENU, VK_RETURN])
    } else {
        (WM_SYSKEYUP, [VK_RETURN, VK_MENU])
    };
    for key in keys {
        if key == VK_MENU && !change_alt {
            continue;
        }
        let scan = unsafe { MapVirtualKeyW(key.into(), MAPVK_VK_TO_VSC) };
        let flags = match (down, key) {
            (true, _) => KF_ALTDOWN,
            (false, VK_MENU) => KF_REPEAT | KF_UP,
            (false, _) => KF_ALTDOWN | KF_REPEAT | KF_UP,
        };
        let param = (((flags | scan) as isize) << 16) | 1;
        if unsafe { PostMessageW(focus as _, msg, key.into(), param) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }
    Ok(())
}
