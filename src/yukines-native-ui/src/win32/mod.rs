pub mod controls;
pub mod dialog;
pub mod frame_deadline;
pub mod menu;
pub mod pump;
pub mod skin_host;
pub mod status_bar;
pub mod subclass;
pub mod text_layer;

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, Win32WindowHandle, WindowHandle, WindowsDisplayHandle,
};
use std::num::NonZeroIsize;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{HMODULE, HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    GetDC, GetDIBits, HBITMAP, HDC, ReleaseDC, ScreenToClient, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop, UOI_NAME,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::{
    GetAwarenessFromDpiAwarenessContext, GetDpiForWindow, GetThreadDpiAwarenessContext,
    DPI_AWARENESS_PER_MONITOR_AWARE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
    MOUSEINPUT, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetClientRect, GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    PostMessageW, PW_RENDERFULLCONTENT, SC_KEYMENU, SendMessageW, SetCursorPos,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, WindowFromPoint, GWL_EXSTYLE,
    GWLP_HWNDPARENT, HTCAPTION, HTMENU, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, WM_CANCELMODE, WM_KEYDOWN,
    WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP,
    WM_NCRBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSCOMMAND, WS_EX_TOPMOST,
};

pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn hwnd_from_isize(v: isize) -> HWND {
    v as HWND
}

/// Safe handle wrapper for creating `wgpu::Surface` without exposing raw HWND manipulation outside `yukines-native-ui`.
/// Callers MUST drop the `wgpu::Surface` before destroying the underlying window.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceHostHandle {
    hwnd: NonZeroIsize,
    hinstance: Option<NonZeroIsize>,
}

impl SurfaceHostHandle {
    pub fn from_hwnd(hwnd: isize) -> Option<Self> {
        let nz = NonZeroIsize::new(hwnd)?;
        let hinst: HMODULE = unsafe { GetModuleHandleW(std::ptr::null()) };
        let hinstance = NonZeroIsize::new(hinst as isize);
        Some(Self {
            hwnd: nz,
            hinstance,
        })
    }

    pub fn raw_hwnd(&self) -> isize {
        self.hwnd.get()
    }
}

impl HasWindowHandle for SurfaceHostHandle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let mut handle = Win32WindowHandle::new(self.hwnd);
        handle.hinstance = self.hinstance;
        unsafe { Ok(WindowHandle::borrow_raw(RawWindowHandle::Win32(handle))) }
    }
}

impl HasDisplayHandle for SurfaceHostHandle {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let handle = WindowsDisplayHandle::new();
        unsafe { Ok(DisplayHandle::borrow_raw(RawDisplayHandle::Windows(handle))) }
    }
}

pub fn is_per_monitor_v2_or_aware() -> bool {
    unsafe {
        let ctx = GetThreadDpiAwarenessContext();
        GetAwarenessFromDpiAwarenessContext(ctx) == DPI_AWARENESS_PER_MONITOR_AWARE
    }
}

#[repr(C)]
struct DllVersionInfo {
    cb_size: u32,
    dw_major_version: u32,
    dw_minor_version: u32,
    dw_build_number: u32,
    dw_platform_id: u32,
}

pub fn comctl32_version() -> Option<(u32, u32, u32)> {
    unsafe {
        let name = to_wide_null("comctl32.dll");
        let hmod = GetModuleHandleW(name.as_ptr());
        if hmod.is_null() {
            return None;
        }
        let proc = GetProcAddress(hmod, c"DllGetVersion".as_ptr().cast())?;
        let dll_get_version: unsafe extern "system" fn(*mut DllVersionInfo) -> i32 =
            std::mem::transmute(proc);
        let mut info = DllVersionInfo {
            cb_size: std::mem::size_of::<DllVersionInfo>() as u32,
            dw_major_version: 0,
            dw_minor_version: 0,
            dw_build_number: 0,
            dw_platform_id: 0,
        };
        if dll_get_version(&mut info) == 0 {
            Some((
                info.dw_major_version,
                info.dw_minor_version,
                info.dw_build_number,
            ))
        } else {
            None
        }
    }
}

pub fn window_dpi(hwnd: isize) -> u32 {
    unsafe {
        let d = GetDpiForWindow(hwnd_from_isize(hwnd));
        if d == 0 { 96 } else { d }
    }
}

pub fn window_rect_screen(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let ok = unsafe { GetWindowRect(hwnd_from_isize(hwnd), &mut r) };
    if ok != 0 {
        Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
    } else {
        None
    }
}

pub fn set_window_rect_screen(hwnd: isize, x: i32, y: i32, w: i32, h: i32) -> bool {
    unsafe {
        SetWindowPos(
            hwnd_from_isize(hwnd),
            std::ptr::null_mut(),
            x,
            y,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        ) != 0
    }
}

pub fn client_rect_screen(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    let h = hwnd_from_isize(hwnd);
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetClientRect(h, &mut r) } == 0 {
        return None;
    }
    let mut pt = POINT { x: r.left, y: r.top };
    if unsafe { ClientToScreen(h, &mut pt) } == 0 {
        return None;
    }
    Some((pt.x, pt.y, r.right - r.left, r.bottom - r.top))
}

pub fn current_focus_hwnd() -> isize {
    unsafe { GetFocus() as isize }
}

pub fn current_foreground_hwnd() -> isize {
    unsafe { GetForegroundWindow() as isize }
}

pub fn is_topmost(hwnd: isize) -> bool {
    unsafe { GetWindowLongPtrW(hwnd_from_isize(hwnd), GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 }
}

/// Apply in back-to-front order, including owned windows that already inherited
/// the topmost style but still need to be placed above their owner.
pub fn set_topmost(hwnd: isize, enabled: bool) -> Result<(), String> {
    let z = if enabled { HWND_TOPMOST } else { HWND_NOTOPMOST };
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    if unsafe { SetWindowPos(hwnd_from_isize(hwnd), z, 0, 0, 0, 0, flags) } == 0 {
        return Err(format!("SetWindowPos failed: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}

/// Transfer a modeless popup before its previous owner is hidden or destroyed.
pub fn set_popup_owner(hwnd: isize, owner: isize) {
    unsafe {
        let popup = hwnd_from_isize(hwnd);
        SetWindowLongPtrW(popup, GWLP_HWNDPARENT, owner);
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        SetWindowPos(popup, HWND_TOP, 0, 0, 0, 0, flags);
    }
}

pub fn bring_to_front(hwnd: isize, topmost: bool) {
    let temporary = topmost && !is_topmost(hwnd);
    unsafe {
        let h = hwnd_from_isize(hwnd);
        let z = if temporary { HWND_TOPMOST } else { HWND_TOP };
        SetWindowPos(h, z, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        if temporary {
            SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        SetForegroundWindow(h);
    }
}

pub fn find_window_by_title(title: &str) -> Option<isize> {
    let w = to_wide_null(title);
    let h = unsafe { FindWindowW(std::ptr::null(), w.as_ptr()) };
    if h.is_null() { None } else { Some(h as isize) }
}

pub fn find_window_by_class(class_name: &str) -> Option<isize> {
    let w = to_wide_null(class_name);
    let h = unsafe { FindWindowW(w.as_ptr(), std::ptr::null()) };
    if h.is_null() { None } else { Some(h as isize) }
}

pub fn place_window_below(top_hwnd: isize, below_hwnd: isize) {
    unsafe {
        SetWindowPos(
            hwnd_from_isize(below_hwnd),
            hwnd_from_isize(top_hwnd),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

fn desktop_object_name(handle: windows_sys::Win32::Foundation::HANDLE) -> String {
    if handle.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 256];
    let mut needed = 0u32;
    let ok = unsafe {
        GetUserObjectInformationW(
            handle,
            UOI_NAME,
            buf.as_mut_ptr().cast(),
            (buf.len() * 2) as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        return String::new();
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Returns `(is_interactive_input_desktop, thread_desktop_name, input_desktop_name)`.
pub fn desktop_input_mode() -> (bool, String, String) {
    unsafe {
        let th = GetThreadDesktop(GetCurrentThreadId());
        let th_name = desktop_object_name(th);
        let inp = OpenInputDesktop(0, 0, 0x0200_0000);
        let in_name = if inp.is_null() {
            "<inaccessible>".to_string()
        } else {
            let s = desktop_object_name(inp);
            CloseDesktop(inp);
            s
        };
        let interactive = !th_name.is_empty() && th_name.eq_ignore_ascii_case(&in_name);
        (interactive, th_name, in_name)
    }
}

pub fn window_from_point_screen(x: i32, y: i32) -> isize {
    unsafe { WindowFromPoint(POINT { x, y }) as isize }
}

fn pack_lparam(x: i32, y: i32) -> isize {
    (((x as i16 as u16) as usize) | (((y as i16 as u16) as usize) << 16)) as isize
}

pub fn send_mouse_click_screen(screen_x: i32, screen_y: i32, right_button: bool) {
    let (interactive, _, _) = desktop_input_mode();
    if interactive {
        unsafe {
            SetCursorPos(screen_x, screen_y);
            std::thread::sleep(std::time::Duration::from_millis(20));
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
            let norm_x = (((screen_x - vx) as f64 + 0.5) * 65535.0 / (vw as f64)).round() as i32;
            let norm_y = (((screen_y - vy) as f64 + 0.5) * 65535.0 / (vh as f64)).round() as i32;
            let abs_flags = 0x0001 | 0x4000 | 0x8000;
            let (down_flag, up_flag) = if right_button {
                (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
            } else {
                (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
            };
            let mut inputs = [
                INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: norm_x,
                            dy: norm_y,
                            mouseData: 0,
                            dwFlags: abs_flags,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: norm_x,
                            dy: norm_y,
                            mouseData: 0,
                            dwFlags: abs_flags | down_flag,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: norm_x,
                            dy: norm_y,
                            mouseData: 0,
                            dwFlags: abs_flags | up_flag,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
            ];
            SendInput(1, inputs[0..1].as_mut_ptr(), std::mem::size_of::<INPUT>() as i32);
            std::thread::sleep(std::time::Duration::from_millis(15));
            SendInput(2, inputs[1..3].as_mut_ptr(), std::mem::size_of::<INPUT>() as i32);
        }
        return;
    }

    // Isolated secondary desktop (e.g. exebox-*): resolve exact cross-process OS window under
    // cursor via WindowFromPoint (honors UpdateLayeredWindow alpha, SetWindowRgn, and Z-order),
    // then deliver genuine WM_NCHITTEST / WM_* mouse messages.
    unsafe {
        let hit = WindowFromPoint(POINT {
            x: screen_x,
            y: screen_y,
        });
        if hit.is_null() {
            return;
        }
        let screen_lp = pack_lparam(screen_x, screen_y);
        let ht = SendMessageW(hit, WM_NCHITTEST, 0, screen_lp);
        if right_button && ht == HTCAPTION as isize {
            PostMessageW(hit, WM_NCRBUTTONUP, HTCAPTION as usize, screen_lp);
            return;
        }
        if !right_button && ht == HTMENU as isize {
            PostMessageW(hit, WM_NCLBUTTONDOWN, HTMENU as usize, screen_lp);
            PostMessageW(hit, WM_NCLBUTTONUP, HTMENU as usize, screen_lp);
            return;
        }
        let mut pt = POINT {
            x: screen_x,
            y: screen_y,
        };
        ScreenToClient(hit, &mut pt);
        let client_lp = pack_lparam(pt.x, pt.y);
        if right_button {
            PostMessageW(hit, WM_RBUTTONDOWN, 0x0002, client_lp);
            PostMessageW(hit, WM_RBUTTONUP, 0, client_lp);
        } else {
            PostMessageW(hit, WM_LBUTTONDOWN, 0x0001, client_lp);
            PostMessageW(hit, WM_LBUTTONUP, 0, client_lp);
        }
    }
}

pub fn trigger_menu_bar_mnemonic(hwnd: isize, mnemonic_ascii: u8) {
    unsafe {
        PostMessageW(
            hwnd_from_isize(hwnd),
            WM_SYSCOMMAND,
            SC_KEYMENU as usize,
            mnemonic_ascii as isize,
        );
    }
}

pub fn dismiss_active_menu(owner_hwnd: isize) {
    let (interactive, _, _) = desktop_input_mode();
    if interactive {
        send_vk_tap(0x1B);
    } else {
        unsafe {
            let h = hwnd_from_isize(owner_hwnd);
            PostMessageW(h, WM_CANCELMODE, 0, 0);
            PostMessageW(h, WM_KEYDOWN, 0x1B, 0);
            PostMessageW(h, WM_KEYUP, 0x1B, 0);
        }
    }
}

/// Queue both messages on the probe window's thread. Global input could
/// otherwise reach another application or arrive after the probe pumps.
pub fn post_vk_to_window(hwnd: isize, vk: u16) {
    unsafe {
        let h = hwnd_from_isize(hwnd);
        PostMessageW(h, WM_KEYDOWN, vk as usize, 0);
        PostMessageW(h, WM_KEYUP, vk as usize, 0);
    }
}

pub fn send_vk_tap(vk: u16) {
    unsafe {
        let mut inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: 0,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        SendInput(
            inputs.len() as u32,
            inputs.as_mut_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

pub fn send_vk_down(vk: u16, down: bool) {
    unsafe {
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if down { 0 } else { KEYEVENTF_KEYUP },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Capture composed screen pixels (including layered & DirectComposition windows) as RGBA8.
pub fn capture_screen_rect_rgba(x: i32, y: i32, w: i32, h: i32) -> Result<(u32, u32, Vec<u8>), String> {
    if w <= 0 || h <= 0 {
        return Err("capture rect must be non-empty".to_string());
    }
    unsafe {
        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            return Err("GetDC(null) failed".to_string());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmp = CreateCompatibleBitmap(screen_dc, w, h);
        if mem_dc.is_null() || bmp.is_null() {
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            if !mem_dc.is_null() {
                DeleteDC(mem_dc);
            }
            ReleaseDC(null_mut(), screen_dc);
            return Err("CreateCompatibleDC/Bitmap failed".to_string());
        }
        let old = SelectObject(mem_dc, bmp);
        let ok = BitBlt(mem_dc, 0, 0, w, h, screen_dc, x, y, SRCCOPY | CAPTUREBLT);
        let res = if ok != 0 {
            read_dib_rgba(mem_dc, bmp, w, h, false)
        } else {
            Err("BitBlt CAPTUREBLT failed".to_string())
        };
        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);
        res
    }
}

/// Flushes pending GDI painting for `hwnd` and all of its children.
///
/// Needed before `PrintWindow` on freshly created native dialogs: the DWM
/// redirection surface can still be black when the first paint has not been
/// processed yet.
pub fn flush_window_paint(hwnd: isize) {
    use windows_sys::Win32::Graphics::Gdi::{
        RedrawWindow, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW,
    };
    unsafe {
        RedrawWindow(
            hwnd_from_isize(hwnd),
            std::ptr::null(),
            std::ptr::null_mut(),
            RDW_ERASE | RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN | RDW_FRAME,
        );
    }
    // Give WM_PAINT / WM_PRINT dispatches a chance to run, then let DWM
    // compose, so the title bar looks like a real Windows 10/11 window.
    for _ in 0..3 {
        pump_messages(Some(hwnd));
        std::thread::yield_now();
    }
    let _ = unsafe { windows_sys::Win32::Graphics::Dwm::DwmFlush() };
}

/// Captures a dialog preferring the DWM-composed image
/// (`PW_RENDERFULLCONTENT`) so screenshots carry the modern Windows 10/11 flat
/// chrome instead of the legacy Basic title bar.
pub fn capture_dialog_rgba(hwnd: isize) -> Result<(u32, u32, Vec<u8>), String> {
    flush_window_paint(hwnd);
    match capture_window_rgba_inner(hwnd, false) {
        Ok(capture) => Ok(capture),
        Err(_) => capture_window_print(hwnd),
    }
}

/// Captures a **GDI dialog** by sending `WM_PRINT` (`PrintWindow` with flag 0).
///
/// Unlike `PW_RENDERFULLCONTENT` this synchronously walks the dialog and every
/// child control through `WM_PRINTCLIENT`, so it works even for freshly created
/// windows and for windows larger than the screen (e.g. 200% DPI dialogs).
pub fn capture_dialog_gdi_rgba(hwnd: isize) -> Result<(u32, u32, Vec<u8>), String> {
    flush_window_paint(hwnd);
    capture_window_print(hwnd)
}

/// Captures a dialog with `PW_RENDERFULLCONTENT` only (no GDI fallback).
pub fn capture_dialog_dwm_rgba(hwnd: isize) -> Result<(u32, u32, Vec<u8>), String> {
    flush_window_paint(hwnd);
    capture_window_rgba_inner(hwnd, false)
}

fn capture_window_print(hwnd: isize) -> Result<(u32, u32, Vec<u8>), String> {
    let (_, _, w, h) =
        window_rect_screen(hwnd).ok_or_else(|| "GetWindowRect failed".to_string())?;
    if w <= 0 || h <= 0 {
        return Err("window has empty bounds".to_string());
    }
    unsafe {
        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            return Err("GetDC(null) failed".to_string());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmp = CreateCompatibleBitmap(screen_dc, w, h);
        if mem_dc.is_null() || bmp.is_null() {
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            if !mem_dc.is_null() {
                DeleteDC(mem_dc);
            }
            ReleaseDC(null_mut(), screen_dc);
            return Err("CreateCompatibleBitmap failed".to_string());
        }
        let old = SelectObject(mem_dc, bmp);
        let mut ok = PrintWindow(hwnd_from_isize(hwnd), mem_dc, 0);
        if ok == 0 {
            ok = PrintWindow(hwnd_from_isize(hwnd), mem_dc, PW_RENDERFULLCONTENT);
        }
        let res = if ok != 0 {
            read_dib_rgba(mem_dc, bmp, w, h, false)
        } else {
            Err("PrintWindow failed".to_string())
        };
        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);
        res
    }
}

/// Sets the calling thread's `VK_SHIFT` state (what `IsDialogMessageW` reads
/// through `GetKeyState`) without touching the physical keyboard.
pub fn set_thread_shift_state(down: bool) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardState, SetKeyboardState, VK_SHIFT,
    };
    let mut state = [0u8; 256];
    unsafe {
        if GetKeyboardState(state.as_mut_ptr()) != 0 {
            state[VK_SHIFT as usize] = if down { 0x80 } else { 0 };
            SetKeyboardState(state.as_ptr());
        }
    }
}

/// Capture an individual window cleanly via PrintWindow(PW_RENDERFULLCONTENT) as RGBA8 (alpha forced opaque).
pub fn capture_window_rgba(hwnd: isize) -> Result<(u32, u32, Vec<u8>), String> {
    capture_window_rgba_inner(hwnd, false)
}

/// Capture an individual window via PrintWindow(PW_RENDERFULLCONTENT) preserving alpha channel when present.
pub fn capture_window_rgba_raw_alpha(hwnd: isize) -> Result<(u32, u32, Vec<u8>), String> {
    capture_window_rgba_inner(hwnd, true)
}

fn capture_window_rgba_inner(hwnd: isize, preserve_alpha: bool) -> Result<(u32, u32, Vec<u8>), String> {
    let (_, _, w, h) =
        window_rect_screen(hwnd).ok_or_else(|| "GetWindowRect failed".to_string())?;
    if w <= 0 || h <= 0 {
        return Err("window has empty bounds".to_string());
    }
    unsafe {
        let screen_dc = GetDC(null_mut());
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmp = CreateCompatibleBitmap(screen_dc, w, h);
        if mem_dc.is_null() || bmp.is_null() {
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            if !mem_dc.is_null() {
                DeleteDC(mem_dc);
            }
            ReleaseDC(null_mut(), screen_dc);
            return Err("CreateCompatibleBitmap failed".to_string());
        }
        let old = SelectObject(mem_dc, bmp);
        let ok = PrintWindow(hwnd_from_isize(hwnd), mem_dc, PW_RENDERFULLCONTENT);
        let res = if ok != 0 {
            read_dib_rgba(mem_dc, bmp, w, h, preserve_alpha)
        } else {
            Err("PrintWindow failed".to_string())
        };
        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);
        res
    }
}

unsafe fn read_dib_rgba(
    dc: HDC,
    bmp: HBITMAP,
    w: i32,
    h: i32,
    preserve_alpha: bool,
) -> Result<(u32, u32, Vec<u8>), String> {
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [std::mem::zeroed(); 1],
    };
    let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
    let lines = GetDIBits(
        dc,
        bmp,
        0,
        h as u32,
        bgra.as_mut_ptr().cast(),
        &mut bmi,
        DIB_RGB_COLORS,
    );
    if lines == 0 {
        return Err("GetDIBits failed".to_string());
    }
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
        if !preserve_alpha {
            px[3] = 255;
        }
    }
    Ok((w as u32, h as u32, bgra))
}
pub mod platform;

/// Copies UTF-16 text to the Windows clipboard (used by the modeless Log window).
pub fn set_clipboard_text(text: &str) {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return;
        }
        EmptyClipboard();
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if !handle.is_null() {
            let target = GlobalLock(handle);
            if !target.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), target.cast::<u16>(), wide.len());
                GlobalUnlock(handle);
                SetClipboardData(CF_UNICODETEXT, handle);
            }
        }
        CloseClipboard();
    }
}

/// Creates a plain top-level owner window for the automated UI probe.
pub fn create_probe_host_window(title: &str, width: i32, height: i32) -> Result<isize, String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, LoadCursorW, RegisterClassExW, ShowWindow,
        WNDCLASSEXW, WS_OVERLAPPEDWINDOW, WS_VISIBLE, SW_SHOWNA, IDC_ARROW,
    };
    use windows_sys::Win32::Graphics::Gdi::{GetSysColorBrush, COLOR_WINDOW};
    use std::ptr::null_mut;
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class_name = to_wide_null("YukiNES_ProbeHost");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(DefWindowProcW),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc);
        let text = to_wide_null(title);
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            text.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            80,
            80,
            width,
            height,
            null_mut(),
            null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err("could not create the probe host window".to_string());
        }
        ShowWindow(hwnd, SW_SHOWNA);
        Ok(hwnd as isize)
    }
}

pub fn destroy_window(hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow;
    unsafe {
        DestroyWindow(hwnd_from_isize(hwnd));
    }
}

/// Win32-only message pump used by the automated UI probe (no SDL needed).
pub fn pump_messages(active_dialog: Option<isize>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, IsDialogMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        for _ in 0..512 {
            if PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) == 0 {
                break;
            }
            if let Some(dialog) = active_dialog {
                if dialog != 0 && IsDialogMessageW(hwnd_from_isize(dialog), &msg) != 0 {
                    continue;
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

pub fn is_window_enabled(hwnd: isize) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    unsafe { IsWindowEnabled(hwnd_from_isize(hwnd)) != 0 }
}

pub fn class_name_of(hwnd: isize) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut buffer = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd_from_isize(hwnd), buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

pub fn window_text_of(hwnd: isize) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowTextLengthW, GetWindowTextW,
    };
    unsafe {
        let len = GetWindowTextLengthW(hwnd_from_isize(hwnd));
        if len <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; len as usize + 1];
        let read = GetWindowTextW(
            hwnd_from_isize(hwnd),
            buffer.as_mut_ptr(),
            buffer.len() as i32,
        );
        String::from_utf16_lossy(&buffer[..read.max(0) as usize])
    }
}

pub fn focus_hwnd() -> isize {
    unsafe { GetFocus() as isize }
}

/// Measures the rendered width of `text` with the dialog message font (DIP-free:
/// returns physical pixels for the given DPI).
pub fn measure_text_width(text: &str, dpi: u32) -> i32 {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetTextExtentPoint32W,
        SelectObject,
    };
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return 0;
        }
        let font = dialog::create_message_font_for_dpi(dpi);
        let previous = if font.is_null() {
            std::ptr::null_mut()
        } else {
            SelectObject(dc, font as *mut _)
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut size = windows_sys::Win32::Foundation::SIZE { cx: 0, cy: 0 };
        let ok = GetTextExtentPoint32W(dc, wide.as_ptr(), wide.len() as i32, &mut size);
        if !font.is_null() {
            SelectObject(dc, previous);
            DeleteObject(font);
        }
        DeleteDC(dc);
        if ok == 0 {
            0
        } else {
            size.cx
        }
    }
}

/// Makes `hwnd` the active + focused window (probe/test helper).
pub fn activate_window(hwnd: isize) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SetActiveWindow, SetFocus};
    use windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
    unsafe {
        let target = hwnd_from_isize(hwnd);
        SetForegroundWindow(target);
        SetActiveWindow(target);
        SetFocus(target);
    }
}

/// True when `child` is `parent` itself or one of its descendants.
pub fn is_descendant(parent: isize, child: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::IsChild;
    if parent == 0 || child == 0 {
        return false;
    }
    if parent == child {
        return true;
    }
    unsafe { IsChild(hwnd_from_isize(parent), hwnd_from_isize(child)) != 0 }
}

