//! Drive native controls using messages on this UI thread. Works on a separate desktop.
mod capture;
pub(crate) mod skin;
pub(crate) mod window;
use super::*;
use crate::{
    host::{Dialog, MenuBar, WindowId},
    probe::{BindingKey, ControlInspector, Focus, Navigation},
    DialogValue, RectI32,
};
pub use capture::capture_dialog;

// Posted key messages bypass IME processing. Check the association itself.
fn check_key_window(hwnd: isize, name: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::Ime::{ImmGetContext, ImmReleaseContext};
    let hwnd = hwnd_from_isize(hwnd);
    unsafe {
        let context = ImmGetContext(hwnd);
        if !context.is_null() {
            ImmReleaseContext(hwnd, context);
            return Err(format!("{name} still has an IME context"));
        }
    }
    Ok(())
}

pub fn refresh_menu(owner: WindowId, bar: &MenuBar, id: u16) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_INITMENUPOPUP;
    let Some(menu) = bar.submenu_handle(id) else {
        return false;
    };
    unsafe {
        SendMessageW(
            owner.raw() as HWND,
            WM_INITMENUPOPUP,
            menu.raw() as usize,
            0,
        )
    };
    true
}

pub fn perform_command(owner: WindowId, bar: &MenuBar, id: u16) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_COMMAND;
    if bar.handle().item_enabled(id) != Some(true) {
        return false;
    }
    // A disabled owner cannot receive a selection from the menu bar.
    if is_window_enabled(owner.raw()) {
        unsafe { SendMessageW(owner.raw() as HWND, WM_COMMAND, id as usize, 0) };
    }
    true
}

pub fn binding_key(dialog: &Dialog, id: u16, key: BindingKey) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_DELETE;
    let target = dialog.control_hwnd(id).ok_or("Missing capture control")?;
    check_key_window(target, "Key capture")?;
    let vk = match key {
        BindingKey::Letter | BindingKey::ModifiedLetter => b'A' as usize,
        BindingKey::Clear => VK_DELETE as usize,
    };
    // Only the shortcut binding accepts a modifier. Win32 supports Shift+A.
    let modified = matches!(key, BindingKey::ModifiedLetter);
    with_shift(modified, || unsafe {
        SendMessageW(target as HWND, WM_KEYDOWN, vk, 0);
        SendMessageW(target as HWND, WM_KEYUP, vk, 0);
    });
    Ok(())
}

fn with_shift(down: bool, action: impl FnOnce()) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
    let previous = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
    set_thread_shift_state(down);
    action();
    set_thread_shift_state(previous);
}

/// Drive a message-only capture button with (virtual key, scan code, extended)
/// presses, then release them in reverse order. Only this thread sees the chord.
pub fn capture_key_messages(shortcut: bool, keys: &[(u8, u8, bool)]) -> Result<Vec<String>, String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardState, SetKeyboardState, VK_MENU,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, BM_CLICK, HWND_MESSAGE, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };
    let mut old = [0; 256];
    if unsafe { GetKeyboardState(old.as_mut_ptr()) } == 0 {
        return Err("Cannot read thread keyboard state".into());
    }
    controls::ensure_custom_controls();
    let (tx, rx) = std::sync::mpsc::channel();
    let button = controls::create_key_capture(
        HWND_MESSAGE, 1, RECT { left: 0, top: 0, right: 0, bottom: 0 },
        DialogValue::Text(String::new()), shortcut, 1, tx,
    );
    if button.is_null() {
        return Err("Cannot create capture button".into());
    }
    let mut state = [0; 256];
    unsafe { SendMessageW(button, BM_CLICK, 0, 0) };
    let presses = keys.iter().map(|key| (key, true));
    let releases = keys.iter().rev().map(|key| (key, false));
    for (&(vk, scan, extended), down) in presses.chain(releases) {
        state[usize::from(vk)] = if down { 0x80 } else { 0 };
        let msg = match (u16::from(vk) == VK_MENU || state[VK_MENU as usize] != 0, down) {
            (true, true) => WM_SYSKEYDOWN,
            (true, false) => WM_SYSKEYUP,
            (false, true) => WM_KEYDOWN,
            (false, false) => WM_KEYUP,
        };
        let flags = 1 | (isize::from(scan) << 16) | ((extended as isize) << 24)
            | if down { 0 } else { 3 << 30 };
        unsafe {
            SetKeyboardState(state.as_ptr());
            SendMessageW(button, msg, vk.into(), flags);
        }
    }
    unsafe {
        SetKeyboardState(old.as_ptr());
        DestroyWindow(button);
    }
    Ok(rx.try_iter().filter_map(|event| match event {
        crate::UiEvent::DialogValueChanged { value: DialogValue::Text(key), .. } => Some(key),
        _ => None,
    }).collect())
}

pub struct Inspector;

impl ControlInspector for Inspector {
    fn activate(&self, owner: WindowId) {
        activate_window(owner.raw());
        pump_messages(Some(owner.raw()));
        bring_to_front(owner.raw(), false);
        pump_messages(Some(owner.raw()));
    }
    fn pump(&self, owner: WindowId) {
        pump_messages(Some(owner.raw()));
    }
    fn focus(&self, dialog: &Dialog) -> Option<Focus> {
        let id = focus_hwnd();
        (id != 0 && id != dialog.hwnd() && is_descendant(dialog.hwnd(), id)).then_some(Focus(id))
    }
    fn navigate(&self, dialog: &Dialog, action: Navigation) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN, VK_TAB};
        let target = self.focus(dialog).map_or(dialog.hwnd(), |focus| focus.0);
        let vk = match action {
            Navigation::Next | Navigation::Previous => VK_TAB,
            Navigation::Accept => VK_RETURN,
            Navigation::Cancel => VK_ESCAPE,
        };
        with_shift(matches!(action, Navigation::Previous), || {
            post_vk_to_window(target, vk);
            pump_messages(Some(dialog.hwnd()));
        });
    }
    fn enabled(&self, owner: WindowId) -> bool {
        is_window_enabled(owner.raw())
    }
    fn text(&self, dialog: &Dialog, id: u16) -> Option<String> {
        dialog.control_hwnd(id).map(window_text_of)
    }
    fn values(&self, dialog: &Dialog) -> Vec<(u16, DialogValue)> {
        dialog.read_values()
    }
    fn colors(&self, dialog: &Dialog, id: u16) -> Option<[u32; 64]> {
        dialog.grid_colors(id)
    }
    fn rects(&self, dialog: &Dialog) -> Vec<(u16, RectI32, usize, bool)> {
        dialog.control_rects()
    }
    fn viewport(&self, dialog: &Dialog, tab: usize) -> Option<(i32, i32)> {
        dialog.page_viewport(tab)
    }
    fn clipping(&self, dialog: &Dialog) -> Result<usize, String> {
        dialog.verify_no_clipping()
    }
    fn fits(&self, dialog: &Dialog) -> bool {
        dialog.fits_monitor_work_area()
    }
    fn check_pane(&self, dialog: &Dialog, id: u16, dpi: u32) -> bool {
        dialog.dpi() == dpi
            && dialog.control_pane_has_scrollbar(id)
            && dialog
                .control_rects()
                .iter()
                .all(|(id, ..)| dialog.control_hwnd(*id).is_some_and(|hwnd| hwnd != 0))
    }
    fn offset(&self, dialog: &Dialog, id: u16) -> Option<i32> {
        dialog.control_pane_offset(id)
    }
    fn scroll_to(&self, dialog: &Dialog, id: u16, value: i32) {
        dialog.set_control_pane_offset(id, value);
    }
    fn wheel(&self, dialog: &Dialog, id: u16, delta: i32) -> Option<i32> {
        dialog.wheel_control_pane(id, delta)
    }
}
