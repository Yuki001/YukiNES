use crate::win32::{window_dpi, window_rect_screen};
use crate::{pause_bits, PauseWakeHandle, RectI32, UiEvent};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, DragAcceptFiles, GetWindowSubclass, RemoveWindowSubclass, SetWindowSubclass,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, GetWindowRect, SendMessageW, SC_KEYMENU, SM_CXMINTRACK,
    SM_CYMINTRACK, WMSZ_BOTTOM, WMSZ_BOTTOMLEFT, WMSZ_BOTTOMRIGHT, WMSZ_LEFT, WMSZ_RIGHT, WMSZ_TOP,
    WMSZ_TOPLEFT, WMSZ_TOPRIGHT, WM_COMMAND, WM_DPICHANGED, WM_DROPFILES, WM_ENTERMENULOOP, WM_ENTERSIZEMOVE,
    WM_EXITMENULOOP, WM_EXITSIZEMOVE, WM_INITMENUPOPUP, WM_NCDESTROY, WM_SIZING, WM_SYSCOMMAND,
};

pub type MenuOpeningFn = Box<dyn FnMut(crate::host::Popup) + 'static>;

struct SubclassData {
    pause_wake: PauseWakeHandle,
    event_tx: Sender<UiEvent>,
    menu_ids: Arc<Mutex<HashSet<u16>>>,
    on_menu_opening: RefCell<Option<MenuOpeningFn>>,
    game_aspect: Cell<Option<(f64, isize)>>,
    installed: Cell<bool>,
}

const PARENT_SUBCLASS_ID: usize = 0x5955_4B49;

pub struct ParentSubclassGuard {
    hwnd: HWND,
    data: Rc<SubclassData>,
}

impl ParentSubclassGuard {
    pub fn install(
        hwnd: isize,
        pause_wake: PauseWakeHandle,
        event_tx: Sender<UiEvent>,
        menu_ids: Arc<Mutex<HashSet<u16>>>,
        on_menu_opening: Option<MenuOpeningFn>,
    ) -> Result<Self, String> {
        let mut existing = 0;
        if unsafe {
            GetWindowSubclass(
                hwnd as HWND,
                Some(parent_subclass_proc),
                PARENT_SUBCLASS_ID,
                &mut existing,
            )
        } != 0
        {
            return Err("Window already has event hooks".into());
        }
        let data = Rc::new(SubclassData {
            pause_wake,
            event_tx,
            menu_ids,
            on_menu_opening: RefCell::new(on_menu_opening),
            game_aspect: Cell::new(None),
            installed: Cell::new(true),
        });
        // One reference belongs to the registered procedure until it is
        // uninstalled, whether the window or its guard is dropped first.
        let raw = Rc::into_raw(Rc::clone(&data));
        let ok = unsafe {
            SetWindowSubclass(
                hwnd as HWND,
                Some(parent_subclass_proc),
                PARENT_SUBCLASS_ID,
                raw as usize,
            )
        };
        if ok == 0 {
            unsafe { drop(Rc::from_raw(raw)) };
            return Err("SetWindowSubclass failed on parent HWND".to_string());
        }
        unsafe { DragAcceptFiles(hwnd as HWND, 1) };
        Ok(Self {
            hwnd: hwnd as HWND,
            data,
        })
    }

    /// Locks the game area while allowing the non-client frame and status bar to keep their size.
    pub fn set_game_aspect(&self, ratio: Option<f64>, status_hwnd: isize) {
        self.data
            .game_aspect
            .set(ratio.map(|ratio| (ratio, status_hwnd)));
    }

    /// Sends the same sizing message Windows uses during a drag, without moving the window.
    pub fn probe_bottom_right_sizing(&self, proposal: RectI32) -> RectI32 {
        let mut rect = RECT {
            left: proposal.x,
            top: proposal.y,
            right: proposal.right(),
            bottom: proposal.bottom(),
        };
        unsafe {
            SendMessageW(
                self.hwnd,
                WM_SIZING,
                WMSZ_BOTTOMRIGHT as usize,
                (&mut rect as *mut RECT) as LPARAM,
            );
        }
        RectI32 {
            x: rect.left,
            y: rect.top,
            w: rect.right - rect.left,
            h: rect.bottom - rect.top,
        }
    }
}

impl Drop for ParentSubclassGuard {
    fn drop(&mut self) {
        if self.data.installed.get()
            && unsafe {
                RemoveWindowSubclass(self.hwnd, Some(parent_subclass_proc), PARENT_SUBCLASS_ID)
            } != 0
        {
            unsafe { DragAcceptFiles(self.hwnd, 0) };
            self.data.installed.set(false);
            // This is the reference transferred to SetWindowSubclass.
            unsafe { drop(Rc::from_raw(Rc::as_ptr(&self.data))) };
        }
    }
}

unsafe extern "system" fn parent_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    ref_data: usize,
) -> LRESULT {
    let data_ptr = ref_data as *mut SubclassData;
    if data_ptr.is_null() {
        return DefSubclassProc(hwnd, msg, wparam, lparam);
    }
    // A menu callback can synchronously re-enter the window procedure or
    // destroy its owner. Keep the hook alive until this invocation returns.
    Rc::increment_strong_count(data_ptr);
    let data = Rc::from_raw(data_ptr);

    match msg {
        WM_DROPFILES => {
            super::file_drop::dispatch(hwnd, wparam, Some(&data.event_tx));
            return 0;
        }
        WM_ENTERMENULOOP => {
            data.pause_wake
                .set_bits(pause_bits::MENU | pause_bits::CANCEL_RECORD_WAIT);
            let _ = data.event_tx.send(UiEvent::MenuOpened);
        }
        WM_EXITMENULOOP => {
            data.pause_wake.clear_bits(pause_bits::MENU);
            let _ = data.event_tx.send(UiEvent::MenuClosed);
        }
        WM_ENTERSIZEMOVE => {
            data.pause_wake
                .set_bits(pause_bits::SIZEMOVE | pause_bits::CANCEL_RECORD_WAIT);
            let _ = data.event_tx.send(UiEvent::SizeMoveEntered);
        }
        WM_EXITSIZEMOVE => {
            data.pause_wake.clear_bits(pause_bits::SIZEMOVE);
            let _ = data.event_tx.send(UiEvent::SizeMoveExited);
        }
        WM_SIZING => {
            if let (Some((ratio, status_hwnd)), Some(rect)) =
                (data.game_aspect.get(), (lparam as *mut RECT).as_mut())
            {
                if constrain_game_area(hwnd, rect, wparam as u32, ratio, status_hwnd) {
                    return 1;
                }
            }
        }
        WM_INITMENUPOPUP => {
            if let Ok(mut opening) = data.on_menu_opening.try_borrow_mut() {
                if let Some(cb) = opening.as_mut() {
                    cb(crate::host::Popup::new(wparam as isize));
                }
            }
        }
        WM_COMMAND => {
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            let id = (wparam & 0xFFFF) as u16;
            if code <= 1 {
                let is_menu = data
                    .menu_ids
                    .try_lock()
                    .map(|set| set.contains(&id))
                    .unwrap_or(false);
                if is_menu {
                    let _ = data.event_tx.send(UiEvent::MenuCommand(id));
                    return 0;
                }
            }
        }
        WM_DPICHANGED => {
            let dpi = (wparam & 0xFFFF) as u32;
            let _ = data.event_tx.send(UiEvent::DpiChanged { dpi });
        }
        WM_SYSCOMMAND => {
            if (wparam & 0xFFF0) == SC_KEYMENU as usize && super::pump::keyboard_passthrough() {
                return 0;
            }
            // Allow explicit menu mnemonics (excluding bare Alt/F10 and Alt+Enter) per §3.2.
            if (wparam & 0xFFF0) == SC_KEYMENU as usize && lparam != 0 && lparam != 0x0D {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(parent_subclass_proc), uid_subclass);
            if data.installed.replace(false) {
                drop(Rc::from_raw(data_ptr));
            }
        }
        _ => {}
    }

    DefSubclassProc(hwnd, msg, wparam, lparam)
}

unsafe fn constrain_game_area(
    hwnd: HWND,
    rect: &mut RECT,
    edge: u32,
    ratio: f64,
    status_hwnd: isize,
) -> bool {
    let mut outer: RECT = std::mem::zeroed();
    let mut client: RECT = std::mem::zeroed();
    if GetWindowRect(hwnd, &mut outer) == 0 || GetClientRect(hwnd, &mut client) == 0 {
        return false;
    }
    let status_height = window_rect_screen(status_hwnd).map_or(0, |(_, _, _, height)| height);
    let frame_w = (outer.right - outer.left) - (client.right - client.left);
    let frame_h = (outer.bottom - outer.top) - (client.bottom - client.top) + status_height;
    let width = f64::from(rect.right - rect.left - frame_w);
    let height = f64::from(rect.bottom - rect.top - frame_h);
    let height = match edge {
        WMSZ_LEFT | WMSZ_RIGHT => width / ratio,
        WMSZ_TOP | WMSZ_BOTTOM => height,
        WMSZ_TOPLEFT | WMSZ_TOPRIGHT | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT => {
            // Follow both mouse axes at a corner, with the opposite corner fixed.
            (width * ratio + height) / (ratio * ratio + 1.0)
        }
        _ => return false,
    };
    let dpi = window_dpi(hwnd as isize);
    let min_h = GetSystemMetricsForDpi(SM_CYMINTRACK, dpi) - frame_h;
    let min_w = GetSystemMetricsForDpi(SM_CXMINTRACK, dpi) - frame_w;
    let height = height
        .max(f64::from(min_h.max(1)))
        .max((f64::from(min_w) / ratio).ceil())
        .round();
    let (w, h) = (
        (height * ratio).round() as i32 + frame_w,
        height as i32 + frame_h,
    );
    if matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT) {
        rect.left = rect.right - w;
    } else {
        rect.right = rect.left + w;
    }
    if matches!(edge, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT) {
        rect.top = rect.bottom - h;
    } else {
        rect.bottom = rect.top + h;
    }
    true
}
