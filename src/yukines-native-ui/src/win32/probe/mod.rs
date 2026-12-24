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
