//! Custom ComCtl32-era controls used by the declarative dialogs.
//!
//! * `YukiNES_ColorGrid64` - 8x8 NES palette swatch grid (selection highlight,
//!   click and arrow-key navigation).
//! * `YukiNES_KeyCapture` - interactive key binding button.
//! * `YukiNES_ScrollPane` - `WS_VSCROLL` viewport with mouse-wheel scrolling
//!   and focus-reveal (`ScrollWindowEx` moves the child controls).
//!
//! Every other control is a stock Win32 class (BUTTON / STATIC / EDIT /
//! COMBOBOX / LISTBOX / msctls_trackbar32 / msctls_updown32).

#![allow(clippy::not_unsafe_ptr_arg_deref)]

use crate::sdl_input::{gamepad_button_name, DEFAULT_GAMEPAD_BINDING, UNBOUND_GAMEPAD_BUTTON};
use crate::win32::to_wide_null;
use crate::{DialogValue, UiEvent};
use std::ptr::null_mut;
use std::sync::mpsc::Sender;
use std::sync::Once;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect,
    GetSysColor, GetSysColorBrush, InvalidateRect, MapWindowPoints, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, COLOR_BTNFACE, COLOR_BTNHIGHLIGHT, COLOR_BTNSHADOW, COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT,
    DT_CENTER, DT_SINGLELINE, DT_VCENTER, HDC, HFONT, PAINTSTRUCT, SYS_COLOR_INDEX,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, SetScrollInfo, ShowScrollBar, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_MENU, VK_RIGHT,
    VK_SHIFT, VK_UP,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetClassNameW, GetClientRect, GetParent,
    GetNextDlgTabItem, GetScrollInfo, GetWindowLongPtrW, GetWindowRect, LoadCursorW, PostMessageW,
    RegisterClassExW, ScrollWindowEx, SendMessageW, SetWindowLongPtrW,
    SetWindowTextW, ShowWindow, BM_CLICK, CREATESTRUCTW, GWL_STYLE, GWLP_USERDATA, IDC_ARROW,
    SW_SHOW, WM_CLOSE, WM_COMMAND, WM_GETDLGCODE, WM_HSCROLL, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_NOTIFY,
    WM_CREATE, WM_CTLCOLORBTN, WM_CTLCOLORSTATIC, WM_ERASEBKGND, WM_NCDESTROY, WM_PAINT,
    WM_PRINTCLIENT, WM_SETFOCUS, WM_SETFONT, WM_SYSKEYDOWN, WM_VSCROLL, WNDCLASSEXW, WS_BORDER, WS_CHILD,
    WS_EX_CONTROLPARENT,
    SB_VERT,
    WS_CLIPCHILDREN, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

pub(super) const PREVIEW_CLASS: &str = "YukiNES_FramePreview";

#[derive(Default)]
struct Preview {
    width: i32,
    height: i32,
    pixels: Vec<u32>,
}

pub(super) fn set_frame_preview(hwnd: HWND, (w, h): (u32, u32), rgba: &[u8]) {
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) || rgba.len() != (4*w*h) as usize {
        return;
    }
    // The dialog checks the control tag. This class owns the allocation from
    // WM_CREATE until WM_NCDESTROY, on the UI thread only.
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Preview;
        if let Some(frame) = ptr.as_mut() {
            frame.width = w as i32;
            frame.height = h as i32;
            frame.pixels.clear();
            frame.pixels.extend(rgba.chunks_exact(4).map(|c| u32::from_le_bytes([c[2],c[1],c[0],0])));
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
    }
}

unsafe extern "system" fn preview_wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    use windows_sys::Win32::Graphics::Gdi::{
        PatBlt, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BLACKNESS, DIB_RGB_COLORS, SRCCOPY,
    };
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Preview;
    match msg {
        WM_CREATE => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::<Preview>::default()) as isize);
            0
        }
        WM_PAINT | WM_PRINTCLIENT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = if msg == WM_PAINT { BeginPaint(hwnd, &mut ps) } else { w as HDC };
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            PatBlt(dc, 0, 0, rc.right, rc.bottom, BLACKNESS);
            if let Some(f) = ptr.as_ref().filter(|f| !f.pixels.is_empty()) {
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = f.width;
                info.bmiHeader.biHeight = -f.height;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                let width = rc.right.min(rc.bottom * f.width / f.height);
                let height = rc.bottom.min(rc.right * f.height / f.width);
                StretchDIBits(dc, (rc.right-width)/2, (rc.bottom-height)/2, width, height,
                    0, 0, f.width, f.height, f.pixels.as_ptr().cast(), &info, DIB_RGB_COLORS, SRCCOPY);
            }
            if msg == WM_PAINT { EndPaint(hwnd, &ps); }
            0
        }
        WM_NCDESTROY if !ptr.is_null() => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            DefWindowProcW(hwnd, msg, w, l)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

pub const COLOR_GRID_CLASS: &str = "YukiNES_ColorGrid64";
pub const KEY_CAPTURE_CLASS: &str = "YukiNES_KeyCapture";
pub const SCROLL_PANE_CLASS: &str = "YukiNES_ScrollPane";

/// Posted to a `YukiNES_ScrollPane` when a child control receives focus.
pub const WM_REVEAL_FOCUS: u32 = 0x0800 + 0x51;

pub const DLGC_WANTARROWS: isize = 0x0001;
pub const DLGC_WANTALLKEYS: isize = 0x0004;
pub const DLGC_WANTCHARS: isize = 0x0080;
pub const DLGC_BUTTON: isize = 0x2000;

const GRID_COLUMNS: usize = 16;
const GRID_ROWS: usize = 4;
const GRID_CELLS: usize = GRID_COLUMNS * GRID_ROWS;

const SB_LINEUP: i32 = 0;
const SB_LINEDOWN: i32 = 1;
const SB_PAGEUP: i32 = 2;
const SB_PAGEDOWN: i32 = 3;
const SB_THUMBTRACK: i32 = 5;
const SB_TOP: i32 = 6;
const SB_BOTTOM: i32 = 7;
const SB_ENDSCROLL: i32 = 8;
const SIF_RANGE: u32 = 0x0001;
const SIF_PAGE: u32 = 0x0002;
const SIF_POS: u32 = 0x0004;
const SIF_DISABLENOSCROLL: u32 = 0x0008;
const SIF_TRACKPOS: u32 = 0x0010;
const SW_SCROLLCHILDREN: u32 = 0x0001;
const SW_INVALIDATE: u32 = 0x0002;
const SW_ERASE: u32 = 0x0004;

static REGISTER_CONTROLS: Once = Once::new();

fn register_class(class_name: &str, proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT) {
    let name = to_wide_null(class_name);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: unsafe { GetModuleHandleW(std::ptr::null()) },
        hIcon: null_mut(),
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        hbrBackground: unsafe { GetSysColorBrush(COLOR_BTNFACE) },
        lpszMenuName: std::ptr::null(),
        lpszClassName: name.as_ptr(),
        hIconSm: null_mut(),
    };
    unsafe {
        RegisterClassExW(&wc);
    }
}

pub fn ensure_custom_controls() {
    REGISTER_CONTROLS.call_once(|| {
        unsafe {
            let icc = INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_BAR_CLASSES,
            };
            InitCommonControlsEx(&icc);
        }
        register_class(PREVIEW_CLASS, preview_wndproc);
        register_class(COLOR_GRID_CLASS, grid_wndproc);
        register_class(KEY_CAPTURE_CLASS, key_capture_wndproc);
        register_class(SCROLL_PANE_CLASS, scroll_pane_wndproc);
    });
}

// ---------------------------------------------------------------------------
// Focus-reveal subclass shared by every interactive control.
// ---------------------------------------------------------------------------

const FOCUS_SUBCLASS_ID: usize = 0x5955_4B46;

unsafe extern "system" fn focus_reveal_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_SETFOCUS {
        let mut parent = GetParent(hwnd);
        while !parent.is_null() {
            let mut name = [0u16; 64];
            let len = GetClassNameW(parent, name.as_mut_ptr(), name.len() as i32);
            let class = String::from_utf16_lossy(&name[..len.max(0) as usize]);
            if class == SCROLL_PANE_CLASS {
                PostMessageW(parent, WM_REVEAL_FOCUS, 0, hwnd as isize);
                break;
            }
            parent = GetParent(parent);
        }
    } else if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(focus_reveal_proc), FOCUS_SUBCLASS_ID);
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

const GROUPBOX_SUBCLASS_ID: usize = 0x5955_4B47;

/// Group boxes are transparent frames: erase their interior with the *parent
/// page's* background brush (white on tab pages, `COLOR_BTNFACE` on standalone
/// dialogs) so no theme fill can create a white patch inside a gray dialog.
unsafe extern "system" fn groupbox_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_ERASEBKGND {
        // The parent page already painted the background and sibling controls
        // sit inside this rect; do not erase over them.
        return 1;
    }
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(groupbox_proc), GROUPBOX_SUBCLASS_ID);
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

pub fn install_groupbox_background(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    unsafe {
        SetWindowSubclass(hwnd, Some(groupbox_proc), GROUPBOX_SUBCLASS_ID, 0);
    }
}

pub fn install_focus_reveal(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    unsafe {
        SetWindowSubclass(hwnd, Some(focus_reveal_proc), FOCUS_SUBCLASS_ID, 0);
    }
}


/// Draws the 8x8 palette grid into `hdc` (shared by WM_PAINT/WM_PRINTCLIENT).
unsafe fn paint_grid(hwnd: HWND, hdc: HDC) {
    let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const ColorGridState;
    if hdc.is_null() || state.is_null() {
        return;
    }
    let mut rect: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rect);
    FillRect(hdc, &rect, GetSysColorBrush(COLOR_WINDOW));
    let width = (rect.right - rect.left).max(1) / GRID_COLUMNS as i32;
    let height = (rect.bottom - rect.top).max(1) / GRID_ROWS as i32;
    for index in 0..GRID_CELLS {
        let cx = rect.left + (index % GRID_COLUMNS) as i32 * width;
        let cy = rect.top + (index / GRID_COLUMNS) as i32 * height;
        let cell = RECT {
            left: cx + 1,
            top: cy + 1,
            right: cx + width - 1,
            bottom: cy + height - 1,
        };
        // NES palettes are 0x00RRGGBB; Win32 COLORREF is 0x00BBGGRR.
        let rgb = (*state).colors[index] & 0x00FF_FFFF;
        let r = (rgb >> 16) & 0xFF;
        let g = (rgb >> 8) & 0xFF;
        let b = rgb & 0xFF;
        let brush = CreateSolidBrush((b << 16) | (g << 8) | r);
        FillRect(hdc, &cell, brush);
        DeleteObject(brush);
        if index == (*state).selected {
            let inner = RECT {
                left: cell.left - 1,
                top: cell.top - 1,
                right: cell.right + 1,
                bottom: cell.bottom + 1,
            };
            FrameRect(hdc, &inner, GetSysColorBrush(COLOR_HIGHLIGHT));
        } else {
            FrameRect(hdc, &cell, GetSysColorBrush(COLOR_BTNSHADOW));
        }
    }
}

#[derive(Clone, Debug)]
struct KeyCaptureLabels {
    press_key: String,
    press_button: String,
    default_label: String,
    none_label: String,
}

impl Default for KeyCaptureLabels {
    fn default() -> Self {
        Self {
            press_key: "Press a key...".to_string(),
            press_button: "Press a button...".to_string(),
            default_label: "Default".to_string(),
            none_label: "(none)".to_string(),
        }
    }
}

static KEY_CAPTURE_LABELS: std::sync::OnceLock<std::sync::RwLock<KeyCaptureLabels>> =
    std::sync::OnceLock::new();

fn key_capture_labels() -> KeyCaptureLabels {
    KEY_CAPTURE_LABELS
        .get_or_init(|| std::sync::RwLock::new(KeyCaptureLabels::default()))
        .read()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

/// Updates the localized prompt strings displayed inside `YukiNES_KeyCapture` controls.
pub fn set_key_capture_labels(press_key: &str, press_button: &str, default_label: &str, none_label: &str) {
    let lock = KEY_CAPTURE_LABELS
        .get_or_init(|| std::sync::RwLock::new(KeyCaptureLabels::default()));
    if let Ok(mut guard) = lock.write() {
        guard.press_key = press_key.to_string();
        guard.press_button = press_button.to_string();
        guard.default_label = default_label.to_string();
        guard.none_label = none_label.to_string();
    }
}

/// Draws the key-capture button face into `hdc`.
unsafe fn paint_key_capture(hwnd: HWND, hdc: HDC) {
    let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const KeyCaptureState;
    if hdc.is_null() {
        return;
    }
    let mut rect: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rect);
    FillRect(hdc, &rect, GetSysColorBrush(COLOR_BTNFACE));
    FrameRect(hdc, &rect, GetSysColorBrush(COLOR_BTNSHADOW));
    let inner = RECT {
        left: rect.left + 2,
        top: rect.top + 2,
        right: rect.right - 2,
        bottom: rect.bottom - 2,
    };
    FrameRect(hdc, &inner, GetSysColorBrush(COLOR_BTNHIGHLIGHT));
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, GetSysColor(COLOR_WINDOWTEXT));
    let previous_font = if state.is_null() || (*state).font.is_null() {
        std::ptr::null_mut()
    } else {
        SelectObject(hdc, (*state).font as *mut _)
    };
    let labels = key_capture_labels();
    let label_owned: String;
    let label = match state.as_ref() {
        Some(state) => match (&state.value, state.capturing) {
            (DialogValue::Int(_), true) => labels.press_button.as_str(),
            (_, true) => labels.press_key.as_str(),
            (DialogValue::Int(DEFAULT_GAMEPAD_BINDING), false) => labels.default_label.as_str(),
            (DialogValue::Int(UNBOUND_GAMEPAD_BUTTON), false) => &labels.none_label,
            (DialogValue::Text(key), false) if state.shortcut && key.eq_ignore_ascii_case("none") => &labels.none_label,
            (DialogValue::Int(button), false) => gamepad_button_name(*button),
            (DialogValue::Text(key), false) if state.shortcut => crate::sdl_input::shortcut_key_label(key),
            (value, false) => {
                label_owned = value.as_text().to_string();
                label_owned.as_str()
            }
        },
        None => "",
    };
    let wide = to_wide_null(label);
    let mut text_rect = rect;
    DrawTextW(
        hdc,
        wide.as_ptr(),
        -1,
        &mut text_rect,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    if !previous_font.is_null() {
        SelectObject(hdc, previous_font);
    }
}

// ---------------------------------------------------------------------------
// ColorGrid64
// ---------------------------------------------------------------------------

pub struct ColorGridState {
    pub colors: [u32; GRID_CELLS],
    pub selected: usize,
    pub dialog_id: u32,
    pub control_id: u16,
    pub event_tx: Sender<UiEvent>,
}

unsafe extern "system" fn grid_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            paint_grid(hwnd, hdc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_PRINTCLIENT => {
            paint_grid(hwnd, wparam as HDC);
            0
        }
        WM_LBUTTONDOWN => {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ColorGridState;
            if !state.is_null() {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                let mut rect: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rect);
                let width = (rect.right - rect.left).max(1) / GRID_COLUMNS as i32;
                let height = (rect.bottom - rect.top).max(1) / GRID_ROWS as i32;
                let col = (x / width).clamp(0, GRID_COLUMNS as i32 - 1) as usize;
                let row = (y / height).clamp(0, GRID_ROWS as i32 - 1) as usize;
                let index = row * GRID_COLUMNS + col;
                if index != (*state).selected {
                    (*state).selected = index;
                    InvalidateRect(hwnd, std::ptr::null(), 1);
                    let _ = (*state).event_tx.send(UiEvent::DialogValueChanged {
                        dialog_id: (*state).dialog_id,
                        control_id: (*state).control_id,
                        value: DialogValue::Index(index),
                    });
                }
                SetFocus(hwnd);
            }
            0
        }
        WM_KEYDOWN => {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ColorGridState;
            if state.is_null() {
                return 0;
            }
            let delta = match wparam as u32 {
                vk if vk == VK_LEFT as u32 => Some(-1),
                vk if vk == VK_RIGHT as u32 => Some(1),
                vk if vk == VK_UP as u32 => Some(-(GRID_COLUMNS as i32)),
                vk if vk == VK_DOWN as u32 => Some(GRID_COLUMNS as i32),
                _ => None,
            };
            if let Some(delta) = delta {
                let next = ((*state).selected as i32 + delta).clamp(0, GRID_CELLS as i32 - 1) as usize;
                if next != (*state).selected {
                    (*state).selected = next;
                    InvalidateRect(hwnd, std::ptr::null(), 1);
                    let _ = (*state).event_tx.send(UiEvent::DialogValueChanged {
                        dialog_id: (*state).dialog_id,
                        control_id: (*state).control_id,
                        value: DialogValue::Index(next),
                    });
                }
            }
            0
        }
        WM_GETDLGCODE => DLGC_WANTARROWS | DLGC_WANTCHARS,
        WM_CLOSE => 0,
        WM_NCDESTROY => {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ColorGridState;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !state.is_null() {
                drop(Box::from_raw(state));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn create_color_grid(
    parent: HWND,
    id: u16,
    rect: RECT,
    colors: [u32; GRID_CELLS],
    selected: usize,
    dpi: u32,
    dialog_id: u32,
    event_tx: Sender<UiEvent>,
) -> HWND {
    let state = Box::into_raw(Box::new(ColorGridState {
        colors,
        selected,
        dialog_id,
        control_id: id,
        event_tx,
    }));
    let class = to_wide_null(COLOR_GRID_CLASS);
    let _ = dpi;
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | WS_CLIPCHILDREN,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            parent,
            id as usize as _,
            GetModuleHandleW(std::ptr::null()),
            state.cast(),
        )
    };
    if hwnd.is_null() {
        unsafe { drop(Box::from_raw(state)) };
    }
    hwnd
}

pub fn grid_colors(hwnd: HWND) -> [u32; GRID_CELLS] {
    let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const ColorGridState;
    if state.is_null() {
        return [0; GRID_CELLS];
    }
    unsafe { (*state).colors }
}

pub fn set_grid_colors(hwnd: HWND, colors: [u32; GRID_CELLS]) {
    let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ColorGridState;
    if state.is_null() {
        return;
    }
    unsafe {
        (*state).colors = colors;
        InvalidateRect(hwnd, std::ptr::null(), 1);
    }
}

pub fn grid_selected(hwnd: HWND) -> usize {
    let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const ColorGridState;
    if state.is_null() {
        return 0;
    }
    unsafe { (*state).selected }
}

pub fn set_grid_selected(hwnd: HWND, selected: usize) {
    let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ColorGridState;
    if state.is_null() {
        return;
    }
    unsafe {
        (*state).selected = selected.min(GRID_CELLS - 1);
        InvalidateRect(hwnd, std::ptr::null(), 1);
    }
}

// ---------------------------------------------------------------------------
// KeyCaptureButton
// ---------------------------------------------------------------------------

pub struct KeyCaptureState {
    pub value: DialogValue,
    pub shortcut: bool,
    pub capturing: bool,
    pub dialog_id: u32,
    pub control_id: u16,
    pub event_tx: Sender<UiEvent>,
    pub font: HFONT,
}

pub fn key_display_name(vk: u32) -> String {
    let mut name = match vk {
        0x08 => "Back".to_string(),
        0x09 => "Tab".to_string(),
        0x0D => "Enter".to_string(),
        0x1B => "Esc".to_string(),
        0x20 => "Space".to_string(),
        0x25 => "Left".to_string(),
        0x26 => "Up".to_string(),
        0x27 => "Right".to_string(),
        0x28 => "Down".to_string(),
        0x2D => "Insert".to_string(),
        0x2E => "Delete".to_string(),
        0x24 => "Home".to_string(),
        0x23 => "End".to_string(),
        0x21 => "PageUp".to_string(),
        0x22 => "PageDown".to_string(),
        vk if (0x70..=0x87).contains(&vk) => format!("F{}", vk - 0x6F),
        vk if (0x30..=0x39).contains(&vk) || (0x41..=0x5A).contains(&vk) => {
            char::from_u32(vk).map(|c| c.to_string()).unwrap_or_default()
        }
        vk if (0x60..=0x69).contains(&vk) => format!("NumPad{}", vk - 0x60),
        _ => format!("VK{vk:02X}"),
    };
    let shift = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
    if shift && name.len() == 1 {
        name = format!("Shift+{name}");
    }
    name
}

unsafe extern "system" fn key_capture_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state = || GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut KeyCaptureState;
    match msg {
        WM_CREATE => {
            super::detach_key_window_ime(hwnd);
            let cs = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            0
        }
        WM_SETFONT => {
            let state = state();
            if !state.is_null() {
                (*state).font = wparam as HFONT;
                InvalidateRect(hwnd, std::ptr::null(), 1);
            }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            paint_key_capture(hwnd, hdc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_PRINTCLIENT => {
            paint_key_capture(hwnd, wparam as HDC);
            0
        }
        WM_LBUTTONDOWN | BM_CLICK => {
            let state = state();
            if !state.is_null() {
                (*state).capturing = true;
                InvalidateRect(hwnd, std::ptr::null(), 1);
            }
            SetFocus(hwnd);
            0
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            let state = state();
            if !state.is_null() && msg == WM_KILLFOCUS {
                (*state).capturing = false;
            }
            InvalidateRect(hwnd, std::ptr::null(), 1);
            0
        }
        WM_GETDLGCODE => {
            let state = state();
            if !state.is_null() && (*state).capturing {
                DLGC_WANTALLKEYS | DLGC_WANTCHARS
            } else {
                DLGC_BUTTON
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let state = state();
            if state.is_null() || !(*state).capturing || (msg == WM_SYSKEYDOWN && !(*state).shortcut) {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            let vk = wparam as u32;
            if vk == VK_ESCAPE as u32 {
                (*state).capturing = false;
                InvalidateRect(hwnd, std::ptr::null(), 1);
                return 0;
            }
            let gamepad = matches!((*state).value, DialogValue::Int(_));
            let value = if gamepad {
                if vk != VK_DELETE as u32 {
                    return 0;
                }
                DialogValue::Int(UNBOUND_GAMEPAD_BUTTON)
            } else if (*state).shortcut {
                // Wait for the non-modifier key before committing a chord.
                if matches!(vk as u16, VK_CONTROL | VK_MENU | VK_SHIFT) {
                    return 0;
                }
                let Some(mut name) = crate::sdl_input::binding_key_name(vk) else {
                    return 0;
                };
                for (modifier, prefix) in [(VK_SHIFT, "Shift+"), (VK_MENU, "Alt+"), (VK_CONTROL, "Ctrl+")] {
                    if GetKeyState(modifier as i32) < 0 {
                        name.insert_str(0, prefix);
                    }
                }
                DialogValue::Text(name)
            } else {
                DialogValue::Text(key_display_name(vk))
            };
            (*state).value = value.clone();
            (*state).capturing = false;
            InvalidateRect(hwnd, std::ptr::null(), 1);
            let _ = (*state).event_tx.send(UiEvent::DialogValueChanged {
                dialog_id: (*state).dialog_id,
                control_id: (*state).control_id,
                value,
            });
            // Auto-advance to the next binding cell after a successful capture.
            if !gamepad {
                let next = GetNextDlgTabItem(GetParent(hwnd), hwnd, 0);
                if !next.is_null() {
                    SetFocus(next);
                }
            }
            0
        }
        WM_NCDESTROY => {
            let state = state();
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !state.is_null() {
                drop(Box::from_raw(state));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn create_key_capture(
    parent: HWND,
    id: u16,
    rect: RECT,
    value: DialogValue,
    shortcut: bool,
    dialog_id: u32,
    event_tx: Sender<UiEvent>,
) -> HWND {
    let state = Box::into_raw(Box::new(KeyCaptureState {
        value,
        shortcut,
        capturing: false,
        dialog_id,
        control_id: id,
        event_tx,
        font: null_mut(),
    }));
    let class = to_wide_null(KEY_CAPTURE_CLASS);
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            parent,
            id as usize as _,
            GetModuleHandleW(std::ptr::null()),
            state.cast(),
        )
    };
    if hwnd.is_null() {
        unsafe { drop(Box::from_raw(state)) };
    }
    hwnd
}

pub fn key_capture_value(hwnd: HWND) -> Option<DialogValue> {
    let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const KeyCaptureState;
    unsafe { state.as_ref().map(|state| state.value.clone()) }
}

pub fn is_gamepad_capture_active(hwnd: HWND) -> bool {
    let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const KeyCaptureState;
    unsafe {
        state.as_ref().is_some_and(|state| {
            state.capturing && matches!(state.value, DialogValue::Int(_))
        })
    }
}

pub fn set_key_capture_value(hwnd: HWND, value: &DialogValue) {
    let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut KeyCaptureState;
    if state.is_null() {
        return;
    }
    unsafe {
        (*state).value = value.clone();
        (*state).capturing = false;
        InvalidateRect(hwnd, std::ptr::null(), 1);
    }
}

// ---------------------------------------------------------------------------
// ScrollPane
// ---------------------------------------------------------------------------

pub struct ScrollPaneState {
    pub content_h: i32,
    pub content_w: i32,
    pub offset: i32,
    /// Tab pages are white (like a themed WinForms `TabPage`); standalone
    /// dialogs use the standard `COLOR_BTNFACE` face colour.
    pub white: bool,
}

impl ScrollPaneState {
    fn background_index(&self) -> SYS_COLOR_INDEX {
        if self.white {
            COLOR_WINDOW
        } else {
            COLOR_BTNFACE
        }
    }
}

unsafe fn pane_state(hwnd: HWND) -> *mut ScrollPaneState {
    GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ScrollPaneState
}

fn pane_metrics(hwnd: HWND) -> (i32, i32) {
    let mut client: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hwnd, &mut client) };
    (client.right - client.left, client.bottom - client.top)
}

fn apply_scroll(hwnd: HWND, offset: i32) {
    let state = unsafe { pane_state(hwnd) };
    if state.is_null() {
        return;
    }
    let (_, height) = pane_metrics(hwnd);
    let max_scroll = (unsafe { (*state).content_h } - height).max(0);
    let offset = offset.clamp(0, max_scroll);
    let previous = unsafe { (*state).offset };
    let delta = previous - offset;
    if delta == 0 {
        return;
    }
    unsafe {
        (*state).offset = offset;
        ScrollWindowEx(
            hwnd,
            0,
            delta,
            std::ptr::null(),
            std::ptr::null(),
            null_mut(),
            std::ptr::null_mut(),
            SW_SCROLLCHILDREN | SW_INVALIDATE | SW_ERASE,
        );
    }
    update_scroll_info(hwnd);
    unsafe {
        InvalidateRect(hwnd, std::ptr::null(), 1);
    }
}

fn update_scroll_info(hwnd: HWND) {
    let state = unsafe { pane_state(hwnd) };
    if state.is_null() {
        return;
    }
    let (_, height) = pane_metrics(hwnd);
    unsafe {
        let info = windows_sys::Win32::UI::WindowsAndMessaging::SCROLLINFO {
            cbSize: std::mem::size_of::<windows_sys::Win32::UI::WindowsAndMessaging::SCROLLINFO>()
                as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS | SIF_DISABLENOSCROLL,
            nMin: 0,
            nMax: (*state).content_h.max(1) - 1,
            nPage: height.max(1) as u32,
            nPos: (*state).offset,
            nTrackPos: 0,
        };
        SetScrollInfo(hwnd, SB_VERT, &info, 1);
    }
}

pub fn reveal_child(pane: HWND, child: HWND) {
    let state = unsafe { pane_state(pane) };
    if state.is_null() || child.is_null() {
        return;
    }
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(child, &mut rect) };
    let mut top = POINT {
        x: rect.left,
        y: rect.top,
    };
    let mut bottom = POINT {
        x: rect.right,
        y: rect.bottom,
    };
    unsafe {
        MapWindowPoints(null_mut(), pane, &mut top, 1);
        MapWindowPoints(null_mut(), pane, &mut bottom, 1);
    }
    let (_, height) = pane_metrics(pane);
    let offset = unsafe { (*state).offset };
    let mut next = offset;
    if top.y < 0 {
        next = offset + top.y;
    } else if bottom.y > height {
        next = offset + (bottom.y - height);
    }
    apply_scroll(pane, next);
}

pub fn scroll_offset(pane: HWND) -> i32 {
    let state = unsafe { pane_state(pane) };
    if state.is_null() {
        return 0;
    }
    unsafe { (*state).offset }
}

pub fn set_scroll_offset(pane: HWND, offset: i32) {
    apply_scroll(pane, offset);
}

pub fn set_content_height(pane: HWND, content_h: i32, content_w: i32) {
    let state = unsafe { pane_state(pane) };
    if state.is_null() {
        return;
    }
    unsafe {
        (*state).content_h = content_h.max(1);
        (*state).content_w = content_w.max(1);
    }
    update_scroll_info(pane);
    update_scroll_info(pane);
    unsafe {
        ShowWindow(pane, SW_SHOW);
        ShowScrollBar(pane, SB_VERT, i32::from(content_h > pane_metrics(pane).1));
    }
}

unsafe fn owning_dialog(mut hwnd: HWND) -> HWND {
    while !hwnd.is_null() {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        if (style & WS_CHILD) == 0 {
            return hwnd;
        }
        let parent = GetParent(hwnd);
        if parent.is_null() {
            return hwnd;
        }
        hwnd = parent;
    }
    null_mut()
}

unsafe extern "system" fn scroll_pane_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lparam as *const CREATESTRUCTW);
            if !cs.lpCreateParams.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            }
            0
        }
        WM_COMMAND | WM_HSCROLL | WM_NOTIFY => {
            // Child controls live inside scroll panes (which may also live inside
            // SysTabControl32). Bubble notifications straight up to the owning dialog.
            let dialog = owning_dialog(hwnd);
            if !dialog.is_null() && dialog != hwnd {
                SendMessageW(dialog, msg, wparam, lparam)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_ERASEBKGND => {
            fill_pane_background(hwnd, wparam as HDC);
            1
        }
        WM_PRINTCLIENT => {
            fill_pane_background(hwnd, wparam as HDC);
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let state = unsafe { pane_state(hwnd) };
            let index = if state.is_null() {
                COLOR_BTNFACE
            } else {
                (*state).background_index()
            };
            let hdc = wparam as HDC;
            if !hdc.is_null() {
                SetBkMode(hdc, TRANSPARENT as i32);
                SetBkColor(hdc, GetSysColor(index));
            }
            GetSysColorBrush(index) as LRESULT
        }
        WM_VSCROLL => {
            if lparam != 0 {
                let dialog = owning_dialog(hwnd);
                if !dialog.is_null() && dialog != hwnd {
                    return SendMessageW(dialog, msg, wparam, lparam);
                }
            }
            let state = unsafe { pane_state(hwnd) };
            if state.is_null() {
                return 0;
            }
            let (_, height) = pane_metrics(hwnd);
            let offset = unsafe { (*state).offset };
            let code = (wparam & 0xFFFF) as i32;
            let max_scroll = (unsafe { (*state).content_h } - height).max(0);
            let next = match code {
                SB_LINEUP => offset - 24,
                SB_LINEDOWN => offset + 24,
                SB_PAGEUP => offset - height,
                SB_PAGEDOWN => offset + height,
                SB_THUMBTRACK => {
                    let mut info = windows_sys::Win32::UI::WindowsAndMessaging::SCROLLINFO {
                        cbSize: std::mem::size_of::<windows_sys::Win32::UI::WindowsAndMessaging::SCROLLINFO>() as u32,
                        fMask: SIF_TRACKPOS,
                        nMin: 0,
                        nMax: 0,
                        nPage: 0,
                        nPos: 0,
                        nTrackPos: 0,
                    };
                    if GetScrollInfo(hwnd, SB_VERT, &mut info) != 0 {
                        info.nTrackPos
                    } else {
                        ((wparam >> 16) & 0xFFFF) as i32
                    }
                }
                SB_TOP => 0,
                SB_BOTTOM => max_scroll,
                SB_ENDSCROLL => offset,
                _ => offset,
            };
            apply_scroll(hwnd, next);
            0
        }
        WM_MOUSEWHEEL => {
            let state = unsafe { pane_state(hwnd) };
            if state.is_null() {
                return 0;
            }
            let delta = (((wparam >> 16) & 0xFFFF) as i16 as i32) / 120;
            let offset = unsafe { (*state).offset };
            apply_scroll(hwnd, offset - delta * 48);
            0
        }
        WM_REVEAL_FOCUS => {
            reveal_child(hwnd, lparam as HWND);
            0
        }
        WM_NCDESTROY => {
            let state = unsafe { pane_state(hwnd) };
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !state.is_null() {
                drop(Box::from_raw(state));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Paints the pane background with the theme-correct brush.
unsafe fn fill_pane_background(hwnd: HWND, hdc: HDC) {
    if hdc.is_null() {
        return;
    }
    let state = pane_state(hwnd);
    let index = if state.is_null() {
        COLOR_BTNFACE
    } else {
        (*state).background_index()
    };
    let mut rect: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rect);
    FillRect(hdc, &rect, GetSysColorBrush(index));
}

pub fn create_scroll_pane(parent: HWND, id: u16, rect: RECT, white: bool) -> HWND {
    let state = Box::into_raw(Box::new(ScrollPaneState {
        content_h: rect.bottom - rect.top,
        content_w: rect.right - rect.left,
        offset: 0,
        white,
    }));
    let class = to_wide_null(SCROLL_PANE_CLASS);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            std::ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_CLIPCHILDREN,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            parent,
            id as usize as _,
            GetModuleHandleW(std::ptr::null()),
            state.cast(),
        )
    };
    if hwnd.is_null() {
        unsafe { drop(Box::from_raw(state)) };
    }
    hwnd
}

#[allow(dead_code)]
pub fn set_text(hwnd: HWND, text: &str) {
    let wide = to_wide_null(text);
    unsafe {
        SetWindowTextW(hwnd, wide.as_ptr());
    }
}

pub fn scroll_pane_scrollbar_present(pane: HWND) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::SCROLLINFO;
    let mut info: SCROLLINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SCROLLINFO>() as u32;
    info.fMask = SIF_RANGE | SIF_PAGE;
    let ok = unsafe { GetScrollInfo(pane, SB_VERT, &mut info) };
    ok != 0 && (info.nMax - info.nMin + 1) > info.nPage as i32
}
