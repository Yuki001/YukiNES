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

    fn post_alt_enter(&self, owner: WindowId) -> Result<(), String> {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            PostMessageW, KF_ALTDOWN, KF_REPEAT, KF_UP, WM_SYSKEYDOWN, WM_SYSKEYUP,
        };
        let focus = current_focus_hwnd();
        if focus != owner.raw() {
            return Err(format!("Expected keyboard focus on {owner:?}, got {focus:#x}"));
        }
        // Alt was pressed on the previous window. Do not give the new host
        // another Alt-down or activate it on the probe's behalf.
        for (msg, flags) in [(WM_SYSKEYDOWN, KF_ALTDOWN), (WM_SYSKEYUP, KF_ALTDOWN | KF_REPEAT | KF_UP)] {
            let param = ((flags as isize) << 16) | 1;
            if unsafe { PostMessageW(focus as _, msg, VK_RETURN.into(), param) } == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
        Ok(())
    }
}
