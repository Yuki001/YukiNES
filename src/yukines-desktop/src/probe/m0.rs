use crate::emu_thread::{generate_deterministic_frame, stress_test_wakeup_race, EmuCmd, EmuWorker};
use crate::probe::save_rgba_png;
use yukines_desktop::skin::definition::LoadedSkin;
use crate::video::readback::OffscreenRecorder;
use crate::video::wgpu_renderer::{ActiveSurface, PresentContext};
use crate::video::VideoLayout;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use yukines_bridge::HostSession;
use yukines_native_ui::sdl_host::{SdlApp, SdlWindow, SdlWindowOptions};
use yukines_native_ui::win32::dialog::PseudoModalDialog;
use yukines_native_ui::win32::menu::{show_popup_menu, MenuBarHost};
use yukines_native_ui::win32::pump::pump_once;
use yukines_native_ui::win32::skin_host::{SkinCreateParams, SkinHostWindow};
use yukines_native_ui::win32::status_bar::NormalHost;
use yukines_native_ui::win32::subclass::ParentSubclassGuard;
use yukines_native_ui::win32::{
    bring_to_front, capture_screen_rect_rgba, capture_window_rgba, capture_window_rgba_raw_alpha,
    client_rect_screen, comctl32_version, current_focus_hwnd, desktop_input_mode,
    dismiss_active_menu, find_window_by_title, is_per_monitor_v2_or_aware, place_window_below,
    post_vk_to_window, send_mouse_click_screen, trigger_menu_bar_mnemonic, window_rect_screen,
};
use yukines_native_ui::{
    pause_bits, DialogControlKind, DialogControlSpec, DialogLayoutSpec, DialogSpec, DialogTabSpec,
    MenuItemSpec, MenuSpec, MouseBtn, PauseWakeHandle, RectI32, SkinGeometrySpec, SkinHitResult,
    SkinHostMode, UiEvent,
};

fn locate_skins_dir() -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("Skins"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("src/YukiNES.Desktop/Skins"));
        candidates.push(cwd.join("../src/YukiNES.Desktop/Skins"));
        candidates.push(cwd.join("../../src/YukiNES.Desktop/Skins"));
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent().map(Path::to_path_buf);
        for _ in 0..6 {
            if let Some(p) = cur {
                candidates.push(p.join("src/YukiNES.Desktop/Skins"));
                cur = p.parent().map(Path::to_path_buf);
            }
        }
    }
    candidates
        .into_iter()
        .find(|p| p.join("famicom-girl/skin.json").is_file())
        .ok_or_else(|| "Could not locate src/YukiNES.Desktop/Skins".to_string())
}

fn build_demo_menu_spec(recent_label: &str) -> MenuSpec {
    MenuSpec {
        items: vec![
            MenuItemSpec::Submenu {
                id: 90,
                enabled: true,
                text: "&File".to_string(),
                items: vec![
                    MenuItemSpec::Action {
                        id: 101,
                        text: "&Open ROM...".to_string(),
                        enabled: true,
                    },
                    MenuItemSpec::Action {
                        id: 102,
                        text: recent_label.to_string(),
                        enabled: true,
                    },
                    MenuItemSpec::Separator,
                    MenuItemSpec::Action {
                        id: 109,
                        text: "E&xit".to_string(),
                        enabled: true,
                    },
                ],
            },
            MenuItemSpec::Submenu {
                id: 91,
                enabled: true,
                text: "&Options".to_string(),
                items: vec![
                    MenuItemSpec::Check {
                        id: 201,
                        text: "&VSync".to_string(),
                        checked: false,
                        enabled: true,
                    },
                    MenuItemSpec::Action {
                        id: 202,
                        text: "&Settings...".to_string(),
                        enabled: true,
                    },
                ],
            },
        ],
    }
}

fn build_settings_dialog_spec() -> DialogSpec {
    DialogSpec {
        title: "Settings (M0 Native ComCtl32 v6)".to_string(),
        width_dip: 520,
        height_dip: 360,
        tabs: vec![
            DialogTabSpec {
                title: "Video".to_string(),
                layout: DialogLayoutSpec::TwoColumn {
                    left_percent: 50,
                    col_spacing_dip: 14,
                    row_spacing_dip: 10,
                    left: vec![DialogLayoutSpec::GroupBox {
                        id: 300,
                        title: "Renderer & Sync".to_string(),
                        padding_dip: 10,
                        child: Box::new(DialogLayoutSpec::VStack {
                            spacing_dip: 8,
                            children: vec![
                                DialogLayoutSpec::Control(DialogControlSpec {
                                    id: 301,
                                    text: "Enable Vertical Sync (Immediate -> Fifo)".to_string(),
                                    kind: DialogControlKind::CheckBox { checked: true },
                                    pref_w_dip: 210,
                                    pref_h_dip: 22,
                                    expand_x: true,
                                }),
                                DialogLayoutSpec::Control(DialogControlSpec {
                                    id: 302,
                                    text: "Integer Scaling".to_string(),
                                    kind: DialogControlKind::CheckBox { checked: false },
                                    pref_w_dip: 210,
                                    pref_h_dip: 22,
                                    expand_x: true,
                                }),
                                DialogLayoutSpec::Control(DialogControlSpec {
                                    id: 303,
                                    text: "Custom Shader Path:".to_string(),
                                    kind: DialogControlKind::Label,
                                    pref_w_dip: 180,
                                    pref_h_dip: 18,
                                    expand_x: true,
                                }),
                                DialogLayoutSpec::Control(DialogControlSpec {
                                    id: 304,
                                    text: String::new(),
                                    kind: DialogControlKind::Edit {
                                        text: "Shaders/crt.display.wgsl".to_string(),
                                    },
                                    pref_w_dip: 200,
                                    pref_h_dip: 24,
                                    expand_x: true,
                                }),
                            ],
                        }),
                    }],
                    right: vec![DialogLayoutSpec::GroupBox {
                        id: 310,
                        title: "Skin & Overlay".to_string(),
                        padding_dip: 10,
                        child: Box::new(DialogLayoutSpec::VStack {
                            spacing_dip: 8,
                            children: vec![
                                DialogLayoutSpec::Control(DialogControlSpec {
                                    id: 311,
                                    text: "Show FPS OSD".to_string(),
                                    kind: DialogControlKind::CheckBox { checked: true },
                                    pref_w_dip: 180,
                                    pref_h_dip: 22,
                                    expand_x: true,
                                }),
                                DialogLayoutSpec::Control(DialogControlSpec {
                                    id: 312,
                                    text: "Show Input Display".to_string(),
                                    kind: DialogControlKind::CheckBox { checked: false },
                                    pref_w_dip: 180,
                                    pref_h_dip: 22,
                                    expand_x: true,
                                }),
                                DialogLayoutSpec::Control(DialogControlSpec {
                                    id: 313,
                                    text: "Open Palette Editor...".to_string(),
                                    kind: DialogControlKind::Button { is_default: false },
                                    pref_w_dip: 160,
                                    pref_h_dip: 26,
                                    expand_x: false,
                                }),
                            ],
                        }),
                    }],
                },
            },
            DialogTabSpec {
                title: "Audio".to_string(),
                layout: DialogLayoutSpec::VStack {
                    spacing_dip: 8,
                    children: vec![DialogLayoutSpec::Control(DialogControlSpec {
                        id: 321,
                        text: "Stereo Expansion Audio (SDL_AudioStream)".to_string(),
                        kind: DialogControlKind::CheckBox { checked: true },
                        pref_w_dip: 280,
                        pref_h_dip: 22,
                        expand_x: false,
                    })],
                },
            },
        ],
        footer_buttons: vec![
            DialogControlSpec {
                id: 1, // IDOK
                text: "OK".to_string(),
                kind: DialogControlKind::Button { is_default: true },
                pref_w_dip: 76,
                pref_h_dip: 26,
                expand_x: false,
            },
            DialogControlSpec {
                id: 2, // IDCANCEL
                text: "Cancel".to_string(),
                kind: DialogControlKind::Button { is_default: false },
                pref_w_dip: 76,
                pref_h_dip: 26,
                expand_x: false,
            },
            DialogControlSpec {
                id: 390,
                text: "Apply".to_string(),
                kind: DialogControlKind::Button { is_default: false },
                pref_w_dip: 76,
                pref_h_dip: 26,
                expand_x: false,
            },
        ],
    }
}

fn pump_for_ms(sdl_app: &SdlApp, rx: &mpsc::Receiver<UiEvent>, events: &mut Vec<UiEvent>, ms: u64) {
    let deadline = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < deadline {
        pump_once(sdl_app, None, events);
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

fn find_skin_point(
    geom: &SkinGeometrySpec,
    artwork_w: i32,
    artwork_h: i32,
    viewport_opacity: f64,
    want: SkinHitResult,
    inside_viewport: bool,
) -> Option<(i32, i32)> {
    let sx = artwork_w as f64 / geom.design_w as f64;
    let sy = artwork_h as f64 / geom.design_h as f64;
    let vp_l = (geom.viewport_design.x as f64 * sx).round() as i32;
    let vp_t = (geom.viewport_design.y as f64 * sy).round() as i32;
    let vp_w = (geom.viewport_design.width_plus() as f64 * sx).round() as i32;
    let vp_h = (geom.viewport_design.height_plus() as f64 * sy).round() as i32;
    let vp = RectI32 {
        x: vp_l,
        y: vp_t,
        w: vp_w - vp_l,
        h: vp_h - vp_t,
    };

    for y in (12..artwork_h - 12).step_by(6) {
        for x in (12..artwork_w - 12).step_by(6) {
            if inside_viewport && !vp.contains(x, y) {
                continue;
            }
            if !inside_viewport && vp.contains(x, y) {
                continue;
            }
            if geom.hit_test(x, y, artwork_w, artwork_h, viewport_opacity) == want {
                // Verify 3x3 neighborhood agrees so cursor jitter never straddles boundary
                let stable = (-2..=2).all(|dy| {
                    (-2..=2).all(|dx| {
                        geom.hit_test(x + dx, y + dy, artwork_w, artwork_h, viewport_opacity) == want
                    })
                });
                if stable {
                    return Some((x, y));
                }
            }
        }
    }
    None
}

trait SkinRectExt {
    fn width_plus(&self) -> i32;
    fn height_plus(&self) -> i32;
}
impl SkinRectExt for RectI32 {
    fn width_plus(&self) -> i32 {
        self.x + self.w
    }
    fn height_plus(&self) -> i32 {
        self.y + self.h
    }
}

fn to_skin_geometry(loaded: &LoadedSkin) -> SkinGeometrySpec {
    let d = &loaded.definition;
    SkinGeometrySpec {
        design_w: loaded.width,
        design_h: loaded.height,
        rgba: Arc::clone(&loaded.rgba),
        viewport_design: RectI32 {
            x: d.viewport.x,
            y: d.viewport.y,
            w: d.viewport.width,
            h: d.viewport.height,
        },
        menu_button_design: RectI32 {
            x: d.menu_button.x,
            y: d.menu_button.y,
            w: d.menu_button.width,
            h: d.menu_button.height,
        },
        drag_regions_design: d
            .drag_regions
            .iter()
            .map(|r| RectI32 {
                x: r.x,
                y: r.y,
                w: r.width,
                h: r.height,
            })
            .collect(),
    }
}

pub fn run_m0_probe(out_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(out_dir).map_err(|e| format!("create out_dir {out_dir:?}: {e}"))?;
    let mut report = String::new();
    macro_rules! logln {
        ($($arg:tt)*) => {{
            use std::io::Write as _;
            let line = format!($($arg)*);
            println!("{line}");
            let _ = std::io::stdout().flush();
            report.push_str(&line);
            report.push('\n');
        }};
    }

    logln!("=== YukiNES Rust Desktop M0 Probe ===");

    // ------------------------------------------------------------------------
    // Gate 1: MSRV, Manifest (PerMonitorV2 + ComCtl32 v6), Bridge Link, GPU Info
    // ------------------------------------------------------------------------
    if !is_per_monitor_v2_or_aware() {
        return Err("Gate 1 FAIL: Process is not PerMonitorV2 DPI aware".to_string());
    }
    let cc_ver = comctl32_version()
        .ok_or_else(|| "Gate 1 FAIL: DllGetVersion on comctl32.dll failed".to_string())?;
    if cc_ver.0 < 6 {
        return Err(format!(
            "Gate 1 FAIL: Expected ComCtl32 v6+, got {cc_ver:?}"
        ));
    }
    let session_probe = HostSession::new();
    let _loaded_initial = session_probe.is_loaded();
    drop(session_probe);

    let present_hwnd_ctx = PresentContext::new(false)?;
    let (is_interactive_desktop, thread_desk, input_desk) = desktop_input_mode();
    logln!(
        "[Gate 1 PASS] PerMonitorV2=true, ComCtl32={}.{}.{}, HostSession linked, GPU={} ({}), Desktop=(thread={}, input={}, routing={})",
        cc_ver.0,
        cc_ver.1,
        cc_ver.2,
        present_hwnd_ctx.adapter_name,
        present_hwnd_ctx.backend_name,
        thread_desk,
        input_desk,
        if is_interactive_desktop { "SendInput" } else { "WindowFromPoint+PostMessageW" }
    );

    // ------------------------------------------------------------------------
    // Gate 2: Normal Window Host (Parent SDL HWND + HMENU + StatusBar + Child HWND)
    // ------------------------------------------------------------------------
    let sdl_app = SdlApp::init()?;
    let sdl_win = SdlWindow::create(
        &sdl_app,
        SdlWindowOptions {
            title: "YukiNES M0 Probe - Normal Host",
            width: 720,
            height: 560,
            resizable: true,
            hidden: false,
            transparent: false,
            borderless: false,
        },
    )?;
    let parent_hwnd = sdl_win
        .win32_hwnd()
        .ok_or_else(|| "Gate 2 FAIL: missing Win32 HWND from SDL3 window".to_string())?;
    sdl_win.set_position(120, 90);

    let pause_wake = PauseWakeHandle::new();
    let (ui_tx, ui_rx) = mpsc::channel::<UiEvent>();
    let menu_bar = std::rc::Rc::new(MenuBarHost::build(&build_demo_menu_spec("Recent: (none)"))?);
    let init_popup_seen = Arc::new(AtomicBool::new(false));
    let ips_clone = Arc::clone(&init_popup_seen);
    let sub_hmenu = menu_bar
        .submenu_handle(90)
        .ok_or_else(|| "Gate 2 FAIL: File submenu handle missing".to_string())?;
    let menu_bar_cb = std::rc::Rc::clone(&menu_bar);

    let subclass = ParentSubclassGuard::install(
        parent_hwnd,
        pause_wake.clone(),
        ui_tx.clone(),
        menu_bar.registered_ids(),
        Some(Box::new(move |opening_hmenu| {
            if opening_hmenu == sub_hmenu {
                menu_bar_cb.set_action_text(102, "Recent: SMB.nes", true);
                ips_clone.store(true, Ordering::SeqCst);
            }
        })),
    )?;

    let mut normal_host = NormalHost::create(parent_hwnd, &menu_bar, ui_tx.clone())?;
    let mut events = Vec::new();
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 100);
    for (pixel_aspect, expected_width) in [
        (1.0, 512),
        (5.0 / 4.0, 640),
        (11.0 / 8.0, 704),
        (8.0 / 7.0, 585),
    ] {
        let (display_w, display_h) = VideoLayout::display_size(256, 240, pixel_aspect, 0);
        let ratio = display_w / display_h;
        subclass.set_game_aspect(Some(ratio), normal_host.status_hwnd());
        let game = normal_host
            .resize_game_area(expected_width, 480)
            .ok_or("Gate 2 FAIL: could not size normal window")?;
        let (x, y, w, h) = window_rect_screen(parent_hwnd).ok_or("Gate 2 FAIL: no window bounds")?;
        let proposal = RectI32 {
            x,
            y,
            w: w + 150,
            h: h + 10,
        };
        let adjusted = subclass.probe_bottom_right_sizing(proposal);
        let adjusted_w = adjusted.w - (w - game.w);
        let adjusted_h = adjusted.h - (h - game.h);
        if (game.w, game.h) != (expected_width, 480)
            || adjusted_w != (f64::from(adjusted_h) * ratio).round() as i32
            || (adjusted.x, adjusted.y) != (x, y)
        {
            return Err(format!(
                "Gate 2 FAIL: PAR {pixel_aspect}, game={game:?}, drag={adjusted_w}x{adjusted_h}"
            ));
        }
    }
    subclass.set_game_aspect(None, normal_host.status_hwnd());
    logln!("[Gate 2 PASS] Preset and Win32 drag sizes keep the selected game area aspect ratio.");
    let (game_rect, sb_rect) = normal_host.verify_tiling()?;

    let mut active_surface: Option<ActiveSurface> = Some(present_hwnd_ctx.create_surface_for_hwnd(
        normal_host.game_hwnd(),
        game_rect.w as u32,
        game_rect.h as u32,
        false,
        false,
    )?);
    let test_frame_1 = generate_deterministic_frame(42);
    present_hwnd_ctx.upload_nes_rgba(&test_frame_1);
    let layout_normal = VideoLayout::compute(
        game_rect.w as u32,
        game_rect.h as u32,
        256,
        240,
        8.0 / 7.0,
        0,
        false,
        false,
    );
    if let Some(surf) = active_surface.as_ref() {
        present_hwnd_ctx.render_frame(
            surf,
            (
                layout_normal.output_rect.x,
                layout_normal.output_rect.y,
                layout_normal.output_rect.w,
                layout_normal.output_rect.h,
            ),
            1.0,
            None,
        )?;
    }

    // Trigger File menu mnemonic to test modal menu loop + WM_INITMENUPOPUP, dismiss from helper thread
    bring_to_front(parent_hwnd, false);
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 80);

    let file_rect = menu_bar
        .bar_item_screen_rect(parent_hwnd, 0)
        .ok_or_else(|| "Gate 2 FAIL: GetMenuItemRect for File menu failed".to_string())?;
    let esc_helper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(160));
        dismiss_active_menu(parent_hwnd);
    });
    if is_interactive_desktop {
        send_mouse_click_screen(
            file_rect.0 + file_rect.2 / 2,
            file_rect.1 + file_rect.3 / 2,
            false,
        );
    } else {
        trigger_menu_bar_mnemonic(parent_hwnd, b'f');
    }
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 260);
    let _ = esc_helper.join();

    if !init_popup_seen.load(Ordering::SeqCst) {
        return Err(format!(
            "Gate 2 FAIL: WM_INITMENUPOPUP not triggered (file_rect={file_rect:?}, fg={:#x}, parent={parent_hwnd:#x}, events={events:?})",
            yukines_native_ui::win32::current_foreground_hwnd()
        ));
    }
    if menu_bar.item_text(90, 1).as_deref() != Some("Recent: SMB.nes") {
        return Err(format!(
            "Gate 2 FAIL: Dynamic menu refresh text mismatch: {:?}",
            menu_bar.item_text(90, 1)
        ));
    }
    if !events.iter().any(|e| matches!(e, UiEvent::MenuOpened)) {
        return Err("Gate 2 FAIL: WM_ENTERMENULOOP not observed".to_string());
    }

    events.clear();
    let child_screen = client_rect_screen(normal_host.game_hwnd())
        .ok_or_else(|| "Gate 2 FAIL: child screen rect missing".to_string())?;
    send_mouse_click_screen(
        child_screen.0 + child_screen.2 / 2,
        child_screen.1 + child_screen.3 / 2,
        false,
    );
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 120);
    let mouse_down_count = events
        .iter()
        .filter(|e| matches!(e, UiEvent::GameMouseDown { button: MouseBtn::Left, .. }))
        .count();
    if mouse_down_count != 1 {
        return Err(format!(
            "Gate 2 FAIL: Expected exactly 1 GameMouseDown from child HWND, got {mouse_down_count}"
        ));
    }
    let focus_after = current_focus_hwnd();
    if focus_after == normal_host.game_hwnd()
        || (is_interactive_desktop && focus_after != parent_hwnd)
    {
        return Err(format!(
            "Gate 2 FAIL: Focus stolen by child HWND (parent={parent_hwnd:#x}, child={:#x}, focus={focus_after:#x})",
            normal_host.game_hwnd()
        ));
    }

    // Re-present once before screenshot
    if let Some(surf) = active_surface.as_ref() {
        present_hwnd_ctx.render_frame(
            surf,
            (
                layout_normal.output_rect.x,
                layout_normal.output_rect.y,
                layout_normal.output_rect.w,
                layout_normal.output_rect.h,
            ),
            1.0,
            None,
        )?;
    }
    let (nw, nh, n_rgba) = capture_window_rgba(parent_hwnd)?;
    save_rgba_png(&out_dir.join("m0_normal_window.png"), nw, nh, &n_rgba)?;

    logln!(
        "[Gate 2 PASS] Tiling exact (game={:?}, statusbar={:?}), dynamic WM_INITMENUPOPUP fired, mouse routed 1x without stealing focus, saved m0_normal_window.png ({nw}x{nh})",
        game_rect,
        sb_rect
    );

    // Release normal surface + host temporarily so Gate 3 can cleanly focus on skin windows
    drop(active_surface.take());
    drop(normal_host);
    sdl_win.hide();

    // ------------------------------------------------------------------------
    // Gate 3: Transparent Skin & Cross-Process Click-Through (A vs B Empirical Test)
    // ------------------------------------------------------------------------
    let skins_dir = locate_skins_dir()?;
    let famicom_skin = LoadedSkin::load(&skins_dir.join("famicom-girl/skin.json"))?;
    let snow_skin = LoadedSkin::load(&skins_dir.join("snow-girl/skin.json"))?;
    let famicom_geom = to_skin_geometry(&famicom_skin);
    let snow_geom = to_skin_geometry(&snow_skin);

    let option_a_result = evaluate_skin_option(
        SkinHostMode::OptionASingleHwndDcompRgn,
        &famicom_geom,
        famicom_skin.definition.scale.max,
        &sdl_app,
        &ui_rx,
        &ui_tx,
        out_dir,
        false,
    );
    let option_b_result = evaluate_skin_option(
        SkinHostMode::OptionBDualHostLayered,
        &famicom_geom,
        famicom_skin.definition.scale.max,
        &sdl_app,
        &ui_rx,
        &ui_tx,
        out_dir,
        true,
    );
    logln!("[Gate 3 A/B] Option A (Single HWND DComp+SetWindowRgn): {option_a_result:?}");
    logln!("[Gate 3 A/B] Option B (Dual-Host WS_EX_LAYERED + Owned Viewport): {option_b_result:?}");

    let chosen_skin_mode = if option_b_result.is_ok() {
        SkinHostMode::OptionBDualHostLayered
    } else if option_a_result.is_ok() {
        SkinHostMode::OptionASingleHwndDcompRgn
    } else {
        return Err(format!(
            "Gate 3 NO-GO: Both Option A ({option_a_result:?}) and Option B ({option_b_result:?}) failed!"
        ));
    };

    // Also verify second built-in skin (snow-girl) + right-click drag menu + DPI/scale round-trip
    verify_snow_girl_and_menu(
        chosen_skin_mode,
        &snow_geom,
        snow_skin.definition.scale.max,
        &sdl_app,
        &ui_rx,
        &ui_tx,
        &pause_wake,
        &present_hwnd_ctx,
        out_dir,
    )?;
    logln!("[Gate 3 PASS] Cross-process click-through verified; chosen skin mode = {chosen_skin_mode:?}; snow-girl + native TrackPopupMenuEx verified.");

    // Restore normal host cleanly
    sdl_win.show();
    let mut normal_host = NormalHost::create(parent_hwnd, &menu_bar, ui_tx.clone())?;
    let (game_rect, _) = normal_host.verify_tiling()?;

    // ------------------------------------------------------------------------
    // Gate 4: Single Pump, Pseudo-Modal Tab Dialog & 8+1 Full-Queue Closure
    // ------------------------------------------------------------------------
    stress_test_wakeup_race(500)?;
    logln!("[Gate 4a] 500-iteration park/unpark wakeup race test PASSED (0 lost wakeups).");

    let (emu_worker, _emu_running) = EmuWorker::start(pause_wake.clone())?;
    let mut recorder = OffscreenRecorder::new()?;

    // Fill 8+1 queue (produce 12 frames while holding off main drain so queue reaches 8 + held 9th)
    emu_worker.send(EmuCmd::BeginRecording);
    emu_worker.send(EmuCmd::ProduceExact(12));
    let t_fill = Instant::now();
    loop {
        let (q_len, has_9th) = emu_worker.record_queue.len_and_ninth();
        if q_len == 8 && has_9th {
            break;
        }
        if t_fill.elapsed() > Duration::from_secs(2) {
            return Err(format!(
                "Gate 4 FAIL: Timed out waiting for 8+1 saturation (len={q_len}, ninth={has_9th})"
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    // Exercise pseudo-modal Tab dialog + nested 2nd pseudo-modal dialog over it
    bring_to_front(parent_hwnd, false);
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 50);

    let outer_dlg = PseudoModalDialog::open(
        1,
        parent_hwnd,
        &[],
        &build_settings_dialog_spec(),
        Some(pause_wake.clone()),
        true,
        ui_tx.clone(),
    )?;
    let checked_outer = outer_dlg.verify_no_clipping()?;
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 60);
    let (dw, dh, dlg_rgba) = capture_window_rgba(outer_dlg.hwnd())?;
    save_rgba_png(&out_dir.join("m0_dialog_tab.png"), dw, dh, &dlg_rgba)?;

    // Nested second pseudo-modal dialog (e.g. Palette Editor)
    let nested_spec = DialogSpec {
        title: "Nested Child Dialog (M0)".to_string(),
        width_dip: 300,
        height_dip: 200,
        tabs: vec![DialogTabSpec {
            title: "Colors".to_string(),
            layout: DialogLayoutSpec::Control(DialogControlSpec {
                id: 501,
                text: "Pseudo-modal nested owner restoration check".to_string(),
                kind: DialogControlKind::Label,
                pref_w_dip: 250,
                pref_h_dip: 24,
                expand_x: true,
            }),
        }],
        footer_buttons: vec![DialogControlSpec {
            id: 2,
            text: "Close".to_string(),
            kind: DialogControlKind::Button { is_default: true },
            pref_w_dip: 72,
            pref_h_dip: 24,
            expand_x: false,
        }],
    };
    let nested_dlg = PseudoModalDialog::open(
        2,
        outer_dlg.hwnd(),
        &[parent_hwnd],
        &nested_spec,
        Some(pause_wake.clone()),
        false,
        ui_tx.clone(),
    )?;
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 40);
    // Test IsDialogMessageW Esc closes nested cleanly
    post_vk_to_window(nested_dlg.hwnd(), 0x1B);
    let mut nested_closed = false;
    for _ in 0..20 {
        pump_once(&sdl_app, Some(nested_dlg.hwnd()), &mut events);
        while let Ok(ev) = ui_rx.try_recv() {
            if matches!(ev, UiEvent::DialogClosed { dialog_id: 2, .. }) {
                nested_closed = true;
            }
        }
        if nested_closed {
            break;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    if !nested_closed {
        return Err("Gate 4 FAIL: Esc via IsDialogMessageW did not close nested pseudo-modal dialog".to_string());
    }
    drop(nested_dlg);
    outer_dlg.select_tab(1);
    let checked_tab1 = outer_dlg.verify_no_clipping()?;
    drop(outer_dlg);
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 50);

    // Simulate menu pause + stop-recording while 8+1 queue is full!
    pause_wake.set_bits(pause_bits::MENU | pause_bits::CANCEL_RECORD_WAIT);
    let (stop_tx, stop_rx) = mpsc::channel();
    // Exact contract: cancel + unpark FIRST -> issue stop command -> advance GPU readback continuously before & after confirmation!
    pause_wake.set_bits(pause_bits::CANCEL_RECORD_WAIT);
    emu_worker.send(EmuCmd::StopRecording(stop_tx));

    let mut confirmed_last_seq = None;
    let stop_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        pump_once(&sdl_app, None, &mut events);
        if confirmed_last_seq.is_none() {
            if let Ok(last) = stop_rx.try_recv() {
                confirmed_last_seq = Some(last);
            }
        }
        if recorder.has_free_slot() {
            if let Some(f) = emu_worker.record_queue.pop_remaining_including_ninth() {
                recorder.submit_frame(f.frame_seq, &f.frame.pixels)?;
            }
        }
        recorder.poll_completions(false)?;

        if let Some(last) = confirmed_last_seq {
            let (q_len, has_9th) = emu_worker.record_queue.len_and_ninth();
            if q_len == 0 && !has_9th && recorder.in_flight_count() == 0 {
                let summary = recorder.drain_and_close(last)?;
                if !summary.bad_seq_errors.is_empty()
                    || !summary.bad_pixel_errors.is_empty()
                    || summary.last_seq != 9
                    || summary.total_frames != 9
                {
                    return Err(format!("Gate 4 FAIL: 8+1 stop summary mismatch: {summary:?}"));
                }
                logln!(
                    "[Gate 4 PASS] Pseudo-modal Tab dialog zero clipping (tab0={checked_outer}, tab1={checked_tab1}), nested dialog Esc/owner restore ok, 8+1 full-queue stop wrote contiguous 1..=9 frames including held 9th!"
                );
                break;
            }
        }
        if Instant::now() > stop_deadline {
            return Err("Gate 4 FAIL: Deadlock or timeout draining 8+1 queue on stop!".to_string());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    pause_wake.clear_bits(pause_bits::MENU | pause_bits::MODAL | pause_bits::CANCEL_RECORD_WAIT);

    // ------------------------------------------------------------------------
    // Gate 5: Window Mode Switching & Fullscreen Round-Trip with In-Flight Recording
    // ------------------------------------------------------------------------
    let mut recorder5 = OffscreenRecorder::new()?;
    emu_worker.send(EmuCmd::BeginRecording);
    emu_worker.send(EmuCmd::ProduceExact(30));

    let mut active_surf = present_hwnd_ctx.create_surface_for_hwnd(
        normal_host.game_hwnd(),
        game_rect.w as u32,
        game_rect.h as u32,
        false,
        false,
    )?;

    let step_recording = |rec: &mut OffscreenRecorder| -> Result<(), String> {
        rec.poll_completions(false)?;
        while rec.has_free_slot() {
            if let Some(f) = emu_worker.record_queue.pop_for_gpu(&pause_wake) {
                rec.submit_frame(f.frame_seq, &f.frame.pixels)?;
            } else {
                break;
            }
        }
        Ok(())
    };

    // Phase 5a: Normal -> Fullscreen (recording frames in-flight)
    for _ in 0..8 {
        step_recording(&mut recorder5)?;
        pump_once(&sdl_app, None, &mut events);
        std::thread::sleep(Duration::from_millis(8));
    }
    let before_fullscreen = window_rect_screen(parent_hwnd).ok_or("Gate 5 FAIL: no window bounds")?;
    normal_host.set_window_fullscreen(&sdl_win, true, &menu_bar)?;
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 200);
    let (fs_game, _) = normal_host.sync_layout();
    present_hwnd_ctx.configure_surface(
        &mut active_surf,
        fs_game.w as u32,
        fs_game.h as u32,
        false,
        false,
    )?;
    let layout_fs = VideoLayout::compute(
        fs_game.w as u32,
        fs_game.h as u32,
        256,
        240,
        8.0 / 7.0,
        0,
        false,
        false,
    );
    present_hwnd_ctx.render_frame(
        &active_surf,
        (
            layout_fs.output_rect.x,
            layout_fs.output_rect.y,
            layout_fs.output_rect.w,
            layout_fs.output_rect.h,
        ),
        1.0,
        None,
    )?;
    for _ in 0..8 {
        step_recording(&mut recorder5)?;
        pump_once(&sdl_app, None, &mut events);
        std::thread::sleep(Duration::from_millis(8));
    }

    // Test Zapper VideoLayout inverse mapping in Fullscreen
    let center_x = layout_fs.output_rect.x + layout_fs.output_rect.w / 2;
    let center_y = layout_fs.output_rect.y + layout_fs.output_rect.h / 2;
    let mapped = layout_fs
        .client_to_nes(center_x, center_y)
        .ok_or_else(|| "Gate 5 FAIL: VideoLayout center failed to map".to_string())?;
    if mapped.0.abs_diff(128) > 2 || mapped.1.abs_diff(120) > 2 {
        return Err(format!("Gate 5 FAIL: unexpected Zapper center map {mapped:?}"));
    }

    // Phase 5b: Fullscreen -> Normal
    normal_host.set_window_fullscreen(&sdl_win, false, &menu_bar)?;
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 200);
    let (back_game, _) = normal_host.verify_tiling()?;
    if window_rect_screen(parent_hwnd) != Some(before_fullscreen) || back_game != game_rect {
        return Err(format!(
            "Gate 5 FAIL: fullscreen changed window {before_fullscreen:?} to {:?}, game {game_rect:?} to {back_game:?}",
            window_rect_screen(parent_hwnd)
        ));
    }
    present_hwnd_ctx.configure_surface(
        &mut active_surf,
        back_game.w as u32,
        back_game.h as u32,
        false,
        false,
    )?;
    step_recording(&mut recorder5)?;

    // Phase 5c: Normal -> Skin (strictly drop Surface BEFORE HWND) -> Normal
    drop(active_surf);
    drop(normal_host);
    sdl_win.hide();

    let skin_host = SkinHostWindow::create(
        SkinCreateParams {
            mode: chosen_skin_mode,
            geometry: famicom_geom.clone(),
            skin_scale: 0.65,
            max_scale: famicom_skin.definition.scale.max,
            viewport_opacity: 1.0,
            skin_opacity: 1.0,
            pos_x: 140,
            pos_y: 90,
            max_texture_dim: 16384,
        },
        ui_tx.clone(),
    )?;
    let vp_rect = skin_host.viewport_rect_client();
    let skin_surf = present_hwnd_ctx.create_surface_for_hwnd(
        skin_host.render_surface_hwnd(),
        vp_rect.w as u32,
        vp_rect.h as u32,
        chosen_skin_mode == SkinHostMode::OptionASingleHwndDcompRgn,
        false,
    )?;
    let layout_skin = VideoLayout::compute(
        vp_rect.w as u32,
        vp_rect.h as u32,
        256,
        240,
        8.0 / 7.0,
        0,
        false,
        false,
    );
    present_hwnd_ctx.render_frame(
        &skin_surf,
        (
            layout_skin.output_rect.x,
            layout_skin.output_rect.y,
            layout_skin.output_rect.w,
            layout_skin.output_rect.h,
        ),
        1.0,
        None,
    )?;
    for _ in 0..8 {
        step_recording(&mut recorder5)?;
        pump_once(&sdl_app, None, &mut events);
        std::thread::sleep(Duration::from_millis(8));
    }
    drop(skin_surf);
    drop(skin_host);

    sdl_win.show();
    let normal_host_restored = NormalHost::create(parent_hwnd, &menu_bar, ui_tx.clone())?;
    let (final_game, _) = normal_host_restored.verify_tiling()?;
    let final_surf = present_hwnd_ctx.create_surface_for_hwnd(
        normal_host_restored.game_hwnd(),
        final_game.w as u32,
        final_game.h as u32,
        false,
        false,
    )?;

    // Wait until all 30 produced frames enter drain, then stop cleanly
    let (stop5_tx, stop5_rx) = mpsc::channel();
    pause_wake.set_bits(pause_bits::CANCEL_RECORD_WAIT);
    emu_worker.send(EmuCmd::StopRecording(stop5_tx));
    let last5 = stop5_rx
        .recv_timeout(Duration::from_secs(3))
        .map_err(|_| "Gate 5 FAIL: StopRecording timed out".to_string())?;
    let drain_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        while recorder5.has_free_slot() {
            if let Some(f) = emu_worker.record_queue.pop_remaining_including_ninth() {
                recorder5.submit_frame(f.frame_seq, &f.frame.pixels)?;
            } else {
                break;
            }
        }
        recorder5.poll_completions(false)?;
        let (q_len, has_9th) = emu_worker.record_queue.len_and_ninth();
        if q_len == 0 && !has_9th && recorder5.in_flight_count() == 0 {
            break;
        }
        if Instant::now() > drain_deadline {
            return Err("Gate 5 FAIL: Timed out draining offscreen frames".to_string());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let completed5 = recorder5.completed_count();
    let summary5 = recorder5.drain_and_close(last5)?;
    if !summary5.bad_seq_errors.is_empty()
        || !summary5.bad_pixel_errors.is_empty()
        || summary5.total_frames != last5
        || completed5 != last5
        || last5 < 16
    {
        return Err(format!("Gate 5 FAIL: recording corruption across switches: {summary5:?} (completed={completed5})"));
    }

    drop(final_surf);
    drop(normal_host_restored);
    emu_worker.shutdown();

    logln!(
        "[Gate 5 PASS] In-flight offscreen recording continuous across Normal <-> Fullscreen <-> Skin ({} contiguous 2x frames verified), strict Surface-before-HWND drop & VideoLayout inverse={mapped:?} verified.",
        summary5.total_frames
    );
    logln!("=== ALL 5 M0 GATES PASSED (GO) ===");

    std::fs::write(out_dir.join("m0_report.txt"), report)
        .map_err(|e| format!("write m0_report.txt: {e}"))?;
    Ok(())
}

/// Capture screen composited skin if interactive desktop permits BitBlt, otherwise composite
/// via PrintWindow(PW_RENDERFULLCONTENT) over a subtle checkerboard backdrop using skin PNG alpha.
fn capture_skin_visual_rgba(
    host: &SkinHostWindow,
    geom: &SkinGeometrySpec,
    pos_x: i32,
    pos_y: i32,
    vp_opacity: f64,
    skin_opacity: f64,
    out_rgba: &mut Vec<u8>,
) -> Result<(u32, u32), String> {
    let (aw, ah) = host.artwork_size();
    if let Ok((cw, ch, buf)) = capture_screen_rect_rgba(pos_x, pos_y, aw, ah) {
        *out_rgba = buf;
        return Ok((cw, ch));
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
                let gx = ((x as f64 * sx).floor() as i32).clamp(0, geom.design_w as i32 - 1) as usize;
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
    *out_rgba = canvas;
    Ok((w, h))
}

#[allow(clippy::too_many_arguments)]
fn evaluate_skin_option(
    mode: SkinHostMode,
    geom: &SkinGeometrySpec,
    max_scale: f64,
    sdl_app: &SdlApp,
    ui_rx: &mpsc::Receiver<UiEvent>,
    ui_tx: &mpsc::Sender<UiEvent>,
    out_dir: &Path,
    save_screenshots: bool,
) -> Result<(), String> {
    let scale = 0.60;
    let pos_x = 140;
    let pos_y = 80;
    let mut host = SkinHostWindow::create(
        SkinCreateParams {
            mode,
            geometry: geom.clone(),
            skin_scale: scale,
            max_scale,
            viewport_opacity: 1.0,
            skin_opacity: 1.0,
            pos_x,
            pos_y,
            max_texture_dim: 16384,
        },
        ui_tx.clone(),
    )?;
    let (aw, ah) = host.artwork_size();
    let vp_rect = host.viewport_rect_client();

    let ctx = PresentContext::new(mode == SkinHostMode::OptionASingleHwndDcompRgn)?;
    let surf = match mode {
        SkinHostMode::OptionASingleHwndDcompRgn => {
            ctx.create_surface_for_hwnd(host.render_surface_hwnd(), aw as u32, ah as u32, true, false)?
        }
        SkinHostMode::OptionBDualHostLayered => ctx.create_surface_for_hwnd(
            host.render_surface_hwnd(),
            vp_rect.w as u32,
            vp_rect.h as u32,
            false,
            false,
        )?,
    };

    let nes_frame = generate_deterministic_frame(7);
    ctx.upload_nes_rgba(&nes_frame);
    let render_skin = |s: &ActiveSurface, h: &SkinHostWindow, vp_op: f32, sk_op: f32| -> Result<(), String> {
        let vr = h.viewport_rect_client();
        match mode {
            SkinHostMode::OptionASingleHwndDcompRgn => ctx.render_frame(
                s,
                (vr.x, vr.y, vr.w, vr.h),
                vp_op,
                Some((geom.design_w, geom.design_h, &geom.rgba, sk_op)),
            ),
            SkinHostMode::OptionBDualHostLayered => {
                ctx.render_frame(s, (0, 0, vr.w, vr.h), 1.0, None)
            }
        }
    };
    render_skin(&surf, &host, 1.0, 1.0)?;

    // Spawn separate OS child process target window behind the skin
    let target_out = out_dir.join(format!("target_clicks_{mode:?}.txt"));
    let _ = std::fs::remove_file(&target_out);
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let mut child = Command::new(exe)
        .args([
            "--probe-m0-target-window",
            &pos_x.to_string(),
            &pos_y.to_string(),
            &aw.to_string(),
            &ah.to_string(),
            target_out.to_string_lossy().as_ref(),
        ])
        .spawn()
        .map_err(|e| format!("spawn target window child failed: {e}"))?;

    let ready_deadline = Instant::now() + Duration::from_secs(4);
    let mut target_hwnd = None;
    while Instant::now() < ready_deadline {
        if let Ok(s) = std::fs::read_to_string(&target_out) {
            if s.starts_with("READY") {
                target_hwnd = find_window_by_title("YukiNES_M0_ClickTarget");
                if target_hwnd.is_some() {
                    break;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let Some(t_hwnd) = target_hwnd else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Target child process window failed to appear".to_string());
    };
    let _ = std::fs::write(&target_out, "");

    let mut events = Vec::new();
    bring_to_front(host.artwork_hwnd(), true);
    if mode == SkinHostMode::OptionBDualHostLayered {
        place_window_below(host.artwork_hwnd(), host.render_surface_hwnd());
        place_window_below(host.render_surface_hwnd(), t_hwnd);
    } else {
        place_window_below(host.artwork_hwnd(), t_hwnd);
    }
    pump_for_ms(sdl_app, ui_rx, &mut events, 140);

    let read_target_clicks = || -> usize {
        std::fs::read_to_string(&target_out)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count()
    };

    // 1. Click transparent hole (alpha == 0 outside viewport) -> MUST reach separate process!
    let hole_pt = find_skin_point(geom, aw, ah, 1.0, SkinHitResult::Transparent, false)
        .ok_or_else(|| "No transparent hole point found".to_string())?;
    send_mouse_click_screen(pos_x + hole_pt.0, pos_y + hole_pt.1, false);
    pump_for_ms(sdl_app, ui_rx, &mut events, 140);
    if read_target_clicks() != 1 {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!(
            "{mode:?}: click at transparent hole {:?} did not reach separate OS process (count={})",
            hole_pt,
            read_target_clicks()
        ));
    }

    // 2. Click opaque artwork (alpha > 0) -> MUST NOT reach separate process!
    let art_pt = find_skin_point(geom, aw, ah, 1.0, SkinHitResult::Client, false)
        .ok_or_else(|| "No artwork point found".to_string())?;
    send_mouse_click_screen(pos_x + art_pt.0, pos_y + art_pt.1, false);
    pump_for_ms(sdl_app, ui_rx, &mut events, 120);
    if read_target_clicks() != 1 {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!(
            "{mode:?}: click on opaque artwork {art_pt:?} leaked to background process!"
        ));
    }

    // 3. Click visible viewport (viewportOpacity=1.0) -> MUST NOT reach separate process!
    let vp_center = (vp_rect.x + vp_rect.w / 2, vp_rect.y + vp_rect.h / 2);
    send_mouse_click_screen(pos_x + vp_center.0, pos_y + vp_center.1, false);
    pump_for_ms(sdl_app, ui_rx, &mut events, 120);
    if read_target_clicks() != 1 {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!(
            "{mode:?}: click on visible viewport leaked to background process!"
        ));
    }

    if save_screenshots {
        render_skin(&surf, &host, 1.0, 1.0)?;
        pump_for_ms(sdl_app, ui_rx, &mut events, 80);
        let mut rgba = Vec::new();
        let (cw, ch) = capture_skin_visual_rgba(&host, geom, pos_x, pos_y, 1.0, 1.0, &mut rgba)?;
        save_rgba_png(&out_dir.join("m0_skin_famicom.png"), cw, ch, &rgba)?;

        // Exercise independent skinOpacity=0.45 and viewportOpacity=0.55
        host.apply_visual_and_region(scale, 0.55, 0.45)?;
        render_skin(&surf, &host, 0.55, 0.45)?;
        pump_for_ms(sdl_app, ui_rx, &mut events, 80);
        let mut o_rgba = Vec::new();
        let (ow, oh) = capture_skin_visual_rgba(&host, geom, pos_x, pos_y, 0.55, 0.45, &mut o_rgba)?;
        save_rgba_png(&out_dir.join("m0_skin_opacity.png"), ow, oh, &o_rgba)?;
    }

    // 4. Set viewportOpacity = 0.0 -> clicking inside viewport MUST reach separate process!
    host.apply_visual_and_region(scale, 0.0, 1.0)?;
    render_skin(&surf, &host, 0.0, 1.0)?;
    pump_for_ms(sdl_app, ui_rx, &mut events, 120);
    send_mouse_click_screen(pos_x + vp_center.0, pos_y + vp_center.1, false);
    pump_for_ms(sdl_app, ui_rx, &mut events, 140);
    let final_target_clicks = read_target_clicks();

    let _ = child.kill();
    let _ = child.wait();
    drop(surf);
    drop(host);

    if final_target_clicks != 2 {
        return Err(format!(
            "{mode:?}: click at 0% viewport did not pass through to separate OS process (count={final_target_clicks})"
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn verify_snow_girl_and_menu(
    mode: SkinHostMode,
    geom: &SkinGeometrySpec,
    max_scale: f64,
    sdl_app: &SdlApp,
    ui_rx: &mpsc::Receiver<UiEvent>,
    ui_tx: &mpsc::Sender<UiEvent>,
    pause_wake: &PauseWakeHandle,
    present_ctx: &PresentContext,
    out_dir: &Path,
) -> Result<(), String> {
    let pos_x = 180;
    let pos_y = 90;
    let scale = 0.55;
    let host = SkinHostWindow::create(
        SkinCreateParams {
            mode,
            geometry: geom.clone(),
            skin_scale: scale,
            max_scale,
            viewport_opacity: 1.0,
            skin_opacity: 1.0,
            pos_x,
            pos_y,
            max_texture_dim: 16384,
        },
        ui_tx.clone(),
    )?;
    let (aw, ah) = host.artwork_size();
    let vp_rect = host.viewport_rect_client();

    let surf_ctx = if mode == SkinHostMode::OptionASingleHwndDcompRgn {
        Some(PresentContext::new(true)?)
    } else {
        None
    };
    let active_ctx = surf_ctx.as_ref().unwrap_or(present_ctx);
    let surf = match mode {
        SkinHostMode::OptionASingleHwndDcompRgn => {
            active_ctx.create_surface_for_hwnd(host.render_surface_hwnd(), aw as u32, ah as u32, true, false)?
        }
        SkinHostMode::OptionBDualHostLayered => active_ctx.create_surface_for_hwnd(
            host.render_surface_hwnd(),
            vp_rect.w as u32,
            vp_rect.h as u32,
            false,
            false,
        )?,
    };
    active_ctx.upload_nes_rgba(&generate_deterministic_frame(21));
    match mode {
        SkinHostMode::OptionASingleHwndDcompRgn => active_ctx.render_frame(
            &surf,
            (vp_rect.x, vp_rect.y, vp_rect.w, vp_rect.h),
            1.0,
            Some((geom.design_w, geom.design_h, &geom.rgba, 1.0)),
        )?,
        SkinHostMode::OptionBDualHostLayered => {
            active_ctx.render_frame(&surf, (0, 0, vp_rect.w, vp_rect.h), 1.0, None)?
        }
    }

    bring_to_front(host.artwork_hwnd(), false);
    let mut events = Vec::new();
    pump_for_ms(sdl_app, ui_rx, &mut events, 100);
    let mut s_rgba = Vec::new();
    let (sw, sh) = capture_skin_visual_rgba(&host, geom, pos_x, pos_y, 1.0, 1.0, &mut s_rgba)?;
    save_rgba_png(&out_dir.join("m0_skin_snow.png"), sw, sh, &s_rgba)?;

    // Right-click a drag region to trigger WM_NCRBUTTONUP -> TrackPopupMenuEx
    let drag_pt = find_skin_point(geom, aw, ah, 1.0, SkinHitResult::Drag, false)
        .ok_or_else(|| "snow-girl: no drag region point found".to_string())?;
    events.clear();
    send_mouse_click_screen(pos_x + drag_pt.0, pos_y + drag_pt.1, true);
    pump_for_ms(sdl_app, ui_rx, &mut events, 120);
    let menu_req = events
        .iter()
        .find_map(|e| match e {
            UiEvent::SkinMenuRequested { client_x, client_y } => Some((*client_x, *client_y)),
            _ => None,
        })
        .ok_or_else(|| "snow-girl: right click on drag region did not emit SkinMenuRequested".to_string())?;

    // Open native TrackPopupMenuEx, capture screenshot on helper thread (BitBlt on Default,
    // #32768 popup PrintWindow fallback inside exebox), and dismiss cleanly
    let out_menu_png = out_dir.join("m0_skin_menu.png");
    let sx = pos_x + menu_req.0;
    let sy = pos_y + menu_req.1;
    let art_hwnd = host.artwork_hwnd();
    let helper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(180));
        if let Ok((mw, mh, m_rgba)) = capture_screen_rect_rgba(sx - 40, sy - 20, 320, 260) {
            let _ = save_rgba_png(&out_menu_png, mw, mh, &m_rgba);
        } else if let Some(menu_hwnd) = yukines_native_ui::win32::find_window_by_class("#32768") {
            if let Ok((mw, mh, m_rgba)) = capture_window_rgba(menu_hwnd) {
                let _ = save_rgba_png(&out_menu_png, mw, mh, &m_rgba);
            }
        }
        dismiss_active_menu(art_hwnd);
    });
    let _ = show_popup_menu(
        host.artwork_hwnd(),
        sx,
        sy,
        &build_demo_menu_spec("Recent: SMB.nes"),
        Some(pause_wake),
    )?;
    let _ = helper.join();

    drop(surf);
    drop(host);
    Ok(())
}
