use crate::win32::menu::MenuBarHost;
use crate::win32::{hwnd_from_isize, monitor_work_rect, to_wide_null, window_rect_screen};
use crate::{sdl_host::SdlWindow, MouseBtn, RectI32, UiEvent};
use std::ptr::null_mut;
use std::sync::mpsc::Sender;
use std::sync::Once;
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, SBARS_SIZEGRIP, SB_SETPARTS,
    SB_SETTEXTW, STATUSCLASSNAMEW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowLongPtrW, LoadCursorW,
    IsIconic, IsZoomed, MoveWindow, RegisterClassExW, SendMessageW, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, CREATESTRUCTW, CS_DBLCLKS, CS_OWNDC, GWLP_USERDATA, IDC_ARROW, SWP_NOACTIVATE,
    SWP_NOSENDCHANGING, SWP_NOZORDER, SW_HIDE, SW_RESTORE, SW_SHOWNA, WM_CREATE, WM_DROPFILES, WM_ERASEBKGND,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SIZE, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_ACCEPTFILES, WS_VISIBLE,
};

static REGISTER_GAME_CHILD: Once = Once::new();

struct ChildMouseState {
    tx: Sender<UiEvent>,
}

fn ensure_game_child_class(hinst: HINSTANCE) {
    REGISTER_GAME_CHILD.call_once(|| unsafe {
        let cls_name = to_wide_null("YukiNES_GameChild");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS | CS_OWNDC,
            lpfnWndProc: Some(game_child_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_name.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc);
    });
}

unsafe extern "system" fn game_child_wndproc(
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
        WM_DROPFILES => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const ChildMouseState;
            super::file_drop::dispatch(hwnd, wparam, ptr.as_ref().map(|s| &s.tx));
            0
        }
        WM_ERASEBKGND => 1,
        windows_sys::Win32::UI::WindowsAndMessaging::WM_SETCURSOR
            if super::platform::game_cursor_hidden(hwnd as isize) => 1,
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const ChildMouseState;
            if !ptr.is_null() {
                let state = &*ptr;
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                let ev = match msg {
                    WM_MOUSEMOVE => UiEvent::GameMouseMove { x, y },
                    WM_LBUTTONDOWN => UiEvent::GameMouseDown {
                        button: MouseBtn::Left,
                        x,
                        y,
                    },
                    WM_LBUTTONUP => UiEvent::GameMouseUp {
                        button: MouseBtn::Left,
                        x,
                        y,
                    },
                    WM_RBUTTONDOWN => UiEvent::GameMouseDown {
                        button: MouseBtn::Right,
                        x,
                        y,
                    },
                    WM_RBUTTONUP => UiEvent::GameMouseUp {
                        button: MouseBtn::Right,
                        x,
                        y,
                    },
                    _ => unreachable!(),
                };
                // Forward mouse events once without stealing keyboard focus from parent SDL HWND.
                let _ = state.tx.send(ev);
            }
            0
        }
        WM_NCDESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ChildMouseState;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub struct NormalHost {
    parent_hwnd: isize,
    status_hwnd: HWND,
    game_child_hwnd: HWND,
    fullscreen: bool,
    before_fullscreen: Option<(i32, i32, i32, i32)>,
    last_parts_width: i32,
    last_part_count: usize,
    last_segments: Vec<String>,
    status_write_count: u64,
}

impl NormalHost {
    pub(crate) fn create(
        parent_hwnd: isize,
        menu: &MenuBarHost,
        event_tx: Sender<UiEvent>,
    ) -> Result<Self, String> {
        unsafe {
            let icc = INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_BAR_CLASSES,
            };
            InitCommonControlsEx(&icc);
        }
        let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
        ensure_game_child_class(hinst);
        menu.attach(parent_hwnd);

        let status_hwnd = unsafe {
            CreateWindowExW(
                0,
                STATUSCLASSNAMEW,
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | SBARS_SIZEGRIP,
                0,
                0,
                0,
                0,
                hwnd_from_isize(parent_hwnd),
                1001usize as _,
                hinst,
                std::ptr::null(),
            )
        };
        if status_hwnd.is_null() {
            return Err("Failed to create STATUSCLASSNAMEW status bar".to_string());
        }

        let state_ptr = Box::into_raw(Box::new(ChildMouseState { tx: event_tx }));
        let cls = to_wide_null("YukiNES_GameChild");
        let game_child_hwnd = unsafe {
            CreateWindowExW(
                WS_EX_ACCEPTFILES,
                cls.as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                0,
                0,
                100,
                100,
                hwnd_from_isize(parent_hwnd),
                1002usize as _,
                hinst,
                state_ptr.cast(),
            )
        };
        if game_child_hwnd.is_null() {
            unsafe {
                drop(Box::from_raw(state_ptr));
                DestroyWindow(status_hwnd);
            }
            return Err("Failed to create child game HWND".to_string());
        }

        let mut host = Self {
            parent_hwnd,
            status_hwnd,
            game_child_hwnd,
            fullscreen: false,
            before_fullscreen: None,
            last_parts_width: -1,
            last_part_count: 0,
            last_segments: Vec::new(),
            status_write_count: 0,
        };
        host.sync_layout();
        Ok(host)
    }

    pub(crate) fn game_hwnd(&self) -> isize {
        self.game_child_hwnd as isize
    }

    pub(crate) fn status_hwnd(&self) -> isize {
        self.status_hwnd as isize
    }

    /// Number of actual Win32 `SB_SETPARTS` / `SB_SETTEXTW` writes issued since creation.
    pub fn status_write_count(&self) -> u64 {
        self.status_write_count
    }

    fn apply_status_parts(&mut self, count: usize) {
        if self.status_hwnd.is_null() || count == 0 {
            return;
        }
        let mut cr = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            GetClientRect(hwnd_from_isize(self.parent_hwnd), &mut cr);
        }
        let w = (cr.right - cr.left).max(400);
        if self.last_parts_width == w && self.last_part_count == count {
            return;
        }
        // Segmented status bar layout: info (spring) | State | NTSC/PAL/Dendy | Slot N | REC | FPS.
        let fixed_widths = [78, 118, 70, 62, 86];
        let mut parts = vec![0i32; count];
        if count == 6 {
            let right_sum: i32 = fixed_widths.iter().sum();
            parts[0] = (w - right_sum).max(120);
            let mut acc = parts[0];
            for i in 0..5 {
                acc += fixed_widths[i];
                parts[i + 1] = acc;
            }
            parts[5] = -1;
        } else {
            let step = w / (count as i32);
            for (i, p) in parts.iter_mut().enumerate() {
                *p = if i + 1 == count {
                    -1
                } else {
                    (i as i32 + 1) * step
                };
            }
        }
        unsafe {
            SendMessageW(
                self.status_hwnd,
                SB_SETPARTS,
                parts.len(),
                parts.as_ptr() as LPARAM,
            );
        }
        self.last_parts_width = w;
        self.last_part_count = count;
        self.status_write_count += 1;
    }

    pub fn set_status_segments(&mut self, texts: &[&str]) {
        if self.status_hwnd.is_null() || texts.is_empty() {
            return;
        }
        let count_changed = self.last_part_count != texts.len();
        self.apply_status_parts(texts.len());
        if self.last_segments.len() != texts.len() {
            self.last_segments.resize(texts.len(), String::new());
        }
        for (i, &t) in texts.iter().enumerate() {
            if !count_changed && self.last_segments[i] == t {
                continue;
            }
            let wide = to_wide_null(t);
            unsafe {
                SendMessageW(self.status_hwnd, SB_SETTEXTW, i, wide.as_ptr() as LPARAM);
            }
            self.last_segments[i].clear();
            self.last_segments[i].push_str(t);
            self.status_write_count += 1;
        }
    }

    pub fn set_window_fullscreen(
        &mut self,
        window: &SdlWindow,
        fullscreen: bool,
        menu: &MenuBarHost,
    ) -> Result<(), String> {
        // SDL measures the attached menu when restoring the window frame.
        // Attaching it afterwards would shrink the game area on every round trip.
        if fullscreen {
            let parent = hwnd_from_isize(self.parent_hwnd);
            if !self.fullscreen && unsafe { IsZoomed(parent) == 0 && IsIconic(parent) == 0 } {
                self.before_fullscreen = window_rect_screen(self.parent_hwnd);
            }
            window.set_fullscreen(true)?;
            self.set_fullscreen(true, menu);
        } else {
            self.set_fullscreen(false, menu);
            if let Err(error) = window.set_fullscreen(false) {
                self.set_fullscreen(window.is_fullscreen(), menu);
                return Err(error);
            }
            // SDL accounts for only one menu row. Restore the original frame so a wrapped
            // menu cannot move the caption down and shrink the client on each round trip.
            if let Some(bounds) = self.before_fullscreen.take() {
                if window_rect_screen(self.parent_hwnd) != Some(bounds) {
                    let (x, y, w, h) = bounds;
                    self.position_frame(x, y, w, h, true);
                }
            }
            self.sync_layout();
        }
        Ok(())
    }

    fn set_fullscreen(&mut self, fullscreen: bool, menu: &MenuBarHost) {
        self.fullscreen = fullscreen;
        if fullscreen {
            menu.detach(self.parent_hwnd);
            unsafe {
                ShowWindow(self.status_hwnd, SW_HIDE);
            }
        } else {
            menu.attach(self.parent_hwnd);
            unsafe {
                ShowWindow(self.status_hwnd, SW_SHOWNA);
            }
        }
        self.sync_layout();
    }

    fn position_frame(&self, x: i32, y: i32, w: i32, h: i32, exact: bool) -> bool {
        // Default WM_WINDOWPOSCHANGING processing clamps to the desktop's tracking size.
        // Allow larger presets while keeping normal tracking limits for mouse drags.
        let flags = SWP_NOZORDER | SWP_NOACTIVATE | if exact { SWP_NOSENDCHANGING } else { 0 };
        unsafe {
            SetWindowPos(hwnd_from_isize(self.parent_hwnd), null_mut(), x, y, w, h, flags) != 0
        }
    }

    /// Sizes the game child in physical pixels and measures the actual frame, menu and status bar.
    pub fn resize_game_area(&mut self, width: i32, height: i32, preset: bool) -> Option<RectI32> {
        let parent = hwnd_from_isize(self.parent_hwnd);
        if self.fullscreen || unsafe { IsIconic(parent) != 0 } {
            return None;
        }
        if unsafe { IsZoomed(parent) != 0 } {
            if !preset {
                return None;
            }
            unsafe { ShowWindow(parent, SW_RESTORE) };
        }
        let work = preset.then(|| monitor_work_rect(self.parent_hwnd)).flatten();
        let (mut game, _) = self.sync_layout();
        // A narrower window can wrap the native menu, so measure again after the first resize.
        for _ in 0..2 {
            let (x, y, outer_w, outer_h) = window_rect_screen(self.parent_hwnd)?;
            let w = outer_w + width - game.w;
            let h = outer_h + height - game.h;
            // Keep the caption reachable even when the requested game area exceeds the monitor.
            let (left, top) = work.map_or((x, y), |area| {
                (
                    x.clamp(area.left, (area.right - w).max(area.left)),
                    y.clamp(area.top, (area.bottom - h).max(area.top)),
                )
            });
            if (x, y, game.w, game.h) == (left, top, width, height) {
                break;
            }
            if !self.position_frame(left, top, w, h, preset) {
                return None;
            }
            (game, _) = self.sync_layout();
        }
        Some(game)
    }

    pub fn game_to_client(&self, x: i32, y: i32) -> (i32, i32) {
        (x, y)
    }

    pub fn sync_layout(&mut self) -> (RectI32, Option<RectI32>) {
        let mut cr = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            GetClientRect(hwnd_from_isize(self.parent_hwnd), &mut cr);
        }
        let cw = (cr.right - cr.left).max(1);
        let ch = (cr.bottom - cr.top).max(1);

        if self.fullscreen {
            unsafe {
                MoveWindow(self.game_child_hwnd, 0, 0, cw, ch, 1);
            }
            return (
                RectI32 {
                    x: 0,
                    y: 0,
                    w: cw,
                    h: ch,
                },
                None,
            );
        }

        unsafe {
            SendMessageW(self.status_hwnd, WM_SIZE, 0, 0);
        }
        let sb_h = window_rect_screen(self.status_hwnd as isize)
            .map(|r| r.3)
            .unwrap_or(22)
            .max(1);
        let game_h = (ch - sb_h).max(1);
        unsafe {
            MoveWindow(self.game_child_hwnd, 0, 0, cw, game_h, 1);
            MoveWindow(self.status_hwnd, 0, game_h, cw, sb_h, 1);
        }
        if !self.last_segments.is_empty() {
            let count = self.last_segments.len();
            self.apply_status_parts(count);
        }
        (
            RectI32 {
                x: 0,
                y: 0,
                w: cw,
                h: game_h,
            },
            Some(RectI32 {
                x: 0,
                y: game_h,
                w: cw,
                h: sb_h,
            }),
        )
    }

    pub(crate) fn verify_tiling(&self) -> Result<(RectI32, RectI32), String> {
        let parent_c = crate::win32::client_rect_screen(self.parent_hwnd)
            .ok_or_else(|| "parent client_rect_screen failed".to_string())?;
        let child_r = window_rect_screen(self.game_child_hwnd as isize)
            .ok_or_else(|| "game child window_rect_screen failed".to_string())?;
        let sb_r = window_rect_screen(self.status_hwnd as isize)
            .ok_or_else(|| "status bar window_rect_screen failed".to_string())?;

        let game_rect = RectI32 {
            x: child_r.0 - parent_c.0,
            y: child_r.1 - parent_c.1,
            w: child_r.2,
            h: child_r.3,
        };
        let sb_rect = RectI32 {
            x: sb_r.0 - parent_c.0,
            y: sb_r.1 - parent_c.1,
            w: sb_r.2,
            h: sb_r.3,
        };
        if !self.fullscreen
            && (game_rect.x != 0
                || game_rect.y != 0
                || game_rect.w != parent_c.2
                || sb_rect.y != game_rect.bottom()
                || sb_rect.bottom() != parent_c.3)
        {
            return Err(format!(
                "Tiling mismatch: parent={parent_c:?} game={game_rect:?} sb={sb_rect:?}"
            ));
        }
        Ok((game_rect, sb_rect))
    }
}

impl Drop for NormalHost {
    fn drop(&mut self) {
        unsafe {
            if !self.game_child_hwnd.is_null() {
                DestroyWindow(self.game_child_hwnd);
                self.game_child_hwnd = null_mut();
            }
            if !self.status_hwnd.is_null() {
                DestroyWindow(self.status_hwnd);
                self.status_hwnd = null_mut();
            }
        }
    }
}
