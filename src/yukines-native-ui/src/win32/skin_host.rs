use crate::win32::{set_window_rect_screen, to_wide_null, window_dpi, window_rect_screen};
use crate::{skin::SkinSpec, RectI32, SkinGeometrySpec, SkinHitResult, UiEvent};
use std::ptr::null_mut;
use std::sync::mpsc::Sender;
use std::sync::Once;
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, CreateCompatibleDC, CreateDIBSection, CreateSolidBrush, DeleteDC, DeleteObject,
    ExtCreateRegion, GetDC, ReleaseDC, ScreenToClient, SelectObject, SetWindowRgn, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HRGN, RGNDATA, RGNDATAHEADER,
    AC_SRC_ALPHA, AC_SRC_OVER, RDH_RECTANGLES,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetCapture, GetFocus, ReleaseCapture, SetActiveWindow, SetCapture, SetFocus,
    VK_ESCAPE, VK_MENU,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BeginDeferWindowPos, CreateWindowExW, DefWindowProcW, DeferWindowPos, DestroyWindow,
    DispatchMessageW, EndDeferWindowPos, GetMessageW, GetWindowLongPtrW, GetWindowRect,
    LoadCursorW, LoadIconW, PostQuitMessage, RegisterClassExW, SendMessageW, SetForegroundWindow,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    UpdateLayeredWindow, CREATESTRUCTW, CS_DBLCLKS, GWLP_USERDATA, HTCAPTION, HTCLIENT,
    HTTRANSPARENT, IDC_ARROW, LWA_ALPHA, MINMAXINFO, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SW_HIDE, SW_SHOW, SW_SHOWNA, ULW_ALPHA, WINDOWPOS, WM_CANCELMODE, WM_CAPTURECHANGED,
    WM_CLOSE, WM_CONTEXTMENU, WM_CREATE, WM_DROPFILES, WM_ERASEBKGND, WM_GETMINMAXINFO,
    WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_MOVING, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN,
    WM_NCRBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETFOCUS, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WM_WINDOWPOSCHANGED, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_ACCEPTFILES, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
};

static REGISTER_SKIN_CLASSES: Once = Once::new();
static REGISTER_TARGET_CLASS: Once = Once::new();
const APP_ICON_RESOURCE_ID: u16 = 1;

fn ensure_skin_classes(hinst: HINSTANCE) {
    REGISTER_SKIN_CLASSES.call_once(|| unsafe {
        let art_cls = to_wide_null("YukiNES_SkinHost");
        let wc_art = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(skin_art_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: LoadIconW(hinst, APP_ICON_RESOURCE_ID as usize as *const u16),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: art_cls.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc_art);

        let vp_cls = to_wide_null("YukiNES_SkinViewport");
        let wc_vp = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(skin_vp_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: vp_cls.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc_vp);
    });
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct SkinClickStats {
    pub artwork_clicks: u32,
    pub menu_button_clicks: u32,
    pub right_clicks: u32,
    pub viewport_clicks: u32,
}

#[derive(Clone, Copy)]
struct SkinDrag {
    origin: (i32, i32),
    anchor: POINT,
}

struct SkinArtState {
    geometry: SkinGeometrySpec,
    skin_scale: f64,
    max_scale: f64,
    viewport_opacity: f64,
    skin_opacity: f64,
    artwork_w: i32,
    artwork_h: i32,
    viewport_hwnd: HWND,
    moving_guard: bool,
    drag: Option<SkinDrag>,
    menu_button_pressed: bool,
    rbutton_pressed: bool,
    layered_initialized: bool,
    last_layered_w: i32,
    last_layered_h: i32,
    last_layered_opacity_byte: u8,
    last_vp_alpha: Option<u8>,
    last_vp_visible: Option<bool>,
    layered_updates: u64,
    // Only an explicitly instrumented probe window retains the uploaded pixels.
    probe_pixels: Option<std::cell::RefCell<Vec<u8>>>,
    event_tx: Sender<UiEvent>,
    clicks: std::sync::Arc<std::sync::Mutex<SkinClickStats>>,
}

struct SkinVpState {
    event_tx: Sender<UiEvent>,
    owner_hwnd: HWND,
    rbutton_pressed: bool,
    clicks: std::sync::Arc<std::sync::Mutex<SkinClickStats>>,
}

impl SkinArtState {
    fn scaled_rect(&self, r: RectI32) -> RectI32 {
        let sx = self.artwork_w as f64 / self.geometry.design_w as f64;
        let sy = self.artwork_h as f64 / self.geometry.design_h as f64;
        let l = (r.x as f64 * sx).round() as i32;
        let t = (r.y as f64 * sy).round() as i32;
        let rr = ((r.x + r.w) as f64 * sx).round() as i32;
        let b = ((r.y + r.h) as f64 * sy).round() as i32;
        RectI32 {
            x: l,
            y: t,
            w: (rr - l).max(0),
            h: (b - t).max(0),
        }
    }

    fn sync_viewport_rect(&self, artwork: HWND) -> bool {
        let Some((x, y, _, _)) = window_rect_screen(artwork as isize) else {
            return false;
        };
        let aperture = self.scaled_rect(self.geometry.viewport_design);
        let viewport = self.viewport_hwnd as isize;
        let x = x + aperture.x;
        let y = y + aperture.y;
        let w = aperture.w.max(1);
        let h = aperture.h.max(1);
        window_rect_screen(viewport) == Some((x, y, w, h))
            || set_window_rect_screen(viewport, x, y, w, h)
    }
}

unsafe extern "system" fn skin_art_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            super::detach_key_window_ime(hwnd);
            let cs = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            0
        }
        WM_DROPFILES => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const SkinArtState;
            super::file_drop::dispatch(hwnd, wparam, ptr.as_ref().map(|s| &s.event_tx));
            0
        }
        WM_CLOSE | WM_SETFOCUS | WM_KILLFOCUS | WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinArtState;
            if msg == WM_KEYDOWN && wparam == VK_ESCAPE as usize {
                if let Some(drag) = end_skin_drag(ptr, hwnd) {
                    apply_move_batch(ptr, hwnd, drag.origin.0, drag.origin.1);
                    return 0;
                }
            }
            if msg == WM_KILLFOCUS {
                end_skin_drag(ptr, hwnd);
            }
            if let Some(state) = ptr.as_mut() {
                if msg == WM_KILLFOCUS {
                    state.menu_button_pressed = false;
                    state.rbutton_pressed = false;
                }
                let event = match msg {
                    WM_CLOSE => Some(UiEvent::CloseRequested),
                    WM_SETFOCUS => Some(UiEvent::FocusGained),
                    WM_KILLFOCUS => Some(UiEvent::FocusLost),
                    _ => skin_logical_key(msg, wparam, lparam),
                };
                if let Some(event) = event { let _ = state.event_tx.send(event); }
            }
            // Enter is consumed by the shortcut pump. The Alt press and release
            // can land on different windows, and the skin has no menu bar.
            if msg == WM_CLOSE || (matches!(msg, WM_SYSKEYDOWN | WM_SYSKEYUP) && wparam == VK_MENU as usize) {
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CANCELMODE => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinArtState;
            end_skin_drag(ptr, hwnd);
            if let Some(state) = ptr.as_mut() {
                state.menu_button_pressed = false;
                state.rbutton_pressed = false;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CAPTURECHANGED => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinArtState;
            if let Some(state) = ptr.as_mut() {
                state.drag = None;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CONTEXTMENU => 0,
        WM_ERASEBKGND => 1,
        WM_GETMINMAXINFO => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const SkinArtState;
            let res = DefWindowProcW(hwnd, msg, wparam, lparam);
            if !ptr.is_null() && lparam != 0 {
                let s = &*ptr;
                let dpi = window_dpi(hwnd as isize) as f64 / 96.0;
                let max_w = (s.geometry.design_w as f64 * s.max_scale * dpi).ceil() as i32;
                let max_h = (s.geometry.design_h as f64 * s.max_scale * dpi).ceil() as i32;
                let mmi = &mut *(lparam as *mut MINMAXINFO);
                mmi.ptMaxTrackSize.x = mmi.ptMaxTrackSize.x.max(max_w);
                mmi.ptMaxTrackSize.y = mmi.ptMaxTrackSize.y.max(max_h);
            }
            res
        }
        WM_NCHITTEST => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const SkinArtState;
            if !ptr.is_null() {
                let s = &*ptr;
                let mut pt = mouse_point(lparam);
                ScreenToClient(hwnd, &mut pt);
                return match s.geometry.hit_test(
                    pt.x,
                    pt.y,
                    s.artwork_w,
                    s.artwork_h,
                    s.viewport_opacity,
                ) {
                    SkinHitResult::Drag => HTCAPTION as isize,
                    SkinHitResult::Client => HTCLIENT as isize,
                    SkinHitResult::Transparent => HTTRANSPARENT as isize,
                };
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wparam == HTCAPTION as usize => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinArtState;
            if ptr.as_ref().is_some_and(|s| !s.viewport_hwnd.is_null()) {
                // Capture the skin drag ourselves so Windows cannot clamp its invisible caption.
                let mut anchor = mouse_point(lparam);
                if let Some((x, y, _, _)) = window_rect_screen(hwnd as isize) {
                    if ScreenToClient(hwnd, &mut anchor) != 0 {
                        SetCapture(hwnd);
                        if GetCapture() == hwnd {
                            (*ptr).drag = Some(SkinDrag {
                                origin: (x, y),
                                anchor,
                            });
                        }
                    }
                }
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCRBUTTONUP => {
            if wparam as u32 == HTCAPTION {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const SkinArtState;
                if !ptr.is_null() {
                    let s = &*ptr;
                    if let Ok(mut c) = s.clicks.lock() {
                        c.right_clicks += 1;
                    }
                    let mut pt = mouse_point(lparam);
                    ScreenToClient(hwnd, &mut pt);
                    let _ = s.event_tx.send(UiEvent::SkinMenuRequested {
                        client_x: pt.x,
                        client_y: pt.y,
                    });
                    return 0;
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_RBUTTONDOWN => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinArtState;
            if let Some(s) = ptr.as_mut() {
                // Defer opening TrackPopupMenuEx until WM_RBUTTONUP so releasing the mouse
                // button never immediately dismisses the freshly opened popup menu.
                s.rbutton_pressed = true;
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_RBUTTONUP => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinArtState;
            if let Some(s) = ptr.as_mut() {
                if s.rbutton_pressed {
                    s.rbutton_pressed = false;
                    if let Ok(mut c) = s.clicks.lock() {
                        c.right_clicks += 1;
                    }
                    let x = (lparam & 0xFFFF) as i16 as i32;
                    let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                    let _ = s.event_tx.send(UiEvent::SkinMenuRequested {
                        client_x: x,
                        client_y: y,
                    });
                }
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinArtState;
            if let Some(s) = ptr.as_mut() {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                let on_menu_btn = s.scaled_rect(s.geometry.menu_button_design).contains(x, y);
                s.menu_button_pressed = on_menu_btn;
                if let Ok(mut c) = s.clicks.lock() {
                    if on_menu_btn {
                        c.menu_button_clicks += 1;
                    } else if s.viewport_opacity > 0.0
                        && s.scaled_rect(s.geometry.viewport_design).contains(x, y)
                    {
                        c.viewport_clicks += 1;
                    } else {
                        c.artwork_clicks += 1;
                    }
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinArtState;
            if let Some(drag) = ptr.as_ref().and_then(|state| state.drag) {
                drag_skin_to_cursor(ptr, hwnd, drag, lparam);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONUP => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinArtState;
            if let Some(drag) = end_skin_drag(ptr, hwnd) {
                drag_skin_to_cursor(ptr, hwnd, drag, lparam);
                return 0;
            }
            if let Some(s) = ptr.as_mut() {
                let was_menu_btn = s.menu_button_pressed;
                s.menu_button_pressed = false;
                if was_menu_btn {
                    let x = (lparam & 0xFFFF) as i16 as i32;
                    let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                    let mb = s.scaled_rect(s.geometry.menu_button_design);
                    if mb.contains(x, y) {
                        // Anchor directly below the menu button.
                        let _ = s.event_tx.send(UiEvent::SkinMenuRequested {
                            client_x: mb.x,
                            client_y: mb.bottom(),
                        });
                    }
                }
            }
            0
        }
        WM_MOVING => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinArtState;
            if !ptr.is_null() && lparam != 0 {
                let proposed = &*(lparam as *const RECT);
                if apply_move_batch(ptr, hwnd, proposed.left, proposed.top) {
                    let _ = (*ptr).event_tx.send(UiEvent::SkinMoved {
                        x: proposed.left,
                        y: proposed.top,
                    });
                    return 1;
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_WINDOWPOSCHANGED if lparam != 0 => {
            let pos = &*(lparam as *const WINDOWPOS);
            if pos.flags & SWP_NOMOVE == 0 {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const SkinArtState;
                if let Some(state) = ptr.as_ref() {
                    // The native move loop can commit a different position after WM_MOVING.
                    if !state.moving_guard && !state.viewport_hwnd.is_null() {
                        state.sync_viewport_rect(hwnd);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCDESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinArtState;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn mouse_point(lparam: LPARAM) -> POINT {
    POINT {
        x: lparam as i16 as i32,
        y: (lparam >> 16) as i16 as i32,
    }
}

unsafe fn end_skin_drag(ptr: *mut SkinArtState, artwork: HWND) -> Option<SkinDrag> {
    let drag = ptr.as_mut()?.drag.take()?;
    if GetCapture() == artwork {
        ReleaseCapture();
    }
    Some(drag)
}

unsafe fn drag_skin_to_cursor(ptr: *mut SkinArtState, artwork: HWND, drag: SkinDrag, lparam: LPARAM) {
    let mut cursor = mouse_point(lparam);
    if (cursor.x, cursor.y) == (drag.anchor.x, drag.anchor.y)
        || ClientToScreen(artwork, &mut cursor) == 0
    {
        return;
    }
    let x = cursor.x - drag.anchor.x;
    let y = cursor.y - drag.anchor.y;
    if apply_move_batch(ptr, artwork, x, y) {
        let _ = (*ptr).event_tx.send(UiEvent::SkinMoved { x, y });
    }
}

/// Batches the artwork and owned viewport move so the layered windows move together.
unsafe fn apply_move_batch(ptr: *mut SkinArtState, artwork: HWND, x: i32, y: i32) -> bool {
    let state = &*ptr;
    let viewport = state.viewport_hwnd;
    if viewport.is_null() || state.moving_guard {
        return false;
    }
    let vp = state.scaled_rect(state.geometry.viewport_design);
    const FLAGS: u32 = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    let batch = BeginDeferWindowPos(2);
    if batch.is_null() {
        return false;
    }
    let batch = DeferWindowPos(batch, artwork, null_mut(), x, y, 0, 0, FLAGS);
    if batch.is_null() {
        return false;
    }
    let batch = DeferWindowPos(batch, viewport, null_mut(), x + vp.x, y + vp.y, 0, 0, FLAGS);
    if batch.is_null() {
        return false;
    }
    (*ptr).moving_guard = true;
    let moved = EndDeferWindowPos(batch) != 0;
    (*ptr).moving_guard = false;
    moved && (*ptr).sync_viewport_rect(artwork)
}

unsafe extern "system" fn skin_vp_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            0
        }
        WM_ERASEBKGND => 1,
        WM_DROPFILES => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const SkinVpState;
            super::file_drop::dispatch(hwnd, wparam, ptr.as_ref().map(|s| &s.event_tx));
            0
        }
        WM_MOUSEACTIVATE => 3, // MA_NOACTIVATE
        WM_CONTEXTMENU => 0,
        WM_CANCELMODE => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinVpState;
            if let Some(state) = ptr.as_mut() {
                state.rbutton_pressed = false;
            }
            0
        }
        WM_RBUTTONDOWN => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinVpState;
            if let Some(state) = ptr.as_mut() {
                state.rbutton_pressed = !super::pump::raw_mouse_active();
            }
            0
        }
        WM_RBUTTONUP => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinVpState;
            if let Some(state) = ptr.as_mut() {
                if std::mem::take(&mut state.rbutton_pressed) && !super::pump::raw_mouse_active() {
                    if let Ok(mut c) = state.clicks.lock() {
                        c.right_clicks += 1;
                    }
                    let mut pt = POINT {
                        x: lparam as i16 as i32,
                        y: (lparam >> 16) as i16 as i32,
                    };
                    if !state.owner_hwnd.is_null() {
                        ClientToScreen(hwnd, &mut pt);
                        ScreenToClient(state.owner_hwnd, &mut pt);
                    }
                    let _ = state.event_tx.send(UiEvent::SkinMenuRequested {
                        client_x: pt.x,
                        client_y: pt.y,
                    });
                }
            }
            0
        }
        windows_sys::Win32::UI::WindowsAndMessaging::WM_SETCURSOR
            if super::platform::game_cursor_hidden(hwnd as isize) => 1,
        WM_MOUSEMOVE | WM_LBUTTONUP | WM_LBUTTONDOWN => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const SkinVpState;
            if let Some(state) = ptr.as_ref() {
                let x = lparam as i16 as i32;
                let y = (lparam >> 16) as i16 as i32;
                let button = crate::MouseBtn::Left;
                let event = match msg {
                    WM_MOUSEMOVE => UiEvent::GameMouseMove { x, y },
                    WM_LBUTTONUP => UiEvent::GameMouseUp { button, x, y },
                    _ => {
                        if let Ok(mut c) = state.clicks.lock() { c.viewport_clicks += 1; }
                        if !state.owner_hwnd.is_null() { SetForegroundWindow(state.owner_hwnd); }
                        UiEvent::GameMouseDown { button, x, y }
                    }
                };
                let _ = state.event_tx.send(event);
            }
            0
        }
        WM_NCDESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SkinVpState;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub struct SkinHostWindow {
    mode: SkinHostMode,
    artwork_hwnd: HWND,
    viewport_hwnd: HWND,
    clicks: std::sync::Arc<std::sync::Mutex<SkinClickStats>>,
    scale: f64,
    viewport_opacity: f64,
    skin_opacity: f64,
    max_texture_dim: u32,
    visible: bool,
    viewport_window_alpha: u8,
    design_w: u32,
    design_h: u32,
    viewport_design: RectI32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkinHostMode {
    /// Single HWND using Premultiplied DirectComposition + SetWindowRgn synced with alpha & visible viewport.
    OptionASingleHwndDcompRgn,
    /// Dual-host: per-pixel WS_EX_LAYERED artwork HWND + owned uniform-alpha/opaque viewport HWND synced via DeferWindowPos.
    OptionBDualHostLayered,
}
impl SkinHostWindow {
    pub fn create(params: SkinSpec, event_tx: Sender<UiEvent>) -> Result<Self, String> {
        Self::create_for_mode(SkinHostMode::OptionBDualHostLayered, params, event_tx)
    }

    /// Only the native diagnostics compare alternate presentation paths.
    pub(crate) fn create_for_mode(
        mode: SkinHostMode, params: SkinSpec, event_tx: Sender<UiEvent>,
    ) -> Result<Self, String> {
        let SkinSpec {
            geometry,
            skin_scale,
            max_scale,
            viewport_opacity,
            skin_opacity,
            pos_x,
            pos_y,
            max_texture_dim,
        } = params;
        let limit = if max_texture_dim == 0 {
            u32::MAX
        } else {
            max_texture_dim
        };
        let dpi_scale = 1.0;
        let layout_scale = skin_scale * dpi_scale;
        let canvas_w = (geometry.design_w as f64 * layout_scale).round().max(1.0);
        let canvas_h = (geometry.design_h as f64 * layout_scale).round().max(1.0);
        let vp_w = (geometry.viewport_design.w as f64 * layout_scale).round().max(1.0);
        let vp_h = (geometry.viewport_design.h as f64 * layout_scale).round().max(1.0);
        for (label, w, h) in [
            ("skin canvas", canvas_w, canvas_h),
            ("skin viewport", vp_w, vp_h),
        ] {
            if w > f64::from(limit) || h > f64::from(limit) {
                return Err(format!(
                    "{label} {w:.0}x{h:.0} exceeds the GPU texture limit of {limit}px; \
                     open the normal window instead"
                ));
            }
        }
        let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
        ensure_skin_classes(hinst);

        let clicks = std::sync::Arc::new(std::sync::Mutex::new(SkinClickStats::default()));
        let art_cls = to_wide_null("YukiNES_SkinHost");
        let title_w = to_wide_null("YukiNES Skin");

        let ex_style = match mode {
            SkinHostMode::OptionASingleHwndDcompRgn => WS_EX_NOREDIRECTIONBITMAP,
            SkinHostMode::OptionBDualHostLayered => WS_EX_LAYERED,
        };

        let init_w = (geometry.design_w as f64 * skin_scale).round() as i32;
        let init_h = (geometry.design_h as f64 * skin_scale).round() as i32;
        let design_w = geometry.design_w;
        let design_h = geometry.design_h;
        let viewport_design = geometry.viewport_design;

        let art_state = Box::into_raw(Box::new(SkinArtState {
            geometry,
            skin_scale,
            max_scale,
            viewport_opacity,
            skin_opacity,
            artwork_w: init_w,
            artwork_h: init_h,
            viewport_hwnd: null_mut(),
            moving_guard: false,
            drag: None,
            menu_button_pressed: false,
            rbutton_pressed: false,
            layered_initialized: false,
            last_layered_w: 0,
            last_layered_h: 0,
            last_layered_opacity_byte: 0,
            last_vp_alpha: None,
            last_vp_visible: None,
            layered_updates: 0,
            probe_pixels: None,
            event_tx: event_tx.clone(),
            clicks: std::sync::Arc::clone(&clicks),
        }));

        let artwork_hwnd = unsafe {
            CreateWindowExW(
                ex_style | WS_EX_ACCEPTFILES,
                art_cls.as_ptr(),
                title_w.as_ptr(),
                WS_POPUP | WS_VISIBLE,
                pos_x,
                pos_y,
                init_w,
                init_h,
                null_mut(),
                null_mut(),
                hinst,
                art_state.cast(),
            )
        };
        if artwork_hwnd.is_null() {
            unsafe { drop(Box::from_raw(art_state)) };
            return Err("Failed to create skin artwork HWND".to_string());
        }

        let viewport_hwnd = if mode == SkinHostMode::OptionBDualHostLayered {
            let vp_cls = to_wide_null("YukiNES_SkinViewport");
            let vp_state = Box::into_raw(Box::new(SkinVpState {
                owner_hwnd: artwork_hwnd,
                rbutton_pressed: false,
                event_tx,
                clicks: std::sync::Arc::clone(&clicks),
            }));
            let vp_h = unsafe {
                CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_ACCEPTFILES,
                    vp_cls.as_ptr(),
                    std::ptr::null(),
                    WS_POPUP,
                    pos_x,
                    pos_y,
                    100,
                    100,
                    artwork_hwnd,
                    null_mut(),
                    hinst,
                    vp_state.cast(),
                )
            };
            if vp_h.is_null() {
                unsafe {
                    drop(Box::from_raw(vp_state));
                    DestroyWindow(artwork_hwnd);
                }
                return Err("Failed to create owned skin viewport HWND".to_string());
            }
            unsafe {
                (*art_state).viewport_hwnd = vp_h;
            }
            vp_h
        } else {
            null_mut()
        };

        let mut host = Self {
            mode,
            artwork_hwnd,
            viewport_hwnd,
            clicks,
            scale: skin_scale,
            viewport_opacity,
            skin_opacity,
            max_texture_dim: limit,
            visible: true,
            viewport_window_alpha: 255,
            design_w,
            design_h,
            viewport_design,
        };
        host.apply_visual_and_region(skin_scale, viewport_opacity, skin_opacity)?;
        Ok(host)
    }

    /// Keep the viewport above the artwork even when both inherited the same style.
    pub fn set_always_on_top(&self, enabled: bool) -> Result<(), String> {
        super::set_topmost(self.artwork_hwnd(), enabled)?;
        if !self.viewport_hwnd.is_null() {
            super::set_topmost(self.viewport_hwnd as isize, enabled)?;
        }
        Ok(())
    }

    /// Shows/hides both hosts together (fullscreen round-trip and skin suspend).
    pub fn set_visible(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        let show_vp = visible && self.viewport_opacity > 0.0;
        unsafe {
            let ptr = GetWindowLongPtrW(self.artwork_hwnd, GWLP_USERDATA) as *mut SkinArtState;
            if !visible {
                end_skin_drag(ptr, self.artwork_hwnd);
            }
            if let Some(state) = ptr.as_mut() {
                state.last_vp_visible = Some(show_vp);
            }
            // The artwork owns keyboard input. Activate it before showing the
            // non-activating viewport and before the fullscreen window hides.
            if visible {
                ShowWindow(self.artwork_hwnd, SW_SHOW);
                if GetActiveWindow() != self.artwork_hwnd {
                    SetActiveWindow(self.artwork_hwnd);
                }
                if GetFocus() != self.artwork_hwnd {
                    SetFocus(self.artwork_hwnd);
                }
            }
            if !self.viewport_hwnd.is_null() {
                ShowWindow(
                    self.viewport_hwnd,
                    if show_vp { SW_SHOWNA } else { SW_HIDE },
                );
            }
            if !visible {
                ShowWindow(self.artwork_hwnd, SW_HIDE);
            }
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn scale(&self) -> f64 {
        self.scale
    }

    pub fn viewport_opacity(&self) -> f64 {
        self.viewport_opacity
    }

    pub fn skin_opacity(&self) -> f64 {
        self.skin_opacity
    }

    /// Constant alpha applied by the layered-window compositor. `255` means the GPU viewport
    /// layer performs the single `viewportOpacity` multiply instead (premultiplied swapchain).
    pub fn set_viewport_window_alpha(&mut self, alpha: u8) -> Result<(), String> {
        self.viewport_window_alpha = alpha;
        let viewport = self.viewport_opacity;
        let skin = self.skin_opacity;
        self.apply_visual_and_region(self.scale, viewport, skin)
    }

    /// Applies scale, viewport/skin opacity, and layered viewport alpha in a single pass.
    pub fn set_visuals(
        &mut self,
        scale: f64,
        viewport: f64,
        skin: f64,
        viewport_window_alpha: u8,
    ) -> Result<(), String> {
        self.viewport_window_alpha = viewport_window_alpha;
        self.apply_visual_and_region(scale, viewport, skin)
    }

    pub fn layered_update_count(&self) -> u64 {
        unsafe {
            let ptr = GetWindowLongPtrW(self.artwork_hwnd, GWLP_USERDATA) as *const SkinArtState;
            if ptr.is_null() {
                0
            } else {
                (*ptr).layered_updates
            }
        }
    }

    pub fn viewport_window_alpha(&self) -> u8 {
        self.viewport_window_alpha
    }

    /// Moves both hosts through the same batched path used by skin dragging.
    pub fn move_to(&self, x: i32, y: i32) -> bool {
        unsafe {
            let ptr = GetWindowLongPtrW(self.artwork_hwnd, GWLP_USERDATA) as *mut SkinArtState;
            if ptr.is_null() {
                return false;
            }
            apply_move_batch(ptr, self.artwork_hwnd, x, y)
        }
    }

    pub fn viewport_position(&self) -> (i32, i32) {
        if self.viewport_hwnd.is_null() {
            return (0, 0);
        }
        unsafe {
            let mut wr = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetWindowRect(self.viewport_hwnd, &mut wr);
            (wr.left, wr.top)
        }
    }

    pub fn artwork_position(&self) -> (i32, i32) {
        unsafe {
            let mut wr = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetWindowRect(self.artwork_hwnd, &mut wr);
            (wr.left, wr.top)
        }
    }

    pub(crate) fn mode(&self) -> SkinHostMode {
        self.mode
    }

    pub(crate) fn artwork_hwnd(&self) -> isize {
        self.artwork_hwnd as isize
    }

    pub(crate) fn render_surface_hwnd(&self) -> isize {
        match self.mode {
            SkinHostMode::OptionASingleHwndDcompRgn => self.artwork_hwnd as isize,
            SkinHostMode::OptionBDualHostLayered => self.viewport_hwnd as isize,
        }
    }

    pub fn input_scale(&self) -> f64 {
        self.scale * f64::from(window_dpi(self.artwork_hwnd())) / 96.0
    }

    pub fn viewport_input_rect(&self) -> RectI32 {
        self.viewport_rect_client()
    }

    pub fn hit_test(&self, x: i32, y: i32) -> SkinHitResult {
        let (left, top) = self.artwork_position();
        let pos = super::pack_lparam(x + left, y + top);
        match unsafe { SendMessageW(self.artwork_hwnd, WM_NCHITTEST, 0, pos) } as u32 {
            HTCAPTION => SkinHitResult::Drag,
            HTCLIENT => SkinHitResult::Client,
            _ => SkinHitResult::Transparent,
        }
    }

    pub(crate) fn observe_artwork(&mut self) -> Result<(), String> {
        let ptr = unsafe { GetWindowLongPtrW(self.artwork_hwnd, GWLP_USERDATA) as *mut SkinArtState };
        let state = unsafe { ptr.as_mut() }.ok_or("Missing skin window")?;
        state.probe_pixels = Some(Default::default());
        state.layered_initialized = false;
        Ok(())
    }

    pub(crate) fn artwork_rgba(&self) -> Result<crate::probe::Pixels, String> {
        let ptr = unsafe { GetWindowLongPtrW(self.artwork_hwnd, GWLP_USERDATA) as *const SkinArtState };
        let state = unsafe { ptr.as_ref() }.ok_or("Missing skin window")?;
        let pixels = state.probe_pixels.as_ref().ok_or("Artwork observation is disabled")?.borrow();
        let (w, h) = self.artwork_size();
        if pixels.len() != w as usize * h as usize * 4 {
            return Err("No matching artwork upload".into());
        }
        Ok((w as u32, h as u32, pixels.clone()))
    }

    pub fn viewport_rect_client(&self) -> RectI32 {
        unsafe {
            let ptr = GetWindowLongPtrW(self.artwork_hwnd, GWLP_USERDATA) as *const SkinArtState;
            let s = &*ptr;
            s.scaled_rect(s.geometry.viewport_design)
        }
    }

    pub fn menu_button_rect_client(&self) -> RectI32 {
        unsafe {
            let ptr = GetWindowLongPtrW(self.artwork_hwnd, GWLP_USERDATA) as *const SkinArtState;
            let s = &*ptr;
            s.scaled_rect(s.geometry.menu_button_design)
        }
    }

    pub fn artwork_size(&self) -> (i32, i32) {
        unsafe {
            let ptr = GetWindowLongPtrW(self.artwork_hwnd, GWLP_USERDATA) as *const SkinArtState;
            let s = &*ptr;
            (s.artwork_w, s.artwork_h)
        }
    }

    pub(super) fn click_stats(&self) -> Result<SkinClickStats, String> {
        self.clicks
            .lock()
            .map(|counts| *counts)
            .map_err(|_| "Skin click counts poisoned".into())
    }

    fn apply_visual_and_region(
        &mut self,
        skin_scale: f64,
        viewport_opacity: f64,
        skin_opacity: f64,
    ) -> Result<(), String> {
        let dpi_scale = window_dpi(self.artwork_hwnd as isize) as f64 / 96.0;
        let layout_scale = skin_scale * dpi_scale;
        let wanted_w = (f64::from(self.design_w) * layout_scale)
            .round()
            .max(1.0);
        let wanted_h = (f64::from(self.design_h) * layout_scale)
            .round()
            .max(1.0);
        let wanted_vp_w = (f64::from(self.viewport_design.w) * layout_scale)
            .round()
            .max(1.0);
        let wanted_vp_h = (f64::from(self.viewport_design.h) * layout_scale)
            .round()
            .max(1.0);
        for (label, w, h) in [
            ("skin canvas", wanted_w, wanted_h),
            ("skin viewport", wanted_vp_w, wanted_vp_h),
        ] {
            if w > f64::from(self.max_texture_dim) || h > f64::from(self.max_texture_dim) {
                return Err(format!(
                    "{label} {w:.0}x{h:.0} at {:.0}% exceeds the GPU texture limit of {}px",
                    skin_scale * 100.0,
                    self.max_texture_dim
                ));
            }
        }
        self.scale = skin_scale;
        self.viewport_opacity = viewport_opacity.clamp(0.0, 1.0);
        self.skin_opacity = skin_opacity.clamp(0.3, 1.0);
        let ptr = unsafe {
            let ptr = GetWindowLongPtrW(self.artwork_hwnd, GWLP_USERDATA) as *mut SkinArtState;
            let Some(state) = ptr.as_mut() else {
                return Err("skin state missing".to_string());
            };
            state.skin_scale = skin_scale;
            state.viewport_opacity = self.viewport_opacity;
            state.skin_opacity = self.skin_opacity;
            state.artwork_w = wanted_w as i32;
            state.artwork_h = wanted_h as i32;
            ptr
        };

        match self.mode {
            SkinHostMode::OptionASingleHwndDcompRgn => {
                let size = (wanted_w as i32, wanted_h as i32);
                unsafe {
                    if window_rect_screen(self.artwork_hwnd as isize)
                        .is_none_or(|(_, _, w, h)| (w, h) != size)
                    {
                        SetWindowPos(
                            self.artwork_hwnd,
                            null_mut(),
                            0,
                            0,
                            size.0,
                            size.1,
                            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE,
                        );
                    }
                    let rgn = build_skin_hit_rgn(&*ptr);
                    if SetWindowRgn(self.artwork_hwnd, rgn, 1) == 0 {
                        DeleteObject(rgn);
                        return Err("SetWindowRgn failed for Option A".to_string());
                    }
                }
            }
            SkinHostMode::OptionBDualHostLayered => {
                let state = unsafe { &*ptr };
                let opacity_byte = (state.skin_opacity * 255.0).round().clamp(0.0, 255.0) as u8;
                let need_artwork = !state.layered_initialized
                    || state.last_layered_w != state.artwork_w
                    || state.last_layered_h != state.artwork_h
                    || state.last_layered_opacity_byte != opacity_byte;
                if need_artwork {
                    update_layered_artwork(self.artwork_hwnd, state)?;
                    let state = unsafe { &mut *ptr };
                    state.layered_initialized = true;
                    state.last_layered_w = state.artwork_w;
                    state.last_layered_h = state.artwork_h;
                    state.last_layered_opacity_byte = opacity_byte;
                    state.layered_updates += 1;
                }
                let vp_alpha = self.viewport_window_alpha;
                let want_visible = self.viewport_opacity > 0.0 && self.visible;
                unsafe {
                    if !(*ptr).sync_viewport_rect(self.artwork_hwnd) {
                        return Err("Failed to align the skin viewport".to_string());
                    }
                    let state = &mut *ptr;
                    if state.last_vp_alpha != Some(vp_alpha) {
                        if SetLayeredWindowAttributes(self.viewport_hwnd, 0, vp_alpha, LWA_ALPHA)
                            == 0
                        {
                            return Err(
                                "SetLayeredWindowAttributes failed for skin viewport".to_string(),
                            );
                        }
                        state.last_vp_alpha = Some(vp_alpha);
                    }
                    if state.last_vp_visible != Some(want_visible) {
                        ShowWindow(
                            self.viewport_hwnd,
                            if want_visible { SW_SHOWNA } else { SW_HIDE },
                        );
                        state.last_vp_visible = Some(want_visible);
                    }
                }
            }
        }
        Ok(())
    }
}

impl Drop for SkinHostWindow {
    fn drop(&mut self) {
        unsafe {
            if !self.viewport_hwnd.is_null() {
                DestroyWindow(self.viewport_hwnd);
                self.viewport_hwnd = null_mut();
            }
            if !self.artwork_hwnd.is_null() {
                DestroyWindow(self.artwork_hwnd);
                self.artwork_hwnd = null_mut();
            }
        }
    }
}

fn build_skin_hit_rgn(state: &SkinArtState) -> HRGN {
    let w = state.artwork_w.max(1);
    let h = state.artwork_h.max(1);
    let sx = w as f64 / state.geometry.design_w as f64;
    let sy = h as f64 / state.geometry.design_h as f64;
    let vp = state.scaled_rect(state.geometry.viewport_design);
    let mb = state.scaled_rect(state.geometry.menu_button_design);

    let mut rects: Vec<RECT> = Vec::with_capacity(h as usize * 2);
    for y in 0..h {
        let src_y = ((y as f64 / sy).floor() as i32).clamp(0, state.geometry.design_h as i32 - 1)
            as usize;
        let mut run_start: Option<i32> = None;
        for x in 0..w {
            let src_x = ((x as f64 / sx).floor() as i32)
                .clamp(0, state.geometry.design_w as i32 - 1) as usize;
            let alpha =
                state.geometry.rgba[(src_y * state.geometry.design_w as usize + src_x) * 4 + 3];
            let opaque_hit = alpha > 0
                || mb.contains(x, y)
                || (state.viewport_opacity > 0.0 && vp.contains(x, y));
            match (run_start, opaque_hit) {
                (None, true) => run_start = Some(x),
                (Some(s), false) => {
                    rects.push(RECT {
                        left: s,
                        top: y,
                        right: x,
                        bottom: y + 1,
                    });
                    run_start = None;
                }
                _ => {}
            }
        }
        if let Some(s) = run_start {
            rects.push(RECT {
                left: s,
                top: y,
                right: w,
                bottom: y + 1,
            });
        }
    }

    let hdr_size = std::mem::size_of::<RGNDATAHEADER>();
    let rects_size = rects.len() * std::mem::size_of::<RECT>();
    let mut buf = vec![0u8; hdr_size + rects_size];
    let rgn_data = buf.as_mut_ptr() as *mut RGNDATA;
    unsafe {
        (*rgn_data).rdh = RGNDATAHEADER {
            dwSize: hdr_size as u32,
            iType: RDH_RECTANGLES,
            nCount: rects.len() as u32,
            nRgnSize: rects_size as u32,
            rcBound: RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            },
        };
        if !rects.is_empty() {
            std::ptr::copy_nonoverlapping(
                rects.as_ptr(),
                (*rgn_data).Buffer.as_mut_ptr() as *mut RECT,
                rects.len(),
            );
        }
        ExtCreateRegion(std::ptr::null(), buf.len() as u32, rgn_data)
    }
}

fn update_layered_artwork(hwnd: HWND, state: &SkinArtState) -> Result<(), String> {
    let w = state.artwork_w.max(1);
    let h = state.artwork_h.max(1);
    let src_w = state.geometry.design_w as i32;
    let src_h = state.geometry.design_h as i32;
    let vp = state.scaled_rect(state.geometry.viewport_design);

    unsafe {
        let screen_dc = GetDC(null_mut());
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmi = BITMAPINFO {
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
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if dib.is_null() || bits.is_null() {
            if !dib.is_null() {
                DeleteObject(dib);
            }
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
            return Err("CreateDIBSection failed".to_string());
        }

        let px_slice = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
        let outer = RectI32 {
            x: vp.x - 2,
            y: vp.y - 2,
            w: vp.w + 4,
            h: vp.h + 4,
        };
        let inner = RectI32 {
            x: vp.x + 2,
            y: vp.y + 2,
            w: (vp.w - 4).max(0),
            h: (vp.h - 4).max(0),
        };

        let sx = src_w as f64 / w as f64;
        let sy = src_h as f64 / h as f64;
        for y in 0..h {
            let fy = ((y as f64 + 0.5) * sy - 0.5).clamp(0.0, (src_h - 1) as f64);
            let y0 = fy.floor() as i32;
            let y1 = (y0 + 1).min(src_h - 1);
            let wy = fy - y0 as f64;
            for x in 0..w {
                let fx = ((x as f64 + 0.5) * sx - 0.5).clamp(0.0, (src_w - 1) as f64);
                let x0 = fx.floor() as i32;
                let x1 = (x0 + 1).min(src_w - 1);
                let wx = fx - x0 as f64;

                let sample = |px: i32, py: i32| -> [f64; 4] {
                    let i = (py as usize * src_w as usize + px as usize) * 4;
                    let a = state.geometry.rgba[i + 3] as f64;
                    let af = a / 255.0;
                    [
                        state.geometry.rgba[i] as f64 * af,
                        state.geometry.rgba[i + 1] as f64 * af,
                        state.geometry.rgba[i + 2] as f64 * af,
                        a,
                    ]
                };
                let c00 = sample(x0, y0);
                let c10 = sample(x1, y0);
                let c01 = sample(x0, y1);
                let c11 = sample(x1, y1);

                let mut pr = 0.0f64;
                let mut pg = 0.0f64;
                let mut pb = 0.0f64;
                let mut pa = 0.0f64;
                for c_idx in 0..4 {
                    let top = c00[c_idx] * (1.0 - wx) + c10[c_idx] * wx;
                    let bot = c01[c_idx] * (1.0 - wx) + c11[c_idx] * wx;
                    let val = top * (1.0 - wy) + bot * wy;
                    match c_idx {
                        0 => pr = val,
                        1 => pg = val,
                        2 => pb = val,
                        _ => pa = val,
                    }
                }

                let in_ring = outer.contains(x, y)
                    && !(inner.w > 0 && inner.h > 0 && inner.contains(x, y));
                if in_ring {
                    let inv_a = 1.0 - (pa / 255.0);
                    pa += 255.0 * inv_a;
                }

                let dst_i = (y as usize * w as usize + x as usize) * 4;
                px_slice[dst_i] = pb.round().clamp(0.0, 255.0) as u8;
                px_slice[dst_i + 1] = pg.round().clamp(0.0, 255.0) as u8;
                px_slice[dst_i + 2] = pr.round().clamp(0.0, 255.0) as u8;
                px_slice[dst_i + 3] = pa.round().clamp(0.0, 255.0) as u8;
            }
        }

        let old = SelectObject(mem_dc, dib);
        let pt_src = POINT { x: 0, y: 0 };
        let size = SIZE { cx: w, cy: h };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (state.skin_opacity * 255.0).round() as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        if let Some(probe) = &state.probe_pixels {
            let mut rgba = probe.borrow_mut();
            rgba.clear();
            rgba.extend_from_slice(px_slice);
            for pixel in rgba.chunks_exact_mut(4) {
                pixel.swap(0, 2);
                for value in pixel {
                    *value = ((u16::from(*value) * u16::from(blend.SourceConstantAlpha) + 127) / 255) as u8;
                }
            }
        }
        let ok = UpdateLayeredWindow(
            hwnd,
            screen_dc,
            std::ptr::null(),
            &size,
            mem_dc,
            &pt_src,
            0,
            &blend,
            ULW_ALPHA,
        );
        SelectObject(mem_dc, old);
        DeleteObject(dib);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);
        if ok == 0 {
            return Err("UpdateLayeredWindow failed".to_string());
        }
    }
    Ok(())
}

/// Helper used by the separate child process in M0 Gate 3 to verify real OS cross-process click-through.
pub fn run_click_target_window(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    out_file: &std::path::Path,
) -> Result<(), String> {
    struct TargetState {
        clicks: Vec<(i32, i32)>,
        out_path: std::path::PathBuf,
    }

    unsafe extern "system" fn target_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_CREATE => {
                let cs = &*(lparam as *const CREATESTRUCTW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
                0
            }
            WM_LBUTTONDOWN => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TargetState;
                if !ptr.is_null() {
                    let cx = (lparam & 0xFFFF) as i16 as i32;
                    let cy = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                    (*ptr).clicks.push((cx, cy));
                    let content = (*ptr)
                        .clicks
                        .iter()
                        .map(|(a, b)| format!("{a},{b}\n"))
                        .collect::<String>();
                    let _ = std::fs::write(&(*ptr).out_path, content);
                }
                0
            }
            WM_NCDESTROY => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TargetState;
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                if !ptr.is_null() {
                    drop(Box::from_raw(ptr));
                }
                PostQuitMessage(0);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
    REGISTER_TARGET_CLASS.call_once(|| unsafe {
        let cls = to_wide_null("YukiNES_ClickTarget");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(target_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: CreateSolidBrush(0x0044_8822),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc);
    });

    let state_ptr = Box::into_raw(Box::new(TargetState {
        clicks: Vec::new(),
        out_path: out_file.to_path_buf(),
    }));
    let cls = to_wide_null("YukiNES_ClickTarget");
    let title = to_wide_null("YukiNES_M0_ClickTarget");
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            cls.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            w,
            h,
            null_mut(),
            null_mut(),
            hinst,
            state_ptr.cast(),
        )
    };
    if hwnd.is_null() {
        unsafe { drop(Box::from_raw(state_ptr)) };
        return Err("Failed to create target window".to_string());
    }
    std::fs::write(out_file, "READY\n").map_err(|e| format!("click target: {e}"))?;
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe fn skin_logical_key(msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<UiEvent> {
    use crate::sdl_input::{winforms_key, winforms_vk_name};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
    let extended = lparam & (1 << 24) != 0;
    let vk = match wparam as u32 {
        0x10 if (lparam >> 16) & 0xff == 0x36 => 0xa1,
        0x11 if extended => 0xa3,
        0x12 if extended => 0xa5,
        vk => vk,
    };
    let keycode = match (vk, extended) {
        (0x0d, true) => winforms_key("Separator")?,
        (0x15 | 0xf2, _) => winforms_key("KanaMode")?,
        (0xdc, _) if (lparam >> 16) & 0xff == 0x7d => winforms_key("OemYen")?,
        (0xe2, _) if (lparam >> 16) & 0xff == 0x73 => winforms_key("OemRo")?,
        _ => winforms_key(&winforms_vk_name(vk)?)?,
    };
    let mask = [(0xa0, 0x1), (0xa1, 0x2), (0xa2, 0x40), (0xa3, 0x80), (0xa4, 0x100), (0xa5, 0x200)];
    let modifiers = mask.into_iter().filter(|(key, _)| GetKeyState(*key) < 0).map(|(_, bit)| bit).fold(0, |a, b| a | b);
    Some(UiEvent::LogicalKey { keycode, modifiers, down: msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN, repeat: lparam & (1 << 30) != 0 })
}
