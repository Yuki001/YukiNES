//! Declarative pseudo-modal / modeless native dialogs (single message pump).
//!
//! No `DialogBox` blocking loops: every dialog is a normal popup window driven
//! by the application's single `PeekMessage`/`IsDialogMessageW` pump. Owners are
//! disabled one level at a time so nested dialogs (Cheats -> Add/Edit Cheat,
//! PaletteEditor -> Color pick) restore enablement and focus correctly.
//!
//! Layout is always produced by [`crate::layout`] (`Measure` -> `Arrange`); no
//! control coordinate is hardcoded here.

#![allow(clippy::not_unsafe_ptr_arg_deref)]

use crate::layout::{compute_layout, scale_dip, LayoutNode, PlacedControl, RectI32};
use crate::win32::controls::{
    create_color_grid, create_key_capture, create_scroll_pane, ensure_custom_controls,
    grid_colors, grid_selected, install_focus_reveal, install_groupbox_background,
    is_gamepad_capture_active, key_capture_value, set_content_height, set_grid_colors,
    set_grid_selected, set_key_capture_value, set_scroll_offset, scroll_offset,
};
use crate::win32::{hwnd_from_isize, to_wide_null, window_dpi, window_rect_screen};
use crate::{
    pause_bits, DialogControlKind, DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec,
    DialogValue, PauseWakeHandle, RectI32 as UiRect, UiEvent,
};
use std::collections::HashMap;
use std::ptr::null_mut;
use std::sync::mpsc::Sender;
use std::sync::Once;
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontIndirectW, CreateFontW, DeleteObject, GetMonitorInfoW, GetSysColorBrush,
    MonitorFromWindow, COLOR_BTNFACE, HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_LISTVIEW_CLASSES, ICC_STANDARD_CLASSES, ICC_TAB_CLASSES,
    INITCOMMONCONTROLSEX, LVCF_SUBITEM, LVCF_TEXT, LVCF_WIDTH, LVCOLUMNW, LVIF_STATE, LVIF_TEXT,
    LVIS_FOCUSED, LVIS_SELECTED, LVITEMW, LVM_DELETEALLITEMS, LVM_GETNEXTITEM, LVM_INSERTCOLUMNW,
    LVM_INSERTITEMW, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMSTATE, LVM_SETITEMTEXTW,
    LVNI_SELECTED, LVN_ITEMCHANGED, LVS_EX_DOUBLEBUFFER, LVS_EX_FULLROWSELECT, LVS_REPORT,
    LVS_SHOWSELALWAYS, LVS_SINGLESEL, NMHDR, NMLISTVIEW, NM_DBLCLK, TCIF_TEXT, TCITEMW,
    TCM_ADJUSTRECT, TCM_GETCURSEL, TCM_INSERTITEMW, TCM_SETCURSEL, TCN_SELCHANGE, WC_TABCONTROLW,
};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, SystemParametersInfoForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, SetActiveWindow, SetFocus,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetParent, GetWindowLongPtrW,
    GetWindowRect, IsWindowVisible, LoadCursorW, MoveWindow, RegisterClassExW, SendMessageW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowTextW, ShowWindow,
    BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_GROUPBOX, BS_PUSHBUTTON, CBS_DROPDOWNLIST,
    CREATESTRUCTW, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, ES_WANTRETURN,
    GWL_EXSTYLE, GWLP_USERDATA, IDC_ARROW, IDCANCEL, IDOK, LBS_NOTIFY, NONCLIENTMETRICSW,
    SPI_GETNONCLIENTMETRICS,
    SW_HIDE, SW_SHOW, SW_SHOWNA, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_HSCROLL, WM_MOUSEWHEEL,
    WM_NCDESTROY,
    WM_NOTIFY, WM_SETFONT, WNDCLASSEXW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN,
    WS_CLIPSIBLINGS, WS_EX_CONTROLPARENT, WS_EX_TRANSPARENT, WS_HSCROLL, WS_POPUP, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

const SS_LEFT_STYLE: u32 = 0;
const SS_CENTERIMAGE: u32 = 0x0000_0200;
const SS_GRAYSTRING: u32 = 0x0000_0080;
const ES_NUMBER: u32 = 0x0000_2000;
const EM_SETREADONLY: u32 = 0x00CF;
const LB_ADDSTRING: u32 = 0x0180;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_SETCURSEL: u32 = 0x0186;
const LB_GETCURSEL: u32 = 0x0188;
const CB_ADDSTRING: u32 = 0x0143;
const CB_SETCURSEL: u32 = 0x014E;
const CB_GETCURSEL: u32 = 0x0147;
const BM_SETCHECK: u32 = 0x00F1;
const BM_GETCHECK: u32 = 0x00F0;
const BST_CHECKED: usize = 1;
const TBM_SETRANGEMIN: u32 = 0x0407;
const TBM_SETRANGEMAX: u32 = 0x0408;
const TBM_SETPOS: u32 = 0x0405;
const TBM_GETPOS: u32 = 0x0400;
const TBM_SETPAGESIZE: u32 = 0x0415;
const UDM_SETBUDDY: u32 = 0x0400 + 105;
const TBD_SETUP: u32 = 0x0400 + 111;
const UDM_SETPOS32: u32 = 0x0400 + 113;
const UDN_DELTAPOS: u32 = (-722i32) as u32;
const TRACKBAR_CLASS: &str = "msctls_trackbar32";
const UPDOWN_CLASS: &str = "msctls_updown32";
const UDS_ALIGNRIGHT: u32 = 0x0004;
const UDS_SETBUDDYINT: u32 = 0x0200;
const UDS_ARROWKEYS: u32 = 0x0020;
const UDS_NOTHOUSANDS: u32 = 0x0080;

#[repr(C)]
struct NmUpDown {
    hdr: NMHDR,
    i_pos: i32,
    i_delta: i32,
}

static REGISTER_DIALOG_CLASSES: Once = Once::new();

/// Gutter reserved for the vertical scrollbar (DIP).
pub const SCROLLBAR_DIP: i32 = 18;

fn ensure_dialog_classes(hinst: HINSTANCE) {
    REGISTER_DIALOG_CLASSES.call_once(|| unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TAB_CLASSES | ICC_STANDARD_CLASSES | ICC_LISTVIEW_CLASSES,
        };
        InitCommonControlsEx(&icc);
        ensure_custom_controls();

        let dlg_cls = to_wide_null("YukiNES_PseudoModalDialog");
        let wc_dlg = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(dialog_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            lpszMenuName: std::ptr::null(),
            lpszClassName: dlg_cls.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc_dlg);
    });
}

/// Resolves the physical client size of a dialog.
///
/// A `height_dip <= 0` requests WinForms `AutoSize = GrowAndShrink` behaviour:
/// the client height is derived from the measured (DPI-scaled) content height,
/// clamped to the work area (scrolling engages above that).
pub fn dialog_client_size(spec: &DialogSpec, dpi: u32) -> (i32, i32) {
    let dpi = dpi.max(72);
    let margin = scale_dip(10, dpi);
    let footer_h = scale_dip(34, dpi);
    let client_w = scale_dip(spec.width_dip, dpi).max(320);
    if spec.height_dip > 0 {
        return (client_w, scale_dip(spec.height_dip, dpi).max(240));
    }
    let show_tabs = spec.tabs.len() > 1 || spec.tabs.first().is_some_and(|tab| !tab.title.is_empty());
    // The tab control also leaves a gap above the footer (see open_with_options).
    let tab_extra = if show_tabs { scale_dip(32, dpi) + margin } else { 0 };
    let page_w = if show_tabs {
        (client_w - margin * 2 - 12).max(160)
    } else {
        (client_w - margin * 2).max(200)
    };
    let pad = scale_dip(8, dpi);
    let gutter = scale_dip(SCROLLBAR_DIP, dpi);
    let avail_w = (page_w - pad * 2 - gutter).max(120);
    let mut content_h = 0;
    for tab in &spec.tabs {
        let mut meta: HashMap<u16, DialogControlSpec> = HashMap::new();
        let node = convert_layout(&tab.layout, dpi, &mut meta);
        content_h = content_h.max(compute_layout(&node, pad, pad, avail_w).content_size.h + pad * 2);
    }
    let page_h = content_h.max(scale_dip(80, dpi));
    let screen_h = unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows_sys::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
        )
    }
    .max(600);
    let max_h = (f64::from(screen_h) * 0.92) as i32;
    let client_h = (page_h + margin * 2 + footer_h + tab_extra)
        .min(max_h)
        .max(200);
    (client_w, client_h)
}

fn monitor_work_rect(hwnd: isize) -> Option<RECT> {
    unsafe {
        let monitor = MonitorFromWindow(hwnd_from_isize(hwnd), MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        (GetMonitorInfoW(monitor, &mut info) != 0).then_some(info.rcWork)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ControlTag {
    Label,
    Hint,
    Check,
    Button,
    Edit,
    Combo,
    Spin,
    FloatSpin,
    TrackBar,
    List,
    Table,
    MultiLine,
    FramePreview,
    Grid,
    KeyCapture,
    Group,
}

impl ControlTag {
    fn is_value(self) -> bool {
        !matches!(
            self,
            ControlTag::FramePreview | ControlTag::Label | ControlTag::Hint | ControlTag::Group | ControlTag::Button
        )
    }
}

struct ControlEntry {
    id: u16,
    hwnd: HWND,
    aux: HWND,
    tag: ControlTag,
    page: usize,
    /// Suffix appended to the trackbar value readout (e.g. `"%"").
    suffix: String,
    /// Content coordinates inside the page (unscrolled).
    rect: RectI32,
    /// Rect this control must stay inside (page content or scroll content).
    container: RectI32,
    /// Scroll pane that hosts the control (page pane or nested scroll region).
    pane: HWND,
}

struct DialogWndState {
    dialog_id: u32,
    tab_hwnd: HWND,
    page_hwnds: Vec<HWND>,
    event_tx: Sender<UiEvent>,
    controls: Vec<ControlEntry>,
    suppress_events: bool,
}

/// Options for opening a dialog.
#[derive(Debug, Clone, Copy, Default)]
pub struct DialogOptions {
    /// Simulated target DPI for `--probe-ui` layout verification (100%/150%/200%).
    pub forced_dpi: Option<u32>,
    /// Modeless windows (Log / NSF list style) never disable the owner.
    pub modeless: bool,
    /// When true, clears the modal pause bit on drop (top-most dialog only).
    pub clear_modal_on_drop: bool,
}

pub struct PseudoModalDialog {
    pub dialog_id: u32,
    hwnd: HWND,
    font: HFONT,
    dpi: u32,
    disabled_owners: Vec<HWND>,
    prev_focus: HWND,
    pause_wake: Option<PauseWakeHandle>,
    clear_modal_on_drop: bool,
    tab_hwnd: HWND,
    page_hwnds: Vec<HWND>,
    page_content: Vec<(i32, i32)>,
    controls: Vec<ControlEntry>,
    spec: DialogSpec,
    modeless: bool,
    mono_font: HFONT,
}

impl PseudoModalDialog {
    /// Opens a pseudo-modal dialog, disabling the owner (and any skin viewport)
    /// for the lifetime of the window.
    pub fn open(
        dialog_id: u32,
        primary_owner: isize,
        extra_disable_hwnds: &[isize],
        spec: &DialogSpec,
        pause_wake: Option<PauseWakeHandle>,
        clear_modal_on_drop: bool,
        event_tx: Sender<UiEvent>,
    ) -> Result<Self, String> {
        Self::open_with_options(
            dialog_id,
            primary_owner,
            extra_disable_hwnds,
            spec,
            pause_wake,
            DialogOptions {
                forced_dpi: None,
                modeless: false,
                clear_modal_on_drop,
            },
            event_tx,
        )
    }

    pub fn open_with_options(
        dialog_id: u32,
        primary_owner: isize,
        extra_disable_hwnds: &[isize],
        spec: &DialogSpec,
        pause_wake: Option<PauseWakeHandle>,
        options: DialogOptions,
        event_tx: Sender<UiEvent>,
    ) -> Result<Self, String> {
        let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
        ensure_dialog_classes(hinst);
        ensure_custom_controls();

        let dpi = options.forced_dpi.unwrap_or_else(|| window_dpi(primary_owner)).max(72);
        let margin = scale_dip(10, dpi);
        let footer_h = scale_dip(34, dpi);
        let (mut client_w, mut client_h) = dialog_client_size(spec, dpi);
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
        let ex_style = WS_EX_CONTROLPARENT;

        let mut win_rect = RECT {
            left: 0,
            top: 0,
            right: client_w,
            bottom: client_h,
        };
        unsafe {
            AdjustWindowRectExForDpi(&mut win_rect, style, 0, ex_style, dpi);
        }
        let mut win_w = win_rect.right - win_rect.left;
        let mut win_h = win_rect.bottom - win_rect.top;
        let work = (spec.height_dip <= 0).then(|| monitor_work_rect(primary_owner)).flatten();
        if let Some(area) = &work {
            let fitted_w = win_w.min(area.right - area.left);
            let fitted_h = win_h.min(area.bottom - area.top);
            client_w -= win_w - fitted_w;
            client_h -= win_h - fitted_h;
            win_w = fitted_w;
            win_h = fitted_h;
        }
        let (ox, oy, ow, oh) = window_rect_screen(primary_owner).unwrap_or((100, 100, 800, 600));
        let mut x = ox + (ow - win_w) / 2;
        let mut y = oy + (oh - win_h) / 2;
        if let Some(area) = &work {
            x = x.clamp(area.left, area.right - win_w);
            y = y.clamp(area.top, area.bottom - win_h);
        }

        let prev_focus = unsafe { GetFocus() };
        let mut disabled_owners = Vec::new();
        if !options.modeless {
            for &h in std::iter::once(&primary_owner).chain(extra_disable_hwnds.iter()) {
                if h != 0 {
                    unsafe { EnableWindow(hwnd_from_isize(h), 0) };
                    disabled_owners.push(hwnd_from_isize(h));
                }
            }
            if let Some(pw) = pause_wake.as_ref() {
                pw.set_bits(pause_bits::MODAL | pause_bits::CANCEL_RECORD_WAIT);
            }
        }

        let state_ptr = Box::into_raw(Box::new(DialogWndState {
            dialog_id,
            tab_hwnd: null_mut(),
            page_hwnds: Vec::new(),
            event_tx: event_tx.clone(),
            controls: Vec::new(),
            suppress_events: false,
        }));

        let cls = to_wide_null("YukiNES_PseudoModalDialog");
        let title_w = to_wide_null(&spec.title);
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                cls.as_ptr(),
                title_w.as_ptr(),
                style,
                x,
                y,
                win_w,
                win_h,
                hwnd_from_isize(primary_owner),
                null_mut(),
                hinst,
                state_ptr.cast(),
            )
        };
        if hwnd.is_null() {
            unsafe {
                drop(Box::from_raw(state_ptr));
                for &oh in &disabled_owners {
                    EnableWindow(oh, 1);
                }
            }
            return Err("Failed to create pseudo-modal dialog window".to_string());
        }

        let font = create_message_font_for_dpi(dpi);
        let mono_font = create_mono_font(dpi);
        let mut controls = Vec::new();
        let mut page_hwnds = Vec::new();
        let mut page_content = Vec::new();

        let show_tabs = spec.tabs.len() > 1 || spec.tabs.first().is_some_and(|t| !t.title.is_empty());
        // Themed WinForms tab pages are white; standalone dialogs keep the
        // standard dialog face colour.
        let page_white = show_tabs;
        let tab_hwnd = if show_tabs {
            let tab_h = (client_h - margin * 3 - footer_h).max(120);
            let tab_w = (client_w - margin * 2).max(200);
            let tab = unsafe {
                CreateWindowExW(
                    WS_EX_CONTROLPARENT,
                    WC_TABCONTROLW,
                    std::ptr::null(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPSIBLINGS,
                    margin,
                    margin,
                    tab_w,
                    tab_h,
                    hwnd,
                    2001usize as _,
                    hinst,
                    std::ptr::null(),
                )
            };
            if !tab.is_null() && !font.is_null() {
                unsafe { SendMessageW(tab, WM_SETFONT, font as WPARAM, 1) };
            }
            for (idx, page_spec) in spec.tabs.iter().enumerate() {
                let mut text_w = to_wide_null(&page_spec.title);
                let item = TCITEMW {
                    mask: TCIF_TEXT,
                    dwState: 0,
                    dwStateMask: 0,
                    pszText: text_w.as_mut_ptr(),
                    cchTextMax: 0,
                    iImage: -1,
                    lParam: 0,
                };
                unsafe {
                    SendMessageW(tab, TCM_INSERTITEMW, idx, (&item as *const TCITEMW) as LPARAM);
                }
            }
            let mut tab_client = RECT {
                left: 0,
                top: 0,
                right: tab_w,
                bottom: tab_h,
            };
            unsafe {
                SendMessageW(
                    tab,
                    TCM_ADJUSTRECT,
                    0,
                    (&mut tab_client as *mut RECT) as LPARAM,
                );
            }
            let page_x = tab_client.left.max(0);
            let page_y = tab_client.top.max(20);
            let page_w = (tab_client.right - tab_client.left).max(160);
            let page_h = (tab_client.bottom - tab_client.top).max(80);
            for (idx, page_spec) in spec.tabs.iter().enumerate() {
                let page = create_scroll_pane(
                    tab,
                    2100 + idx as u16,
                    RECT {
                        left: page_x,
                        top: page_y,
                        right: page_x + page_w,
                        bottom: page_y + page_h,
                    },
                    page_white,
                );
                let (content_h, content_w) = build_page(
                    page,
                    page_w,
                    page_h,
                    idx,
                    &page_spec.layout,
                    dpi,
                    font,
                    mono_font,
                    dialog_id,
                    &event_tx,
                    &mut controls,
                    page_white,
                );
                page_hwnds.push(page);
                page_content.push((content_h, content_w));
                unsafe {
                    ShowWindow(page, if idx == 0 { SW_SHOW } else { SW_HIDE });
                }
            }
            if !tab.is_null() {
                unsafe {
                    SendMessageW(tab, TCM_SETCURSEL, 0, 0);
                }
            }
            tab
        } else {
            let page_h = (client_h - margin * 2 - footer_h).max(120);
            let page_w = (client_w - margin * 2).max(200);
            let page = create_scroll_pane(
                hwnd,
                2100,
                RECT {
                    left: margin,
                    top: margin,
                    right: margin + page_w,
                    bottom: margin + page_h,
                },
                page_white,
            );
            if let Some(page_spec) = spec.tabs.first() {
                let (content_h, content_w) = build_page(
                    page,
                    page_w,
                    page_h,
                    0,
                    &page_spec.layout,
                    dpi,
                    font,
                    mono_font,
                    dialog_id,
                    &event_tx,
                    &mut controls,
                    page_white,
                );
                page_content.push((content_h, content_w));
            }
            page_hwnds.push(page);
            null_mut()
        };

        let btn_gap = scale_dip(8, dpi);
        let mut fx = client_w - margin;
        let fy = client_h - margin - scale_dip(26, dpi);
        for btn in spec.footer_buttons.iter().rev() {
            let bw = scale_dip(btn.pref_w_dip, dpi).max(68);
            let bh = scale_dip(btn.pref_h_dip, dpi).max(24);
            fx -= bw;
            let placed = PlacedControl {
                id: btn.id,
                rect: RectI32 {
                    x: fx,
                    y: fy,
                    w: bw,
                    h: bh,
                },
                is_group: false,
            };
            let (hwnd_btn, _, _) = create_control(
                hwnd,
                hinst,
                font,
                mono_font,
                btn,
                &placed,
                dpi,
                dialog_id,
                &event_tx,
            );
            controls.push(ControlEntry {
                id: btn.id,
                hwnd: hwnd_btn,
                aux: null_mut(),
                tag: ControlTag::Button,
                page: usize::MAX,
                suffix: String::new(),
                rect: placed.rect,
                container: RectI32 {
                    x: 0,
                    y: 0,
                    w: client_w.max(1),
                    h: client_h.max(1),
                },
                pane: hwnd,
            });
            fx -= btn_gap;
        }

        unsafe {
            (*state_ptr).tab_hwnd = tab_hwnd;
            (*state_ptr).page_hwnds = page_hwnds.clone();
            (*state_ptr).controls = std::mem::take(&mut controls);
            ShowWindow(hwnd, SW_SHOWNA);
            SetForegroundWindow(hwnd);
        }
        let controls = unsafe {
            let raw = &*(state_ptr);
            raw.controls
                .iter()
                .map(|entry| ControlEntry {
                    id: entry.id,
                    hwnd: entry.hwnd,
                    aux: entry.aux,
                    tag: entry.tag,
                    page: entry.page,
                    suffix: entry.suffix.clone(),
                    rect: entry.rect,
                    container: entry.container,
                    pane: entry.pane,
                })
                .collect::<Vec<_>>()
        };
        if let Some(first) = controls
            .iter()
            .find(|c| c.tag.is_value() && !c.hwnd.is_null())
        {
            unsafe {
                SetFocus(first.hwnd);
                // `SetFocus` silently fails when the dialog is not the active
                // window (e.g. it was just opened from a menu); retry once with
                // an explicit activation so keyboard traversal always starts.
                if !focus_inside(hwnd, first.hwnd) {
                    SetActiveWindow(hwnd);
                    SetFocus(first.hwnd);
                }
            }
        }

        Ok(Self {
            dialog_id,
            hwnd,
            font,
            dpi,
            disabled_owners,
            prev_focus,
            pause_wake,
            clear_modal_on_drop: options.clear_modal_on_drop && !options.modeless,
            tab_hwnd,
            page_hwnds,
            page_content,
            controls,
            spec: spec.clone(),
            modeless: options.modeless,
            mono_font,
        })
    }

    /// Opens a modeless window (Log / NSF track list): the owner keeps running.
    pub fn open_modeless(
        dialog_id: u32,
        owner: isize,
        spec: &DialogSpec,
        options: DialogOptions,
        event_tx: Sender<UiEvent>,
    ) -> Result<Self, String> {
        Self::open_with_options(
            dialog_id,
            owner,
            &[],
            spec,
            None,
            DialogOptions {
                modeless: true,
                ..options
            },
            event_tx,
        )
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd as isize
    }

    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    pub fn fits_monitor_work_area(&self) -> bool {
        let Some(area) = monitor_work_rect(self.hwnd()) else { return false };
        window_rect_screen(self.hwnd()).is_some_and(|(x, y, w, h)| {
            x >= area.left && y >= area.top && x + w <= area.right && y + h <= area.bottom
        })
    }

    pub fn page_has_scrollbar(&self, index: usize) -> bool {
        self.page_hwnds.get(index).is_some_and(|&pane| {
            crate::win32::controls::scroll_pane_scrollbar_present(pane)
        })
    }

    pub fn spec(&self) -> &DialogSpec {
        &self.spec
    }

    pub fn is_modeless(&self) -> bool {
        self.modeless
    }

    pub fn select_tab(&self, idx: usize) {
        if !self.tab_hwnd.is_null() && idx < self.page_hwnds.len() {
            unsafe {
                SendMessageW(self.tab_hwnd, TCM_SETCURSEL, idx, 0);
                for (i, &ph) in self.page_hwnds.iter().enumerate() {
                    ShowWindow(ph, if i == idx { SW_SHOW } else { SW_HIDE });
                }
            }
        }
    }

    pub fn tab_count(&self) -> usize {
        self.spec.tabs.len()
    }

    pub fn current_tab(&self) -> usize {
        if self.tab_hwnd.is_null() {
            return 0;
        }
        let sel = unsafe { SendMessageW(self.tab_hwnd, TCM_GETCURSEL, 0, 0) };
        if sel < 0 { 0 } else { sel as usize }
    }

    pub fn page_viewport(&self, idx: usize) -> Option<(i32, i32)> {
        let page = *self.page_hwnds.get(idx)?;
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(page, &mut rect) };
        Some((rect.right - rect.left, rect.bottom - rect.top))
    }

    pub fn page_content_size(&self, idx: usize) -> (i32, i32) {
        self.page_content.get(idx).copied().unwrap_or((0, 0))
    }

    pub fn page_scroll_offset(&self, idx: usize) -> i32 {
        self.page_hwnds.get(idx).map_or(0, |&page| scroll_offset(page))
    }

    pub fn set_page_scroll_offset(&self, idx: usize, offset: i32) {
        if let Some(&page) = self.page_hwnds.get(idx) {
            set_scroll_offset(page, offset);
        }
    }

    /// Scrolls the given control into view (focus-scroll assertion support).
    pub fn reveal_control(&self, id: u16) -> bool {
        let Some(entry) = self.controls.iter().find(|c| c.id == id) else {
            return false;
        };
        if entry.pane.is_null() {
            return false;
        }
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetWindowRect(entry.hwnd, &mut rect) };
        crate::win32::controls::reveal_child(entry.pane, entry.hwnd);
        true
    }

    pub fn focus_control(&self, id: u16) -> bool {
        let Some(entry) = self.controls.iter().find(|c| c.id == id) else {
            return false;
        };
        unsafe {
            SetFocus(entry.hwnd);
        }
        self.reveal_control(id)
    }

    pub fn set_control_enabled(&self, id: u16, enabled: bool) {
        for entry in self.controls.iter().filter(|c| c.id == id) {
            unsafe {
                EnableWindow(entry.hwnd, i32::from(enabled));
                if !entry.aux.is_null() {
                    EnableWindow(entry.aux, i32::from(enabled));
                }
            }
        }
    }

    fn entry(&self, id: u16) -> Option<&ControlEntry> {
        self.controls.iter().find(|c| c.id == id)
    }

    pub fn control_hwnd(&self, id: u16) -> Option<isize> {
        self.entry(id).map(|c| c.hwnd as isize)
    }

    /// Sets a native slider and routes the same notification as a thumb drag.
    pub fn move_trackbar(&self, id: u16, position: i64) -> bool {
        let Some(entry) = self.entry(id).filter(|entry| {
            entry.tag == ControlTag::TrackBar && !entry.hwnd.is_null()
        }) else {
            return false;
        };
        unsafe {
            SendMessageW(entry.hwnd, TBM_SETPOS, 1, position as isize);
            SendMessageW(entry.pane, WM_HSCROLL, 5, entry.hwnd as LPARAM);
        }
        true
    }

    /// Steps a `FloatSpin` up/down control through the real Win32 `UDN_DELTAPOS` path.
    pub fn step_float_spin(&self, id: u16, delta: i32) -> bool {
        let Some(entry) = self.entry(id).filter(|entry| {
            entry.tag == ControlTag::FloatSpin && !entry.aux.is_null()
        }) else {
            return false;
        };
        let nm = NmUpDown {
            hdr: NMHDR {
                hwndFrom: entry.aux,
                idFrom: 0,
                code: UDN_DELTAPOS,
            },
            i_pos: 50,
            i_delta: delta,
        };
        unsafe {
            SendMessageW(entry.pane, WM_NOTIFY, 0, (&nm as *const NmUpDown) as LPARAM);
        }
        true
    }

    /// Replaces the text of an edit/spin control without suppressing `EN_CHANGE` (simulates typing).
    pub fn enter_control_text(&self, id: u16, text: &str) -> bool {
        let Some(entry) = self.entry(id).filter(|entry| {
            matches!(entry.tag, ControlTag::Edit | ControlTag::Spin | ControlTag::FloatSpin)
                && !entry.hwnd.is_null()
        }) else {
            return false;
        };
        let wide = to_wide_null(text);
        unsafe {
            SetWindowTextW(entry.hwnd, wide.as_ptr());
        }
        true
    }

    /// Whether the scroll pane hosting `id` currently has an active vertical scrollbar.
    pub fn control_pane_has_scrollbar(&self, id: u16) -> bool {
        self.entry(id)
            .is_some_and(|entry| crate::win32::controls::scroll_pane_scrollbar_present(entry.pane))
    }

    /// Returns the binding listening for a gamepad in this thread's focused control.
    pub fn active_gamepad_capture(&self) -> Option<u16> {
        let focus = unsafe { GetFocus() };
        self.controls
            .iter()
            .find(|entry| entry.hwnd == focus && entry.tag == ControlTag::KeyCapture)
            .filter(|entry| is_gamepad_capture_active(entry.hwnd))
            .map(|entry| entry.id)
    }

    pub fn set_frame_preview(&self, id: u16, size: (u32, u32), rgba: &[u8]) {
        if let Some(entry) = self.entry(id).filter(|c| c.tag == ControlTag::FramePreview) {
            super::controls::set_frame_preview(entry.hwnd, size, rgba);
        }
    }

    pub fn grid_colors(&self, id: u16) -> Option<[u32; 64]> {
        self.entry(id).map(|c| grid_colors(c.hwnd))
    }

    pub fn set_grid_colors(&self, id: u16, colors: [u32; 64]) {
        if let Some(entry) = self.entry(id) {
            set_grid_colors(entry.hwnd, colors);
        }
    }

    /// Sets the scroll offset of the pane hosting `id` (test/probe helper).
    pub fn set_control_pane_offset(&self, id: u16, offset: i32) -> Option<i32> {
        let entry = self.entry(id)?;
        set_scroll_offset(entry.pane, offset);
        Some(scroll_offset(entry.pane))
    }

    /// Sends a mouse-wheel delta to the pane hosting `id`, returning the offset.
    pub fn wheel_control_pane(&self, id: u16, delta: i32) -> Option<i32> {
        let entry = self.entry(id)?;
        let wparam = (((delta as i16 as u16) as usize) << 16) as WPARAM;
        unsafe {
            SendMessageW(entry.pane, WM_MOUSEWHEEL, wparam, 0);
        }
        Some(scroll_offset(entry.pane))
    }

    /// Scroll offset of the pane hosting the given control (focus-scroll assertions).
    pub fn control_pane_offset(&self, id: u16) -> Option<i32> {
        self.entry(id).map(|entry| scroll_offset(entry.pane))
    }

    /// Reads every interactive control into a `(id, value)` list.
    pub fn read_values(&self) -> Vec<(u16, DialogValue)> {
        self.controls
            .iter()
            .filter(|c| c.tag.is_value() && !c.hwnd.is_null())
            .filter_map(|c| read_control(c).map(|value| (c.id, value)))
            .collect()
    }

    /// Simulates a real Win32 button/checkbox click (`BM_CLICK`) on a control.
    pub fn click_control(&self, id: u16) -> bool {
        const BM_CLICK: u32 = 0x00F5;
        let Some(entry) = self.entry(id) else {
            return false;
        };
        if entry.hwnd.is_null() {
            return false;
        }
        unsafe {
            SendMessageW(entry.hwnd, BM_CLICK, 0, 0);
        }
        true
    }

    /// Replaces the items of a list control (keeps the requested selection).
    pub fn set_list_items(&self, id: u16, items: &[String], selected: usize) {
        let Some(entry) = self.entry(id) else {
            return;
        };
        if !matches!(entry.tag, ControlTag::List | ControlTag::Table) {
            return;
        }
        let state = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut DialogWndState };
        let prev = if !state.is_null() {
            let p = unsafe { (*state).suppress_events };
            unsafe { (*state).suppress_events = true };
            p
        } else {
            false
        };
        unsafe {
            match entry.tag {
                ControlTag::List => {
                    SendMessageW(entry.hwnd, LB_RESETCONTENT, 0, 0);
                    for item in items {
                        let wide = to_wide_null(item);
                        SendMessageW(entry.hwnd, LB_ADDSTRING, 0, wide.as_ptr() as LPARAM);
                    }
                    SendMessageW(entry.hwnd, LB_SETCURSEL, selected, 0);
                }
                ControlTag::Table => {
                    populate_table_items(entry.hwnd, items, selected);
                }
                _ => {}
            }
        }
        if !state.is_null() {
            unsafe { (*state).suppress_events = prev };
        }
    }

    /// Updates a control's caption or text without triggering change events.
    pub fn set_control_text(&self, id: u16, text: &str) {
        if let Some(entry) = self.entry(id) {
            let state = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut DialogWndState };
            let prev = if !state.is_null() {
                let p = unsafe { (*state).suppress_events };
                unsafe { (*state).suppress_events = true };
                p
            } else {
                false
            };
            let wide = to_wide_null(text);
            unsafe {
                SetWindowTextW(entry.hwnd, wide.as_ptr());
            }
            if !state.is_null() {
                unsafe { (*state).suppress_events = prev };
            }
        }
    }

    /// Pushes model values back into the native controls (Apply/rollback/live preview).
    pub fn write_values(&self, model: &DialogModel) {
        let state = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut DialogWndState };
        let prev = if !state.is_null() {
            let p = unsafe { (*state).suppress_events };
            unsafe { (*state).suppress_events = true };
            p
        } else {
            false
        };
        for entry in self.controls.iter().filter(|c| c.tag.is_value()) {
            let Some(value) = model.get(entry.id) else {
                continue;
            };
            write_control(entry, value);
        }
        if !state.is_null() {
            unsafe { (*state).suppress_events = prev };
        }
    }

    pub fn set_apply_enabled(&self, enabled: bool) {
        self.set_control_enabled(crate::dialog_ids::APPLY, enabled);
    }

    /// All laid-out controls as `(id, content rect, page, is_group)`.
    pub fn control_rects(&self) -> Vec<(u16, RectI32, usize, bool)> {
        self.controls
            .iter()
            .map(|c| {
                (
                    c.id,
                    c.rect,
                    if c.page == usize::MAX { 0 } else { c.page },
                    c.tag == ControlTag::Group,
                )
            })
            .collect()
    }

    pub fn control_tag(&self, id: u16) -> Option<&'static str> {
        self.entry(id).map(|c| match c.tag {
            ControlTag::Label => "label",
            ControlTag::Hint => "hint",
            ControlTag::Check => "check",
            ControlTag::Button => "button",
            ControlTag::Edit => "edit",
            ControlTag::Combo => "combo",
            ControlTag::Spin => "spin",
            ControlTag::FloatSpin => "floatspin",
            ControlTag::TrackBar => "trackbar",
            ControlTag::List | ControlTag::Table => "list",
            ControlTag::MultiLine => "multiline",
            ControlTag::FramePreview => "preview",
            ControlTag::Grid => "grid",
            ControlTag::KeyCapture => "keycapture",
            ControlTag::Group => "group",
        })
    }

    /// Verifies every child control: positive size, inside its page content,
    /// and no unintended sibling overlap.
    pub fn verify_no_clipping(&self) -> Result<usize, String> {
        let mut checked = 0usize;
        for entry in &self.controls {
            checked += 1;
            let rect = entry.rect;
            let container = entry.container;
            if rect.w <= 0
                || rect.h <= 0
                || rect.x < container.x
                || rect.right() > container.right()
                || rect.y < container.y
                || rect.bottom() > container.bottom()
            {
                return Err(format!(
                    "Clipped control {} ({:?}) on page {}: {rect:?} outside {container:?}",
                    entry.id, entry.tag, entry.page
                ));
            }
        }
        let mut plain: Vec<&ControlEntry> = self
            .controls
            .iter()
            .filter(|entry| entry.tag != ControlTag::Group)
            .collect();
        plain.sort_by_key(|entry| (entry.page, entry.rect.y, entry.rect.x, entry.id));
        for (index, first) in plain.iter().enumerate() {
            for second in plain.iter().skip(index + 1) {
                // Controls hosted by different panes (or pages) live in
                // different coordinate spaces and can never overlap.
                if first.page != second.page || first.pane != second.pane {
                    continue;
                }
                if first
                    .rect
                    .intersect(second.rect)
                    .is_some_and(|hit| hit.w > 1 && hit.h > 1)
                {
                    return Err(format!(
                        "Controls {} and {} overlap on page {}",
                        first.id, second.id, first.page
                    ));
                }
            }
        }
        Ok(checked)
    }

    /// Ensures every control has a name and the spec/`DialogModel` agree.
    pub fn assert_model_alignment(&self, model: &DialogModel) -> Result<(), String> {
        for entry in self.controls.iter().filter(|c| c.tag.is_value()) {
            if model.get(entry.id).is_none() {
                return Err(format!(
                    "Control {} is live but missing from the dialog model",
                    entry.id
                ));
            }
        }
        for id in model.ids() {
            if self.entry(*id).is_none() {
                return Err(format!("Model id {id} has no native control"));
            }
        }
        Ok(())
    }
}

/// Lists already scroll internally. In a short viewport, give up some visible
/// rows before making the whole page scroll. Only vertical stacks and group
/// frames pass a height reduction directly to their parent.
fn arrange_page(
    mut node: LayoutNode,
    controls: &HashMap<u16, DialogControlSpec>,
    dpi: u32,
    pad: i32,
    width: i32,
    height: i32,
) -> crate::layout::LayoutResult {
    fn shrink_lists(
        node: &mut LayoutNode,
        controls: &HashMap<u16, DialogControlSpec>,
        dpi: u32,
        excess: &mut i32,
    ) {
        match node {
            LayoutNode::Control { id, pref_h, .. } => {
                let Some(control) = controls.get(id) else { return };
                if let DialogControlKind::ListView { min_height_dip: Some(min), .. }
                    | DialogControlKind::Table { min_height_dip: Some(min), .. } = control.kind
                {
                    let reduction = (*pref_h - scale_dip(min, dpi)).clamp(0, *excess);
                    *pref_h -= reduction;
                    *excess -= reduction;
                }
            }
            LayoutNode::VStack { children, .. } => {
                for child in children {
                    if *excess == 0 { break; }
                    shrink_lists(child, controls, dpi, excess);
                }
            }
            LayoutNode::GroupBox { child, .. } => shrink_lists(child, controls, dpi, excess),
            _ => {}
        }
    }

    let mut excess = node.measure(width).h + 2 * pad - height;
    if excess > 0 {
        shrink_lists(&mut node, controls, dpi, &mut excess);
    }
    compute_layout(&node, pad, pad, width)
}

#[allow(clippy::too_many_arguments)]
fn build_page(
    page: HWND,
    page_w: i32,
    page_h: i32,
    page_index: usize,
    layout: &DialogLayoutSpec,
    dpi: u32,
    font: HFONT,
    mono_font: HFONT,
    dialog_id: u32,
    event_tx: &Sender<UiEvent>,
    controls: &mut Vec<ControlEntry>,
    white: bool,
) -> (i32, i32) {
    let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
    let pad = scale_dip(8, dpi);
    let mut meta: HashMap<u16, DialogControlSpec> = HashMap::new();
    let node = convert_layout(layout, dpi, &mut meta);
    let gutter = scale_dip(SCROLLBAR_DIP, dpi);
    let full_w = (page_w - pad * 2).max(120);
    // The vertical scrollbar gutter is always reserved: whether Windows decides
    // to show the bar or not, no control can ever hide behind it.
    let result = arrange_page(node, &meta, dpi, pad, (full_w - gutter).max(120), page_h);
    let content_w = (page_w - pad - gutter).max(120);
    let content_h = (result.content_size.h + pad * 2).max(page_h);

    // Create nested scroll regions first so their children land inside them.
    let mut scroll_panes: HashMap<u16, HWND> = HashMap::new();
    for region in &result.scroll_regions {
        let pane = create_scroll_pane(
            page,
            region.id,
            RECT {
                left: region.viewport.x,
                top: region.viewport.y,
                right: region.viewport.right(),
                bottom: region.viewport.bottom(),
            },
            white,
        );
        install_focus_reveal(pane);
        set_content_height(pane, region.content_h, region.content_w);
        scroll_panes.insert(region.id, pane);
    }

    let page_container = RectI32 {
        x: 0,
        y: 0,
        w: content_w.max(1),
        h: content_h.max(1),
    };
    // Resolve the hosting scroll region (if any) for a laid-out rect.
    let resolve = |placed: &PlacedControl| -> (Option<crate::layout::ScrollRegion>, RectI32, RectI32) {
        let region = result
            .scroll_regions
            .iter()
            .find(|region| {
                placed.rect.x >= region.viewport.x
                    && placed.rect.y >= region.viewport.y
                    && placed.rect.right() <= region.viewport.right()
                    && placed.rect.bottom() <= region.viewport.y + region.content_h
            })
            .copied();
        let local = match region {
            Some(region) => RectI32 {
                x: placed.rect.x - region.viewport.x,
                y: placed.rect.y - region.viewport.y,
                w: placed.rect.w,
                h: placed.rect.h,
            },
            None => placed.rect,
        };
        // Children of a scroll pane live in pane-local coordinates, so their
        // legal container must be pane-local too (origin 0,0).
        let container = region
            .map(|region| RectI32 {
                x: 0,
                y: 0,
                w: region.content_w.max(region.viewport.w).max(1),
                h: region.content_h.max(region.viewport.h).max(1),
            })
            .unwrap_or(page_container);
        (region, local, container)
    };

    let mut group_ids: Vec<u16> = Vec::new();
    for placed in &result.placed {
        let Some(ctrl) = meta.get(&placed.id) else {
            continue;
        };
        // A Scrollable placeholder id is the pane itself, not a control.
        if scroll_panes.contains_key(&placed.id) {
            continue;
        }
        if placed.is_group {
            group_ids.push(placed.id);
            continue;
        }
        let (region, rect, container) = resolve(placed);
        let pane = region
            .and_then(|region| scroll_panes.get(&region.id).copied())
            .unwrap_or(page);
        let local = PlacedControl {
            id: placed.id,
            rect,
            is_group: false,
        };
        let created = create_control(
            pane, hinst, font, mono_font, ctrl, &local, dpi, dialog_id, event_tx,
        );
        controls.push(ControlEntry {
            id: placed.id,
            hwnd: created.0,
            aux: created.1,
            tag: created.2,
            page: page_index,
            suffix: if ctrl.kind_is_trackbar() {
                ctrl.text.clone()
            } else {
                String::new()
            },
            rect,
            container,
            pane,
        });
    }

    // Group frames are created last so their children draw inside them.
    for id in group_ids {
        let Some(ctrl) = meta.get(&id) else { continue };
        let Some(placed) = result.placed.iter().find(|p| p.id == id) else {
            continue;
        };
        let (region, rect, container) = resolve(placed);
        let pane = region
            .and_then(|region| scroll_panes.get(&region.id).copied())
            .unwrap_or(page);
        let local = PlacedControl {
            id: placed.id,
            rect,
            is_group: true,
        };
        let hwnd = create_control(
            pane, hinst, font, mono_font, ctrl, &local, dpi, dialog_id, event_tx,
        )
        .0;
        controls.push(ControlEntry {
            id,
            hwnd,
            aux: null_mut(),
            tag: ControlTag::Group,
            page: page_index,
            suffix: String::new(),
            rect,
            container,
            pane,
        });
    }

    set_content_height(page, content_h, content_w);
    (content_h, content_w)
}


unsafe extern "system" fn dialog_wndproc(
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
        WM_NOTIFY => {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogWndState;
            if !state.is_null() && lparam != 0 {
                let nm = &*(lparam as *const NMHDR);
                if nm.hwndFrom == (*state).tab_hwnd && nm.code == TCN_SELCHANGE {
                    let sel = SendMessageW((*state).tab_hwnd, TCM_GETCURSEL, 0, 0) as usize;
                    for (idx, &page) in (*state).page_hwnds.iter().enumerate() {
                        ShowWindow(page, if idx == sel { SW_SHOW } else { SW_HIDE });
                    }
                } else if nm.code == UDN_DELTAPOS && !(*state).suppress_events {
                    let ud = &*(lparam as *const NmUpDown);
                    if let Some(entry) = (*state)
                        .controls
                        .iter()
                        .find(|c| c.tag == ControlTag::FloatSpin && c.aux == nm.hwndFrom)
                    {
                        if ud.i_delta != 0 {
                            let _ = (*state).event_tx.send(UiEvent::DialogValueChanged {
                                dialog_id: (*state).dialog_id,
                                control_id: entry.id,
                                value: DialogValue::Int(i64::from(ud.i_delta)),
                            });
                        }
                        return 1;
                    }
                } else if !(*state).suppress_events {
                    if let Some(entry) = (*state)
                        .controls
                        .iter()
                        .find(|c| c.tag == ControlTag::Table && c.hwnd == nm.hwndFrom)
                    {
                        if nm.code == LVN_ITEMCHANGED {
                            let nmlv = &*(lparam as *const NMLISTVIEW);
                            let now_selected = (nmlv.uNewState & LVIS_SELECTED) != 0;
                            let was_selected = (nmlv.uOldState & LVIS_SELECTED) != 0;
                            if now_selected && !was_selected && nmlv.iItem >= 0 {
                                let _ = (*state).event_tx.send(UiEvent::DialogValueChanged {
                                    dialog_id: (*state).dialog_id,
                                    control_id: entry.id,
                                    value: DialogValue::Index(nmlv.iItem as usize),
                                });
                            }
                        } else if nm.code == NM_DBLCLK {
                            let _ = (*state).event_tx.send(UiEvent::DialogButtonClicked {
                                dialog_id: (*state).dialog_id,
                                control_id: entry.id,
                            });
                        }
                    }
                }
            }
            0
        }
        WM_HSCROLL => {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const DialogWndState;
            if !state.is_null() {
                if !(*state).suppress_events && !lparam_is_null(lparam) {
                    notify_from_hwnd((*state).dialog_id, (*state).event_tx.clone(), lparam as HWND);
                }
                for entry in (*state).controls.iter() {
                    if entry.tag == ControlTag::TrackBar && !entry.aux.is_null() {
                        let pos = SendMessageW(entry.hwnd, TBM_GETPOS, 0, 0) as i64;
                        let text = to_wide_null(&format!("{pos}{}", entry.suffix));
                        SetWindowTextW(entry.aux, text.as_ptr());
                    }
                }
            }
            0
        }
        WM_COMMAND => {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogWndState;
            if state.is_null() || (*state).suppress_events {
                return 0;
            }
            let id = (wparam & 0xFFFF) as u16;
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            if code == 0 && id == IDOK as u16 {
                let _ = (*state).event_tx.send(UiEvent::DialogClosed {
                    dialog_id: (*state).dialog_id,
                    accepted: true,
                });
                return 0;
            }
            if code == 0 && id == IDCANCEL as u16 {
                let _ = (*state).event_tx.send(UiEvent::DialogClosed {
                    dialog_id: (*state).dialog_id,
                    accepted: false,
                });
                return 0;
            }
            if code == 0 && id == crate::dialog_ids::APPLY {
                let _ = (*state).event_tx.send(UiEvent::DialogButtonClicked {
                    dialog_id: (*state).dialog_id,
                    control_id: id,
                });
                return 0;
            }
            if let Some(entry) = (*state).controls.iter().find(|c| c.id == id) {
                // Double-click on a list view behaves like pressing its action.
                if code == 2 && entry.tag == ControlTag::List {
                    let _ = (*state).event_tx.send(UiEvent::DialogButtonClicked {
                        dialog_id: (*state).dialog_id,
                        control_id: id,
                    });
                    return 0;
                }
                if entry.tag == ControlTag::FloatSpin && code == 0x0200 {
                    let _ = (*state).event_tx.send(UiEvent::DialogValueChanged {
                        dialog_id: (*state).dialog_id,
                        control_id: id,
                        value: DialogValue::Int(0),
                    });
                    return 0;
                }
                let interesting = matches!(
                    (entry.tag, code),
                    (ControlTag::Check, 0)
                        | (ControlTag::Button, 0)
                        | (ControlTag::Edit, 0x0300)
                        | (ControlTag::Spin, 0x0300)
                        | (ControlTag::FloatSpin, 0x0300)
                        | (ControlTag::Combo, 1)
                        | (ControlTag::List, 1)
                        | (ControlTag::MultiLine, 0x0300)
                );
                if interesting {
                    let tx = (*state).event_tx.clone();
                    let dialog_id = (*state).dialog_id;
                    if entry.tag == ControlTag::Button {
                        let _ = tx.send(UiEvent::DialogButtonClicked {
                            dialog_id,
                            control_id: id,
                        });
                    } else if let Some(value) = read_entry_value(entry) {
                        let _ = tx.send(UiEvent::DialogValueChanged {
                            dialog_id,
                            control_id: id,
                            value,
                        });
                    }
                }
            }
            0
        }
        WM_CLOSE => {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const DialogWndState;
            if !state.is_null() {
                let _ = (*state).event_tx.send(UiEvent::DialogClosed {
                    dialog_id: (*state).dialog_id,
                    accepted: false,
                });
            }
            0
        }
        WM_NCDESTROY => {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogWndState;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !state.is_null() {
                drop(Box::from_raw(state));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn lparam_is_null(lparam: LPARAM) -> bool {
    lparam == 0
}

unsafe fn notify_from_hwnd(dialog_id: u32, tx: Sender<UiEvent>, hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    let id = windows_sys::Win32::UI::WindowsAndMessaging::GetDlgCtrlID(hwnd) as u16;
    let pos = SendMessageW(hwnd, TBM_GETPOS, 0, 0) as i64;
    let _ = tx.send(UiEvent::DialogValueChanged {
        dialog_id,
        control_id: id,
        value: DialogValue::Int(pos),
    });
}

impl Drop for PseudoModalDialog {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
                self.hwnd = null_mut();
            }
            if !self.font.is_null() {
                DeleteObject(self.font);
                self.font = null_mut();
            }
            if !self.mono_font.is_null() {
                DeleteObject(self.mono_font);
                self.mono_font = null_mut();
            }
            for &owner in self.disabled_owners.iter().rev() {
                EnableWindow(owner, 1);
            }
            if let Some(&first_owner) = self.disabled_owners.first() {
                SetForegroundWindow(first_owner);
            }
            if !self.prev_focus.is_null() {
                SetFocus(self.prev_focus);
            }
        }
        if self.clear_modal_on_drop {
            if let Some(pw) = self.pause_wake.as_ref() {
                pw.clear_bits(pause_bits::MODAL);
            }
        }
    }
}

fn create_mono_font(dpi: u32) -> HFONT {
    let face = to_wide_null("Consolas");
    unsafe {
        CreateFontW(
            -scale_dip(12, dpi),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            0,
            0,
            face.as_ptr(),
        )
    }
}

pub(super) fn create_message_font_for_dpi(dpi: u32) -> HFONT {
    unsafe {
        let mut ncm: NONCLIENTMETRICSW = std::mem::zeroed();
        ncm.cbSize = std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
        if SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS,
            ncm.cbSize,
            (&mut ncm as *mut NONCLIENTMETRICSW).cast(),
            0,
            dpi,
        ) != 0
        {
            let mut lf = ncm.lfMessageFont;
            if lf.lfHeight == 0 {
                lf.lfHeight = -scale_dip(12, dpi);
            }
            return CreateFontIndirectW(&lf);
        }
        null_mut()
    }
}

fn convert_layout(
    spec: &DialogLayoutSpec,
    dpi: u32,
    meta_map: &mut HashMap<u16, DialogControlSpec>,
) -> LayoutNode {
    match spec {
        DialogLayoutSpec::Control(c) => {
            meta_map.insert(c.id, c.clone());
            LayoutNode::Control {
                id: c.id,
                pref_w: scale_dip(c.pref_w_dip, dpi),
                pref_h: scale_dip(c.pref_h_dip, dpi),
                expand_x: c.expand_x,
            }
        }
        DialogLayoutSpec::VStack {
            spacing_dip,
            children,
        } => LayoutNode::VStack {
            spacing: scale_dip(*spacing_dip, dpi),
            children: children
                .iter()
                .map(|c| convert_layout(c, dpi, meta_map))
                .collect(),
        },
        DialogLayoutSpec::HStack {
            spacing_dip,
            children,
        } => LayoutNode::HStack {
            spacing: scale_dip(*spacing_dip, dpi),
            children: children
                .iter()
                .map(|c| convert_layout(c, dpi, meta_map))
                .collect(),
        },
        DialogLayoutSpec::TwoColumn {
            left_percent,
            col_spacing_dip,
            row_spacing_dip,
            left,
            right,
        } => LayoutNode::TwoColumn {
            left_percent: *left_percent,
            col_spacing: scale_dip(*col_spacing_dip, dpi),
            row_spacing: scale_dip(*row_spacing_dip, dpi),
            left: left
                .iter()
                .map(|c| convert_layout(c, dpi, meta_map))
                .collect(),
            right: right
                .iter()
                .map(|c| convert_layout(c, dpi, meta_map))
                .collect(),
        },
        DialogLayoutSpec::Spacer => LayoutNode::Spacer,
        DialogLayoutSpec::GroupBox {
            id,
            title,
            padding_dip,
            child,
        } => {
            meta_map.insert(
                *id,
                DialogControlSpec {
                    id: *id,
                    text: title.clone(),
                    kind: DialogControlKind::Button { is_default: false },
                    pref_w_dip: 100,
                    pref_h_dip: 40,
                    expand_x: true,
                },
            );
            LayoutNode::GroupBox {
                id: *id,
                padding: scale_dip(*padding_dip, dpi),
                header_h: scale_dip(16, dpi),
                child: Box::new(convert_layout(child, dpi, meta_map)),
            }
        }
        DialogLayoutSpec::Scrollable {
            id,
            viewport_h_dip,
            child,
        } => LayoutNode::Scrollable {
            id: *id,
            viewport_h: scale_dip(*viewport_h_dip, dpi),
            spacing: scale_dip(4, dpi),
            scrollbar_w: scale_dip(SCROLLBAR_DIP, dpi),
            child: Box::new(convert_layout(child, dpi, meta_map)),
        },
    }
}


/// True when the current focus belongs to `parent` (pseudo-modal dialogs must
/// always own the keyboard focus while open).
fn focus_inside(parent: HWND, expected: HWND) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::IsChild;
    unsafe {
        let focus = GetFocus();
        focus == expected || (!focus.is_null() && IsChild(parent, focus) != 0)
    }
}

#[allow(clippy::too_many_arguments)]
fn create_control(
    parent: HWND,
    hinst: HINSTANCE,
    font: HFONT,
    mono_font: HFONT,
    ctrl: &DialogControlSpec,
    placed: &PlacedControl,
    dpi: u32,
    dialog_id: u32,
    event_tx: &Sender<UiEvent>,
) -> (HWND, HWND, ControlTag) {
    let rect = RECT {
        left: placed.rect.x,
        top: placed.rect.y,
        right: placed.rect.right(),
        bottom: placed.rect.bottom(),
    };
    if placed.is_group {
        let hwnd = create_stock(
            "BUTTON",
            ctrl,
            &ctrl.text,
            WS_CHILD | WS_VISIBLE | (BS_GROUPBOX as u32),
            rect,
            parent,
            hinst,
            font,
        );
        if !hwnd.is_null() {
            unsafe {
                // Transparent frame: the hosting page paints the background
                // (COLOR_BTNFACE on standalone dialogs, COLOR_WINDOW on tab
                // pages), so group interiors always match their dialog.
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_TRANSPARENT as isize);
                install_groupbox_background(hwnd);
            }
        }
        return (hwnd, null_mut(), ControlTag::Group);
    }
    match &ctrl.kind {
        DialogControlKind::Label => {
            let hwnd = create_stock(
                "STATIC",
                ctrl,
                &ctrl.text,
                WS_CHILD | WS_VISIBLE | SS_LEFT_STYLE,
                rect,
                parent,
                hinst,
                font,
            );
            (hwnd, null_mut(), ControlTag::Label)
        }
        DialogControlKind::Hint => {
            let hwnd = create_stock(
                "STATIC",
                ctrl,
                &ctrl.text,
                WS_CHILD | WS_VISIBLE | SS_LEFT_STYLE | SS_GRAYSTRING,
                rect,
                parent,
                hinst,
                font,
            );
            (hwnd, null_mut(), ControlTag::Hint)
        }
        DialogControlKind::CheckBox { checked } => {
            let hwnd = create_stock(
                "BUTTON",
                ctrl,
                &ctrl.text,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | (BS_AUTOCHECKBOX as u32),
                rect,
                parent,
                hinst,
                font,
            );
            if !hwnd.is_null() {
                unsafe {
                    SendMessageW(
                        hwnd,
                        BM_SETCHECK,
                        if *checked { BST_CHECKED } else { 0 },
                        0,
                    );
                }
            }
            (hwnd, null_mut(), ControlTag::Check)
        }
        DialogControlKind::Button { is_default } => {
            let bs = if *is_default {
                BS_DEFPUSHBUTTON
            } else {
                BS_PUSHBUTTON
            };
            let hwnd = create_stock(
                "BUTTON",
                ctrl,
                &ctrl.text,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | (bs as u32),
                rect,
                parent,
                hinst,
                font,
            );
            (hwnd, null_mut(), ControlTag::Button)
        }
        DialogControlKind::Edit { text } => {
            let hwnd = create_stock(
                "EDIT",
                ctrl,
                text,
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | (ES_AUTOHSCROLL as u32),
                rect,
                parent,
                hinst,
                font,
            );
            (hwnd, null_mut(), ControlTag::Edit)
        }
        DialogControlKind::ComboBox { items, selected } => {
            let hwnd = create_stock(
                "COMBOBOX",
                ctrl,
                "",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | (CBS_DROPDOWNLIST as u32),
                rect,
                parent,
                hinst,
                font,
            );
            if !hwnd.is_null() {
                for item in items {
                    let wide = to_wide_null(item);
                    unsafe { SendMessageW(hwnd, CB_ADDSTRING, 0, wide.as_ptr() as LPARAM) };
                }
                unsafe {
                    SendMessageW(hwnd, CB_SETCURSEL, *selected, 0);
                }
            }
            (hwnd, null_mut(), ControlTag::Combo)
        }
        DialogControlKind::Spin { value, min, max } => {
            let hwnd = create_stock(
                "EDIT",
                ctrl,
                &value.to_string(),
                WS_CHILD
                    | WS_VISIBLE
                    | WS_BORDER
                    | WS_TABSTOP
                    | (ES_AUTOHSCROLL as u32)
                    | ES_NUMBER,
                rect,
                parent,
                hinst,
                font,
            );
            let up_w = scale_dip(16, dpi);
            let up_rect = RECT {
                left: (rect.right - rect.left - up_w).max(0),
                top: 0,
                right: rect.right - rect.left,
                bottom: rect.bottom - rect.top,
            };
            let up_class = to_wide_null(UPDOWN_CLASS);
            let up = unsafe {
                CreateWindowExW(
                    0,
                    up_class.as_ptr(),
                    std::ptr::null(),
                    WS_CHILD | WS_VISIBLE | UDS_ALIGNRIGHT | UDS_SETBUDDYINT | UDS_ARROWKEYS | UDS_NOTHOUSANDS,
                    up_rect.left,
                    up_rect.top,
                    up_rect.right - up_rect.left,
                    up_rect.bottom - up_rect.top,
                    hwnd,
                    0usize as _,
                    hinst,
                    std::ptr::null(),
                )
            };
            if !up.is_null() {
                unsafe {
                    SendMessageW(
                        up,
                        TBD_SETUP,
                        (*min).clamp(i32::MIN as i64, i32::MAX as i64) as usize,
                        (*max).clamp(i32::MIN as i64, i32::MAX as i64) as isize,
                    );
                }
            }
            (hwnd, up, ControlTag::Spin)
        }
        DialogControlKind::FloatSpin { text } => {
            let up_w = scale_dip(16, dpi);
            let edit_rect = RECT {
                left: rect.left,
                top: rect.top,
                right: (rect.right - up_w).max(rect.left + 20),
                bottom: rect.bottom,
            };
            let hwnd = create_stock(
                "EDIT",
                ctrl,
                text,
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | (ES_AUTOHSCROLL as u32),
                edit_rect,
                parent,
                hinst,
                font,
            );
            let up_class = to_wide_null(UPDOWN_CLASS);
            let up = unsafe {
                CreateWindowExW(
                    0,
                    up_class.as_ptr(),
                    std::ptr::null(),
                    WS_CHILD | WS_VISIBLE | UDS_ARROWKEYS,
                    edit_rect.right,
                    rect.top,
                    (rect.right - edit_rect.right).max(up_w),
                    rect.bottom - rect.top,
                    parent,
                    0usize as _,
                    hinst,
                    std::ptr::null(),
                )
            };
            if !up.is_null() {
                unsafe {
                    SendMessageW(up, UDM_SETBUDDY, hwnd as WPARAM, 0);
                    SendMessageW(up, TBD_SETUP, 0, 100);
                    SendMessageW(up, UDM_SETPOS32, 0, 50);
                }
            }
            (hwnd, up, ControlTag::FloatSpin)
        }
        DialogControlKind::TrackBar { value, min, max, show_readout } => {
            let readout_w = if *show_readout { scale_dip(40, dpi) } else { 0 };
            let bar_rect = RECT {
                left: rect.left,
                top: rect.top,
                right: (rect.right - readout_w).max(rect.left + 20),
                bottom: rect.bottom,
            };
            let bar = create_stock(
                TRACKBAR_CLASS,
                ctrl,
                "",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                bar_rect,
                parent,
                hinst,
                font,
            );
            if !bar.is_null() {
                unsafe {
                    // Long movie timelines exceed the packed 16-bit range.
                    SendMessageW(bar, TBM_SETRANGEMIN, 0, *min as isize);
                    SendMessageW(bar, TBM_SETRANGEMAX, 1, *max as isize);
                    SendMessageW(bar, TBM_SETPOS, 1, *value as isize);
                    SendMessageW(
                        bar,
                        TBM_SETPAGESIZE,
                        0,
                        ((*max - *min).max(1) / 10).max(1) as isize,
                    );
                }
            }
            if !show_readout {
                return (bar, null_mut(), ControlTag::TrackBar);
            }
            let readout = create_stock(
                "STATIC",
                ctrl,
                &format!("{value}{}", ctrl.text),
                WS_CHILD | WS_VISIBLE | SS_LEFT_STYLE | SS_CENTERIMAGE,
                RECT {
                    left: bar_rect.right + scale_dip(4, dpi),
                    top: rect.top,
                    right: rect.right,
                    bottom: rect.bottom,
                },
                parent,
                hinst,
                font,
            );
            (bar, readout, ControlTag::TrackBar)
        }
        DialogControlKind::ListView { items, selected, .. } => {
            let hwnd = create_stock(
                "LISTBOX",
                ctrl,
                "",
                WS_CHILD
                    | WS_VISIBLE
                    | WS_TABSTOP
                    | WS_BORDER
                    | WS_VSCROLL
                    | WS_HSCROLL
                    | (LBS_NOTIFY as u32),
                rect,
                parent,
                hinst,
                font,
            );
            if !hwnd.is_null() {
                for item in items {
                    let wide = to_wide_null(item);
                    unsafe { SendMessageW(hwnd, LB_ADDSTRING, 0, wide.as_ptr() as LPARAM) };
                }
                unsafe {
                    SendMessageW(hwnd, LB_SETCURSEL, *selected, 0);
                }
            }
            (hwnd, null_mut(), ControlTag::List)
        }
        DialogControlKind::Table {
            columns,
            items,
            selected,
            ..
        } => {
            let hwnd = create_stock(
                "SysListView32",
                ctrl,
                "",
                WS_CHILD
                    | WS_VISIBLE
                    | WS_TABSTOP
                    | WS_BORDER
                    | LVS_REPORT
                    | LVS_SINGLESEL
                    | LVS_SHOWSELALWAYS,
                rect,
                parent,
                hinst,
                font,
            );
            if !hwnd.is_null() {
                unsafe {
                    let ex = (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize;
                    SendMessageW(hwnd, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex);
                    let total_w = (rect.right - rect.left - scale_dip(22, dpi)).max(120);
                    let mut used_w = 0;
                    for (idx, (title, width_dip)) in columns.iter().enumerate() {
                        let mut wide = to_wide_null(title);
                        let cx = if idx + 1 == columns.len() {
                            (total_w - used_w).max(scale_dip(*width_dip, dpi).min(total_w / 2))
                        } else {
                            let w = scale_dip(*width_dip, dpi);
                            used_w += w;
                            w
                        };
                        let col = LVCOLUMNW {
                            mask: LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM,
                            fmt: 0,
                            cx,
                            pszText: wide.as_mut_ptr(),
                            cchTextMax: 0,
                            iSubItem: idx as i32,
                            iImage: 0,
                            iOrder: 0,
                            cxMin: 0,
                            cxDefault: 0,
                            cxIdeal: 0,
                        };
                        SendMessageW(
                            hwnd,
                            LVM_INSERTCOLUMNW,
                            idx,
                            (&col as *const LVCOLUMNW) as LPARAM,
                        );
                    }
                    populate_table_items(hwnd, items, *selected);
                }
            }
            (hwnd, null_mut(), ControlTag::Table)
        }
        DialogControlKind::MultiLineEdit { text, readonly } => {
            let mut style = WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_TABSTOP
                | WS_VSCROLL
                | (ES_MULTILINE as u32)
                | (ES_AUTOVSCROLL as u32)
                | (ES_WANTRETURN as u32);
            if *readonly {
                style |= ES_READONLY as u32;
            }
            let hwnd = create_stock("EDIT", ctrl, text, style, rect, parent, hinst, font);
            if !hwnd.is_null() {
                unsafe {
                    if !mono_font.is_null() {
                        // Log window uses `Consolas 9pt` like `LogForm.cs`.
                        SendMessageW(hwnd, WM_SETFONT, mono_font as WPARAM, 1);
                    }
                    if *readonly {
                        SendMessageW(hwnd, EM_SETREADONLY, 1, 0);
                    }
                }
            }
            (hwnd, null_mut(), ControlTag::MultiLine)
        }
        DialogControlKind::FramePreview => {
            let hwnd = create_stock(super::controls::PREVIEW_CLASS, ctrl, "", WS_CHILD | WS_VISIBLE,
                rect, parent, hinst, font);
            (hwnd, null_mut(), ControlTag::FramePreview)
        }
        DialogControlKind::ColorGrid64 { selected, colors } => {
            let hwnd = create_color_grid(
                parent,
                ctrl.id,
                rect,
                **colors,
                *selected,
                dpi,
                dialog_id,
                event_tx.clone(),
            );
            (hwnd, null_mut(), ControlTag::Grid)
        }
        DialogControlKind::KeyCapture { value } => {
            let hwnd = create_key_capture(
                parent,
                ctrl.id,
                rect,
                value.clone(),
                dialog_id,
                event_tx.clone(),
            );
            if !hwnd.is_null() {
                unsafe {
                    if !font.is_null() {
                        // Custom controls do not inherit the dialog font
                        // automatically, so push the DPI-scaled message font.
                        SendMessageW(hwnd, WM_SETFONT, font as WPARAM, 1);
                    }
                    install_focus_reveal(hwnd);
                }
            }
            (hwnd, null_mut(), ControlTag::KeyCapture)
        }
    }
}

unsafe fn populate_table_items(hwnd: HWND, items: &[String], selected: usize) {
    SendMessageW(hwnd, LVM_DELETEALLITEMS, 0, 0);
    for (row_idx, line) in items.iter().enumerate() {
        let mut cells = line.split('\t');
        let first = cells.next().unwrap_or("");
        let mut wide = to_wide_null(first);
        let item = LVITEMW {
            mask: LVIF_TEXT,
            iItem: row_idx as i32,
            iSubItem: 0,
            state: 0,
            stateMask: 0,
            pszText: wide.as_mut_ptr(),
            cchTextMax: 0,
            iImage: 0,
            lParam: 0,
            iIndent: 0,
            iGroupId: 0,
            cColumns: 0,
            puColumns: std::ptr::null_mut(),
            piColFmt: std::ptr::null_mut(),
            iGroup: 0,
        };
        SendMessageW(hwnd, LVM_INSERTITEMW, 0, (&item as *const LVITEMW) as LPARAM);
        for (col_idx, cell) in cells.enumerate() {
            let mut sub_wide = to_wide_null(cell);
            let sub = LVITEMW {
                mask: LVIF_TEXT,
                iItem: row_idx as i32,
                iSubItem: (col_idx + 1) as i32,
                state: 0,
                stateMask: 0,
                pszText: sub_wide.as_mut_ptr(),
                cchTextMax: 0,
                iImage: 0,
                lParam: 0,
                iIndent: 0,
                iGroupId: 0,
                cColumns: 0,
                puColumns: std::ptr::null_mut(),
                piColFmt: std::ptr::null_mut(),
                iGroup: 0,
            };
            SendMessageW(
                hwnd,
                LVM_SETITEMTEXTW,
                row_idx,
                (&sub as *const LVITEMW) as LPARAM,
            );
        }
    }
    if !items.is_empty() {
        select_table_row(hwnd, selected.min(items.len() - 1));
    }
}

unsafe fn select_table_row(hwnd: HWND, row: usize) {
    let clear = LVITEMW {
        mask: LVIF_STATE,
        iItem: -1,
        iSubItem: 0,
        state: 0,
        stateMask: LVIS_SELECTED | LVIS_FOCUSED,
        pszText: std::ptr::null_mut(),
        cchTextMax: 0,
        iImage: 0,
        lParam: 0,
        iIndent: 0,
        iGroupId: 0,
        cColumns: 0,
        puColumns: std::ptr::null_mut(),
        piColFmt: std::ptr::null_mut(),
        iGroup: 0,
    };
    SendMessageW(
        hwnd,
        LVM_SETITEMSTATE,
        usize::MAX,
        (&clear as *const LVITEMW) as LPARAM,
    );
    let set = LVITEMW {
        mask: LVIF_STATE,
        iItem: row as i32,
        iSubItem: 0,
        state: LVIS_SELECTED | LVIS_FOCUSED,
        stateMask: LVIS_SELECTED | LVIS_FOCUSED,
        pszText: std::ptr::null_mut(),
        cchTextMax: 0,
        iImage: 0,
        lParam: 0,
        iIndent: 0,
        iGroupId: 0,
        cColumns: 0,
        puColumns: std::ptr::null_mut(),
        piColFmt: std::ptr::null_mut(),
        iGroup: 0,
    };
    SendMessageW(hwnd, LVM_SETITEMSTATE, row, (&set as *const LVITEMW) as LPARAM);
}

#[allow(clippy::too_many_arguments)]
fn create_stock(
    class_name: &str,
    ctrl: &DialogControlSpec,
    text: &str,
    style: u32,
    rect: RECT,
    parent: HWND,
    hinst: HINSTANCE,
    font: HFONT,
) -> HWND {
    let cls = to_wide_null(class_name);
    let txt = to_wide_null(text);
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            cls.as_ptr(),
            txt.as_ptr(),
            style,
            rect.left,
            rect.top,
            (rect.right - rect.left).max(1),
            (rect.bottom - rect.top).max(1),
            parent,
            ctrl.id as usize as _,
            hinst,
            std::ptr::null(),
        )
    };
    if !hwnd.is_null() {
        unsafe {
            if !font.is_null() {
                SendMessageW(hwnd, WM_SETFONT, font as WPARAM, 1);
            }
            MoveWindow(
                hwnd,
                rect.left,
                rect.top,
                (rect.right - rect.left).max(1),
                (rect.bottom - rect.top).max(1),
                0,
            );
        }
        install_focus_reveal(hwnd);
    }
    hwnd
}

fn read_entry_value(entry: &ControlEntry) -> Option<DialogValue> {
    unsafe {
        match entry.tag {
            ControlTag::Check => Some(DialogValue::Bool(
                SendMessageW(entry.hwnd, BM_GETCHECK, 0, 0) as usize == BST_CHECKED,
            )),
            ControlTag::Combo => {
                let sel = SendMessageW(entry.hwnd, CB_GETCURSEL, 0, 0);
                (sel >= 0).then_some(DialogValue::Index(sel as usize))
            }
            ControlTag::List => {
                let sel = SendMessageW(entry.hwnd, LB_GETCURSEL, 0, 0);
                (sel >= 0).then_some(DialogValue::Index(sel as usize))
            }
            ControlTag::Table => {
                let sel = SendMessageW(entry.hwnd, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
                (sel >= 0).then_some(DialogValue::Index(sel as usize))
            }
            ControlTag::Grid => Some(DialogValue::Index(grid_selected(entry.hwnd))),
            ControlTag::KeyCapture => key_capture_value(entry.hwnd),
            ControlTag::TrackBar => {
                Some(DialogValue::Int(SendMessageW(entry.hwnd, TBM_GETPOS, 0, 0) as i64))
            }
            ControlTag::Edit | ControlTag::MultiLine | ControlTag::FloatSpin => {
                Some(DialogValue::Text(window_text(entry.hwnd)))
            }
            ControlTag::Spin => {
                let text = window_text(entry.hwnd);
                text.trim().parse::<i64>().ok().map(DialogValue::Int)
            }
            _ => None,
        }
    }
}

fn read_control(entry: &ControlEntry) -> Option<DialogValue> {
    read_entry_value(entry)
}

fn window_text(hwnd: HWND) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextLengthW;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let read = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..read.max(0) as usize])
    }
}

fn write_control(entry: &ControlEntry, value: &DialogValue) {
    unsafe {
        match entry.tag {
            ControlTag::Check => {
                SendMessageW(
                    entry.hwnd,
                    BM_SETCHECK,
                    if value.as_bool() { BST_CHECKED } else { 0 },
                    0,
                );
            }
            ControlTag::Combo => {
                SendMessageW(entry.hwnd, CB_SETCURSEL, value.as_index(), 0);
            }
            ControlTag::List => {
                SendMessageW(entry.hwnd, LB_SETCURSEL, value.as_index(), 0);
            }
            ControlTag::Table => {
                select_table_row(entry.hwnd, value.as_index());
            }
            ControlTag::Grid => set_grid_selected(entry.hwnd, value.as_index()),
            ControlTag::KeyCapture => set_key_capture_value(entry.hwnd, value),
            ControlTag::TrackBar => {
                SendMessageW(entry.hwnd, TBM_SETPOS, 1, value.as_int() as isize);
                if !entry.aux.is_null() {
                    let text = to_wide_null(&format!("{}{}", value.as_int(), entry.suffix));
                    SetWindowTextW(entry.aux, text.as_ptr());
                }
            }
            ControlTag::Edit | ControlTag::Spin | ControlTag::FloatSpin => {
                let text = match value {
                    DialogValue::Text(text) => text.clone(),
                    other => other.as_int().to_string(),
                };
                let wide = to_wide_null(&text);
                SetWindowTextW(entry.hwnd, wide.as_ptr());
            }
            ControlTag::MultiLine => {
                let wide = to_wide_null(value.as_text());
                SetWindowTextW(entry.hwnd, wide.as_ptr());
            }
            _ => {}
        }
    }
}

/// The 64 NES palette swatches used by the editor grid.
pub fn window_is_visible(hwnd: isize) -> bool {
    unsafe { IsWindowVisible(hwnd_from_isize(hwnd)) != 0 }
}

pub fn parent_of(hwnd: isize) -> isize {
    unsafe { GetParent(hwnd_from_isize(hwnd)) as isize }
}

/// Measurement helper for the UI probe: client rect of a dialog.
pub fn client_size(hwnd: isize) -> (i32, i32) {
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hwnd_from_isize(hwnd), &mut rect) };
    (rect.right - rect.left, rect.bottom - rect.top)
}

/// Measurement helper: screen rect of a dialog.
pub fn screen_rect(hwnd: isize) -> Option<UiRect> {
    window_rect_screen(hwnd).map(|(x, y, w, h)| UiRect { x, y, w, h })
}

#[allow(dead_code)]
fn _unused() {}

/// One laid-out control produced by the headless measurement pass.
#[derive(Debug, Clone)]
pub struct MeasuredControl {
    pub id: u16,
    pub rect: RectI32,
    /// Legal container for this control (the tab content rect, or the inner
    /// content rect of the scroll region that hosts it).
    pub container: RectI32,
    pub text: String,
    pub kind: &'static str,
    pub is_group: bool,
}

/// Per-tab layout measurement (no HWND required) used by `--probe-ui`.
#[derive(Debug, Clone)]
pub struct MeasuredTab {
    pub title: String,
    pub controls: Vec<MeasuredControl>,
    pub content_w: i32,
    pub content_h: i32,
    pub page_w: i32,
    pub page_h: i32,
}

fn control_kind_tag(kind: &DialogControlKind) -> &'static str {
    match kind {
        DialogControlKind::Label => "label",
        DialogControlKind::Hint => "hint",
        DialogControlKind::CheckBox { .. } => "check",
        DialogControlKind::Button { .. } => "button",
        DialogControlKind::Edit { .. } => "edit",
        DialogControlKind::ComboBox { .. } => "combo",
        DialogControlKind::Spin { .. } => "spin",
        DialogControlKind::FloatSpin { .. } => "floatspin",
        DialogControlKind::TrackBar { .. } => "trackbar",
        DialogControlKind::ListView { .. } | DialogControlKind::Table { .. } => "list",
        DialogControlKind::MultiLineEdit { .. } => "multiline",
        DialogControlKind::FramePreview => "preview",
        DialogControlKind::ColorGrid64 { .. } => "grid",
        DialogControlKind::KeyCapture { .. } => "keycapture",
    }
}

/// Headless `Measure -> Arrange` for a whole dialog spec at a simulated DPI.
pub fn measure_spec(spec: &DialogSpec, dpi: u32) -> Vec<MeasuredTab> {
    measure_spec_in_client(spec, dpi, dialog_client_size(spec, dpi))
}

/// Measures a spec with a supplied client size, independent of screen metrics.
pub fn measure_spec_in_client(spec: &DialogSpec, dpi: u32, client: (i32, i32)) -> Vec<MeasuredTab> {
    let dpi = dpi.max(72);
    let margin = scale_dip(10, dpi);
    let footer_h = scale_dip(34, dpi);
    let (client_w, client_h) = client;
    let show_tabs = spec.tabs.len() > 1 || spec.tabs.first().is_some_and(|t| !t.title.is_empty());
    let (page_w, page_h) = if show_tabs {
        let tab_w = (client_w - margin * 2).max(200);
        let tab_h = (client_h - margin * 3 - footer_h).max(120);
        ((tab_w - 12).max(160), (tab_h - 28).max(80))
    } else {
        (
            (client_w - margin * 2).max(200),
            (client_h - margin * 2 - footer_h).max(120),
        )
    };
    let pad = scale_dip(8, dpi);
    let gutter = scale_dip(SCROLLBAR_DIP, dpi);
    let full_w = (page_w - pad * 2).max(120);
    spec.tabs
        .iter()
        .map(|tab| {
            let mut meta: HashMap<u16, DialogControlSpec> = HashMap::new();
            let node = convert_layout(&tab.layout, dpi, &mut meta);
            let result = arrange_page(node, &meta, dpi, pad, (full_w - gutter).max(120), page_h);
            let content_w = (page_w - pad - gutter).max(120);
            let content_h = (result.content_size.h + pad * 2).max(page_h);
            let mut controls = Vec::new();
            for placed in &result.placed {
                let Some(ctrl) = meta.get(&placed.id) else {
                    continue;
                };
                let container = result
                    .scroll_regions
                    .iter()
                    .find(|region| {
                        placed.rect.x >= region.viewport.x
                            && placed.rect.y >= region.viewport.y
                            && placed.rect.right() <= region.viewport.right()
                            && placed.rect.bottom() <= region.viewport.y + region.content_h
                    })
                    .map(|region| RectI32 {
                        x: region.viewport.x,
                        y: region.viewport.y,
                        w: region.viewport.w,
                        h: region.content_h,
                    })
                    .unwrap_or(RectI32 {
                        x: 0,
                        y: 0,
                        w: content_w,
                        h: content_h,
                    });
                controls.push(MeasuredControl {
                    id: placed.id,
                    rect: placed.rect,
                    container,
                    text: ctrl.text.clone(),
                    kind: if placed.is_group {
                        "group"
                    } else {
                        control_kind_tag(&ctrl.kind)
                    },
                    is_group: placed.is_group,
                });
            }
            MeasuredTab {
                title: tab.title.clone(),
                controls,
                content_w,
                content_h,
                page_w,
                page_h,
            }
        })
        .collect()
}
