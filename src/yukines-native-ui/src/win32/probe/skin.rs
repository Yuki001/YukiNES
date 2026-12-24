use super::super::{
    bring_to_front, capture_screen_rect_rgba, capture_window_rgba, capture_window_rgba_raw_alpha,
    dismiss_active_menu, find_window_by_class, find_window_by_title, is_topmost, pack_lparam,
    place_window_below, send_mouse_click_screen, set_window_rect_screen, skin_host::SkinHostMode,
    window_from_point_screen, window_rect_screen,
};
use crate::{
    probe::{ClickTarget, LayeredInspector, Pixels, Presentation},
    skin::{SkinSpec, SkinWindow},
    MenuSpec, PauseWakeHandle, SkinGeometrySpec, SkinHitResult, UiEvent,
};
use std::sync::mpsc::Sender;
use std::{
    path::Path,
    process::{Child, Command},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::GetCapture,
        WindowsAndMessaging::{
            GetWindowThreadProcessId, SendMessageW, HTCAPTION, WM_LBUTTONDOWN, WM_LBUTTONUP,
            WM_MOUSEMOVE, WM_NCLBUTTONDOWN, WM_NCRBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP,
        },
    },
};

pub fn right_click_skin(art: &SkinWindow, at: (i32, i32)) -> Result<(), String> {
    if art.hit_test(at.0, at.1) != SkinHitResult::Drag {
        return Err("Missing drag region".into());
    }
    let (x, y) = art.artwork_position();
    unsafe {
        SendMessageW(
            art.artwork_hwnd() as HWND,
            WM_NCRBUTTONUP,
            HTCAPTION as usize,
            pack_lparam(x + at.0, y + at.1),
        );
    }
    Ok(())
}

fn client(art: &SkinWindow, x: i32, y: i32) -> (HWND, i32, i32) {
    let vp = art.viewport_input_rect();
    if vp.contains(x, y) {
        (art.render_surface_hwnd() as HWND, x - vp.x, y - vp.y)
    } else {
        (art.artwork_hwnd() as HWND, x, y)
    }
}

pub fn skin_click(art: &SkinWindow, button: u8, menu: bool) -> Result<(), String> {
    let r = if menu {
        art.menu_button_rect_client()
    } else {
        art.viewport_input_rect()
    };
    let (hwnd, x, y) = client(art, r.x + r.w / 2, r.y + r.h / 2);
    let (down, up) = match button {
        1 => (WM_LBUTTONDOWN, WM_LBUTTONUP),
        3 => (WM_RBUTTONDOWN, WM_RBUTTONUP),
        _ => return Err("Unsupported mouse button".into()),
    };
    let mut expected = art.click_stats()?;
    match (button, menu) {
        (1, true) => expected.menu_button_clicks += 1,
        (1, false) => expected.viewport_clicks += 1,
        (3, _) if menu || !crate::win32::pump::raw_mouse_active() => expected.right_clicks += 1,
        _ => {}
    }
    unsafe {
        SendMessageW(hwnd, down, 0, pack_lparam(x, y));
        SendMessageW(hwnd, up, 0, pack_lparam(x, y));
    }
    let actual = art.click_stats()?;
    if expected != actual {
        return Err(format!(
            "Skin click routed incorrectly: expected {expected:?}, got {actual:?}"
        ));
    }
    Ok(())
}

/// Exercise the real capture path without moving the system cursor. The
/// second message is relative to the window at its *new* position.
pub fn drag_skin(
    art: &SkinWindow,
    grab: (i32, i32),
    delta: (i32, i32),
    should_move: bool,
    mut on_motion: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let start = art.artwork_position();
    let vp = art.viewport_input_rect();
    let hit = art.hit_test(grab.0, grab.1);
    if !should_move && hit == SkinHitResult::Client {
        let (hwnd, x, y) = client(art, grab.0, grab.1);
        let to = pack_lparam(x + delta.0, y + delta.1);
        unsafe {
            SendMessageW(hwnd, WM_LBUTTONDOWN, 1, pack_lparam(x, y));
            SendMessageW(hwnd, WM_MOUSEMOVE, 1, to);
            SendMessageW(hwnd, WM_LBUTTONUP, 0, to);
        }
        if art.artwork_position() != start {
            return Err("Client drag moved the skin".into());
        }
        return Ok(());
    }
    if !should_move || hit != SkinHitResult::Drag {
        return Err(format!("Unexpected drag hit at {grab:?}: {hit:?}"));
    }
    let hwnd = art.artwork_hwnd() as HWND;
    let from = (start.0 + grab.0, start.1 + grab.1);
    unsafe {
        SendMessageW(
            hwnd,
            WM_NCLBUTTONDOWN,
            HTCAPTION as usize,
            pack_lparam(from.0, from.1),
        );
        if GetCapture() != hwnd {
            return Err("Caption did not capture the mouse".into());
        }
    }
    let mut cursor = from;
    let local = |(x, y)| {
        let (left, top) = art.artwork_position();
        pack_lparam(x - left, y - top)
    };
    let result = [(delta.0 / 2, delta.1 / 2), delta]
        .into_iter()
        .try_for_each(|(dx, dy)| {
            cursor = (from.0 + dx, from.1 + dy);
            unsafe { SendMessageW(hwnd, WM_MOUSEMOVE, 1, local(cursor)) };
            let expected = (start.0 + dx, start.1 + dy);
            if art.artwork_position() != expected
                || art.viewport_position() != (expected.0 + vp.x, expected.1 + vp.y)
            {
                return Err(format!(
                    "Skin or viewport drifted during drag at {expected:?}"
                ));
            }
            on_motion()
        });
    unsafe {
        SendMessageW(hwnd, WM_LBUTTONUP, 0, local(cursor));
        if GetCapture() == hwnd {
            return Err("Caption did not release the mouse".into());
        }
    }
    result
}

struct Target {
    child: Child,
    file: std::path::PathBuf,
    window: isize,
}

impl Drop for Target {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Target {
    fn launch(art: &SkinWindow, out: &Path) -> Result<Self, String> {
        let (left, top) = art.artwork_position();
        let (w, h) = art.artwork_size();
        if out.exists() {
            std::fs::remove_file(out).map_err(|e| e.to_string())?;
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let child = Command::new(exe)
            .arg("--probe-m0-target-window")
            .args([left, top, w, h].map(|n| n.to_string()))
            .arg(out)
            .spawn()
            .map_err(|e| format!("spawn click target: {e}"))?;
        let mut target = Self {
            child,
            file: out.to_owned(),
            window: 0,
        };
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            if let Some(handle) = find_window_by_title("YukiNES_M0_ClickTarget") {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(handle as HWND, &mut pid) };
                if pid == target.child.id() && out.is_file() {
                    target.window = handle;
                    break;
                }
            }
            if Instant::now() >= deadline
                || target
                    .child
                    .try_wait()
                    .map_err(|e| e.to_string())?
                    .is_some()
            {
                return Err("No matching click target window".into());
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        // The helper must stay behind both parts of the skin.
        place_window_below(art.artwork_hwnd(), target.window);
        bring_to_front(art.artwork_hwnd(), false);
        Ok(target)
    }
    fn lines(&self) -> Result<Vec<String>, String> {
        Ok(std::fs::read_to_string(&self.file)
            .map_err(|e| e.to_string())?
            .lines()
            .filter(|s| !s.is_empty() && *s != "READY")
            .map(String::from)
            .collect())
    }
}

impl ClickTarget for Target {
    fn clicks(&self) -> Result<usize, String> {
        self.lines().map(|lines| lines.len())
    }
}

impl LayeredInspector for super::Inspector {
    fn create(
        &self,
        mode: Presentation,
        spec: SkinSpec,
        tx: Sender<UiEvent>,
    ) -> Result<SkinWindow, String> {
        let mode = match mode {
            Presentation::Combined => SkinHostMode::OptionASingleHwndDcompRgn,
            Presentation::Separate => SkinHostMode::OptionBDualHostLayered,
        };
        let skin = SkinWindow::create_for_mode(mode, spec, tx)?;
        super::check_key_window(skin.artwork_hwnd(), "Skin window")?;
        Ok(skin)
    }
    fn target(&self, art: &SkinWindow, out: &Path) -> Result<Box<dyn ClickTarget>, String> {
        Ok(Box::new(Target::launch(art, out)?))
    }
    fn click(&self, art: &SkinWindow, at: (i32, i32), right: bool) {
        let (x, y) = art.artwork_position();
        send_mouse_click_screen(x + at.0, y + at.1, right);
    }
    fn capture(&self, art: &SkinWindow, geom: &SkinGeometrySpec) -> Result<Pixels, String> {
        capture_skin_visual_rgba(art, geom)
    }
    fn popup(
        &self,
        art: &SkinWindow,
        at: (i32, i32),
        menu: &MenuSpec,
        pause: &PauseWakeHandle,
    ) -> Result<Pixels, String> {
        let (left, top) = art.artwork_position();
        let (x, y) = (left + at.0, top + at.1);
        let owner = art.artwork_hwnd();
        let helper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(180));
            let image = capture_screen_rect_rgba(x - 40, y - 20, 320, 260).or_else(|_| {
                let menu = find_window_by_class("#32768").ok_or("No active popup")?;
                capture_window_rgba(menu)
            });
            dismiss_active_menu(owner);
            image
        });
        let result = art.window().popup(at.0, at.1, menu, Some(pause));
        let pixels = helper.join().map_err(|_| "Popup capture failed")?;
        result?;
        pixels
    }
    fn stack(&self, art: &SkinWindow, topmost: bool) -> bool {
        let (x, y) = art.viewport_position();
        is_topmost(art.artwork_hwnd()) == topmost
            && is_topmost(art.render_surface_hwnd()) == topmost
            && window_from_point_screen(x, y) == art.render_surface_hwnd()
    }
    fn commit_position(&self, art: &SkinWindow, x: i32, y: i32) -> bool {
        let (w, h) = art.artwork_size();
        set_window_rect_screen(art.artwork_hwnd(), x, y, w, h)
    }
    fn bounds_match(&self, art: &SkinWindow, x: i32, y: i32) -> bool {
        let (w, h) = art.artwork_size();
        let vp = art.viewport_input_rect();
        window_rect_screen(art.artwork_hwnd()) == Some((x, y, w, h))
            && window_rect_screen(art.render_surface_hwnd())
                == Some((x + vp.x, y + vp.y, vp.w, vp.h))
    }
    fn click_through(
        &self,
        art: &SkinWindow,
        hole: (i32, i32),
        out: &Path,
    ) -> Result<String, String> {
        let target = Target::launch(art, out)?;
        std::thread::sleep(Duration::from_millis(200));
        let (left, top) = art.artwork_position();
        let (x, y) = (left + hole.0, top + hole.1);
        if window_from_point_screen(x, y) != target.window {
            return Err("Transparent hole does not expose the helper window".into());
        }
        self.click(art, hole, false);
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            if let Some(line) = target.lines()?.into_iter().next() {
                return Ok(line);
            }
            std::thread::sleep(Duration::from_millis(60));
        }
        Err("Cross-process click did not reach the target".into())
    }
}

/// Capture screen composited skin if interactive desktop permits BitBlt, otherwise composite
/// via PrintWindow(PW_RENDERFULLCONTENT) over a subtle checkerboard backdrop using skin PNG alpha.
fn capture_skin_visual_rgba(host: &SkinWindow, geom: &SkinGeometrySpec) -> Result<Pixels, String> {
    let (pos_x, pos_y) = host.artwork_position();
    let vp_opacity = host.viewport_opacity();
    let skin_opacity = host.skin_opacity();
    let (aw, ah) = host.artwork_size();
    if let Ok((cw, ch, buf)) = capture_screen_rect_rgba(pos_x, pos_y, aw, ah) {
        return Ok((cw, ch, buf));
    }
    let w = aw.max(1) as u32;
    let h = ah.max(1) as u32;
    let mut canvas = vec![0u8; (w as usize) * (h as usize) * 4];
    for y in 0..h {
        for x in 0..w {
            let light = ((x / 16) + (y / 16)) % 2 == 0;
            let v = if light { 215 } else { 180 };
            let i = ((y * w + x) * 4) as usize;
            canvas[i] = v;
            canvas[i + 1] = v;
            canvas[i + 2] = v;
            canvas[i + 3] = 255;
        }
    }

    if let Ok((sw, sh, art_buf)) = capture_window_rgba_raw_alpha(host.artwork_hwnd()) {
        let cw = sw.min(w);
        let ch = sh.min(h);
        let sx = geom.design_w as f64 / w as f64;
        let sy = geom.design_h as f64 / h as f64;
        for y in 0..ch {
            let gy = ((y as f64 * sy).floor() as i32).clamp(0, geom.design_h as i32 - 1) as usize;
            for x in 0..cw {
                let gx =
                    ((x as f64 * sx).floor() as i32).clamp(0, geom.design_w as i32 - 1) as usize;
                let src_a = geom.rgba[(gy * geom.design_w as usize + gx) * 4 + 3];
                if src_a == 0 {
                    continue;
                }
                let si = ((y * sw + x) * 4) as usize;
                let di = ((y * w + x) * 4) as usize;
                let pa = (src_a as f64 / 255.0) * skin_opacity.clamp(0.3, 1.0);
                for c in 0..3 {
                    let src_c = (art_buf[si + c] as f64) * skin_opacity.clamp(0.3, 1.0);
                    let v = src_c + (canvas[di + c] as f64) * (1.0 - pa);
                    canvas[di + c] = v.round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    if host.mode() == SkinHostMode::OptionBDualHostLayered && vp_opacity > 0.0 {
        let vr = host.viewport_rect_client();
        if let Ok((vw, vh, vp_buf)) = capture_window_rgba(host.render_surface_hwnd()) {
            let va = vp_opacity.clamp(0.0, 1.0);
            for y in 0..vh {
                let dy = vr.y + y as i32;
                if dy < 0 || dy >= h as i32 {
                    continue;
                }
                for x in 0..vw {
                    let dx = vr.x + x as i32;
                    if dx < 0 || dx >= w as i32 {
                        continue;
                    }
                    let si = ((y * vw + x) * 4) as usize;
                    let di = ((dy as u32 * w + dx as u32) * 4) as usize;
                    for c in 0..3 {
                        canvas[di + c] = ((vp_buf[si + c] as f64) * va
                            + (canvas[di + c] as f64) * (1.0 - va))
                            .round() as u8;
                    }
                }
            }
        }
    }
    Ok((w, h, canvas))
}
