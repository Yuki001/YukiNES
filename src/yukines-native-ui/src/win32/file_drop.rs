use crate::UiEvent;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use windows_sys::Win32::Foundation::{HWND, WPARAM};
use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOTOWNER};

/// Consumes the WM_DROPFILES handle, including drops rejected during a modal loop.
pub(super) unsafe fn dispatch(hwnd: HWND, wparam: WPARAM, tx: Option<&Sender<UiEvent>>) {
    let drop = wparam as HDROP;
    if drop.is_null() {
        return;
    }
    // Both the game child and the owned skin viewport can outlive an enabled owner.
    let owner = GetAncestor(hwnd, GA_ROOTOWNER);
    if let Some(tx) = tx.filter(|_| super::is_window_enabled(owner as isize)) {
        let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
        for index in 0..count {
            let len = DragQueryFileW(drop, index, std::ptr::null_mut(), 0);
            if len == 0 || len == u32::MAX {
                continue;
            }
            let mut buf = vec![0; len as usize + 1];
            if DragQueryFileW(drop, index, buf.as_mut_ptr(), len + 1) != len {
                continue;
            }
            let path = PathBuf::from(OsString::from_wide(&buf[..len as usize]));
            if path.is_file() {
                let _ = tx.send(UiEvent::OpenFile(path));
                break;
            }
        }
    }
    DragFinish(drop);
}
