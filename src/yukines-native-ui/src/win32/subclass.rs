use crate::{pause_bits, PauseWakeHandle, UiEvent};
use std::collections::HashSet;
use std::ptr::null_mut;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, SC_KEYMENU, WM_COMMAND, WM_DPICHANGED, WM_ENTERMENULOOP, WM_ENTERSIZEMOVE,
    WM_EXITMENULOOP, WM_EXITSIZEMOVE, WM_INITMENUPOPUP, WM_NCDESTROY, WM_SYSCOMMAND,
};

pub type MenuOpeningFn = Box<dyn FnMut(isize) + 'static>;

struct SubclassData {
    pause_wake: PauseWakeHandle,
    event_tx: Sender<UiEvent>,
    menu_ids: Arc<Mutex<HashSet<u16>>>,
    on_menu_opening: Option<MenuOpeningFn>,
}

const PARENT_SUBCLASS_ID: usize = 0x5955_4B49;

pub struct ParentSubclassGuard {
    hwnd: HWND,
    installed: bool,
}

impl ParentSubclassGuard {
    pub fn install(
        hwnd: isize,
        pause_wake: PauseWakeHandle,
        event_tx: Sender<UiEvent>,
        menu_ids: Arc<Mutex<HashSet<u16>>>,
        on_menu_opening: Option<MenuOpeningFn>,
    ) -> Result<Self, String> {
        let data = Box::new(SubclassData {
            pause_wake,
            event_tx,
            menu_ids,
            on_menu_opening,
        });
        let raw = Box::into_raw(data);
        let ok = unsafe {
            SetWindowSubclass(
                hwnd as HWND,
                Some(parent_subclass_proc),
                PARENT_SUBCLASS_ID,
                raw as usize,
            )
        };
        if ok == 0 {
            unsafe { drop(Box::from_raw(raw)) };
            return Err("SetWindowSubclass failed on parent HWND".to_string());
        }
        Ok(Self {
            hwnd: hwnd as HWND,
            installed: true,
        })
    }
}

impl Drop for ParentSubclassGuard {
    fn drop(&mut self) {
        if self.installed && !self.hwnd.is_null() {
            unsafe {
                RemoveWindowSubclass(self.hwnd, Some(parent_subclass_proc), PARENT_SUBCLASS_ID);
            }
            self.installed = false;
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
    let data = &mut *data_ptr;

    match msg {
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
        WM_INITMENUPOPUP => {
            if let Some(cb) = data.on_menu_opening.as_mut() {
                cb(wparam as isize);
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
            // Allow explicit menu mnemonics (excluding bare Alt/F10 and Alt+Enter) per §3.2.
            if (wparam & 0xFFF0) == SC_KEYMENU as usize && lparam != 0 && lparam != 0x0D {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(parent_subclass_proc), uid_subclass);
            let boxed = Box::from_raw(data_ptr);
            let _ = null_mut::<core::ffi::c_void>();
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            drop(boxed);
            return res;
        }
        _ => {}
    }

    DefSubclassProc(hwnd, msg, wparam, lparam)
}
