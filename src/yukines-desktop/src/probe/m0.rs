use super::{
    host::{decode_png, frame, require, Host},
    skin::{find_skin_point, geometry},
};
use crate::desktop_view::DesktopView;
use crate::emu_thread::{generate_deterministic_frame, stress_test_wakeup_race, EmuCmd, EmuWorker};
use crate::probe::save_rgba_png;
use crate::video::readback::OffscreenRecorder;
use crate::video::wgpu_renderer::{ActiveSurface, PresentContext};
use crate::video::VideoLayout;
use std::time::{Duration, Instant};
use std::{cell::Cell, path::Path, rc::Rc, sync::mpsc};
use yukines_bridge::HostSession;
use yukines_desktop::probe_report::Cases;
use yukines_desktop::skin::definition::LoadedSkin;
use yukines_native_ui::{
    host::{pump_once, Dialog, GameWindow, WindowEvents},
    probe::{self, Image, LayeredInspector, Presentation},
    sdl_audio::AudioSubsystem,
    sdl_host::SdlApp,
    skin::{SkinSpec, SkinWindow},
};
use yukines_native_ui::{
    pause_bits, DialogControlKind, DialogControlSpec, DialogLayoutSpec, DialogSpec, DialogTabSpec,
    MenuItemSpec, MenuSpec, MouseBtn, PauseWakeHandle, RectI32, SkinGeometrySpec, SkinHitResult,
    UiEvent,
};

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
        title: "Settings (M0)".to_string(),
        width_dip: 520,
        height_dip: 0,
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
                                    text: "Enable Vertical Sync".to_string(),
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
                        text: "Stereo Expansion Audio".to_string(),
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
                id: 1,
                text: "OK".to_string(),
                kind: DialogControlKind::Button { is_default: true },
                pref_w_dip: 76,
                pref_h_dip: 26,
                expand_x: false,
            },
            DialogControlSpec {
                id: 2,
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

pub fn run_m0_probe(out_dir: &Path, cases: &mut Cases) -> Result<(), String> {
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
    // Gate 1: native runtime, bridge link and GPU.
    let mut host = Host::new(out_dir, false)?;
    let runtime = probe::environment()?;
    verify_live(&mut host, out_dir, cases)?;
    cases.pass(
        "m0.live",
        "SDL input, audio, GPU readback, status row and fullscreen",
    );
    let session_probe = HostSession::new();
    let _loaded_initial = session_probe.is_loaded();
    drop(session_probe);

    let ctx = PresentContext::new(false)?;
    logln!(
        "[Gate 1 PASS] {runtime}, HostSession linked, GPU={} ({})",
        ctx.adapter_name,
        ctx.backend_name
    );
    let Host {
        normal: mut normal_host,
        mut menu,
        window: sdl_win,
        sdl: sdl_app,
        tx: ui_tx,
        rx: ui_rx,
    } = host;
    let parent = sdl_win.window()?;
    sdl_win.set_position(120, 90);
    let pause_wake = PauseWakeHandle::new();
    menu.replace(parent, &build_demo_menu_spec("Recent: (none)"), true)?;
    let menu_bar = menu;
    let init_popup_seen = Rc::new(Cell::new(false));
    let seen = Rc::clone(&init_popup_seen);
    let file_menu = menu_bar.submenu_handle(90).ok_or("Missing File menu")?;
    let handle = menu_bar.handle();
    let subclass = WindowEvents::install(
        parent,
        pause_wake.clone(),
        ui_tx.clone(),
        &menu_bar,
        Some(Box::new(move |opening| {
            if opening == file_menu {
                handle.set_action(102, "Recent: SMB.nes", true);
                seen.set(true);
            }
        })),
    )?;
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
        subclass.set_game_aspect(Some(ratio), &normal_host);
        let game = normal_host
            .resize_game_area(expected_width, 480, true)
            .ok_or("Gate 2 FAIL: could not size normal window")?;
        require(
            (game.w, game.h) == (expected_width, 480),
            format!("Preset PAR {pixel_aspect}: {game:?}"),
        )?;
        if let Some(driver) = probe::window_inspector() {
            let RectI32 { x, y, w, h } = probe::window_bounds(&sdl_win)?;
            let adjusted = driver.drag(&subclass, RectI32::new(x, y, w + 150, h + 10));
            let adjusted_w = adjusted.w - (w - game.w);
            let adjusted_h = adjusted.h - (h - game.h);
            require(
                adjusted_w == (f64::from(adjusted_h) * ratio).round() as i32
                    && (adjusted.x, adjusted.y) == (x, y),
                format!("PAR {pixel_aspect}: game={game:?}, drag={adjusted_w}x{adjusted_h}"),
            )?;
        }
    }
    subclass.set_game_aspect(None, &normal_host);
    cases.pass("m0.presets", "Pixel aspect presets");
    logln!("[Gate 2 PASS] Presets preserve the selected game area aspect ratio.");
    let (game_rect, sb_rect) = probe::tiling(&mut normal_host, &sdl_win)?;

    let mut active_surface: Option<ActiveSurface> = Some(ctx.create_surface(
        normal_host.render_target(),
        game_rect.w as u32,
        game_rect.h as u32,
        false,
        false,
    )?);
    let test_frame_1 = generate_deterministic_frame(42);
    ctx.upload_nes_rgba(&test_frame_1);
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
        ctx.render_frame(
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

    parent.activate();
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 80);
    if let Some(driver) = probe::window_inspector() {
        driver.open_first_menu(parent, &menu_bar, &mut || {
            pump_for_ms(&sdl_app, &ui_rx, &mut events, 260)
        })?;
        require(
            events.contains(&UiEvent::MenuOpened),
            "Menu loop was not entered",
        )?;
    } else {
        cases.skip(
            "native.frame",
            "Native sizing loop, menu mnemonic and child focus unavailable",
        );
        logln!("[SKIP] Native frame sizing loop, menu mnemonic and child focus");
        require(
            probe::refresh_menu(parent, &menu_bar, 90),
            "Missing File popup",
        )?;
    }
    require(init_popup_seen.get(), "File popup refresh did not run")?;
    let text = probe::menu_text(&menu_bar, 90, 1);
    require(
        text.as_deref() == Some("Recent: SMB.nes"),
        format!("Dynamic menu text mismatch: {text:?}"),
    )?;
    events.clear();
    probe::click_game(&normal_host, &sdl_win)?;
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 120);
    let mouse_down_count = events
        .iter()
        .filter(|e| {
            matches!(
                e,
                UiEvent::GameMouseDown {
                    button: MouseBtn::Left,
                    ..
                }
            )
        })
        .count();
    require(
        mouse_down_count == 1,
        format!("Expected 1 GameMouseDown, got {mouse_down_count}"),
    )?;
    if let Some(driver) = probe::window_inspector() {
        driver.check_focus(parent, &normal_host)?;
        cases.pass(
            "native.frame",
            "Native sizing loop, menu mnemonic and child focus",
        );
    }

    // Re-present once before screenshot
    if let Some(surf) = active_surface.as_ref() {
        ctx.render_frame(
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
    let path = out_dir.join("m0_normal_window.png");
    let image = probe::capture_window(parent)?;
    if image.is_some() {
        cases.pass("native.window-image", "Normal window captured");
    }
    match image {
        Some(Image::Rgba((w, h, rgba))) => save_rgba_png(&path, w, h, &rgba)?,
        Some(Image::Png(bytes)) => std::fs::write(path, bytes).map_err(|e| e.to_string())?,
        None => {
            cases.skip(
                "native.window-image",
                "Live normal window capture unavailable",
            );
            logln!("[SKIP] Live normal window capture unavailable");
        }
    }
    logln!(
        "[Gate 2 PASS] Exact tiling ({game_rect:?}, {sb_rect:?}), menu refresh, mouse routed once"
    );

    cases.pass("m0.window", "Tiling, menu refresh and single-click routing");
    // Release normal surface + host temporarily so Gate 3 can cleanly focus on skin windows
    drop(active_surface.take());
    drop(normal_host);
    sdl_win.hide();

    // ------------------------------------------------------------------------
    // Gate 3: Transparent Skin & Cross-Process Click-Through (A vs B Empirical Test)
    // ------------------------------------------------------------------------
    let skins_dir = yukines_desktop::skin::manager::skins_dir();
    let famicom_skin = LoadedSkin::load(&skins_dir.join("famicom-girl/skin.json"))?;
    let snow_skin = LoadedSkin::load(&skins_dir.join("snow-girl/skin.json"))?;
    let famicom_geom = geometry(&famicom_skin);
    let snow_geom = geometry(&snow_skin);

    if let Some(driver) = probe::layered_inspector() {
        // A candidate can be unsupported by the adapter. The path used in production must pass.
        let candidate = evaluate_skin_option(
            driver,
            Presentation::Combined,
            &famicom_geom,
            famicom_skin.definition.scale.max,
            &sdl_app,
            &ui_rx,
            &ui_tx,
            out_dir,
            false,
        );
        logln!("[Gate 3] Alternative combined presentation: {candidate:?}");
        evaluate_skin_option(
            driver,
            Presentation::Separate,
            &famicom_geom,
            famicom_skin.definition.scale.max,
            &sdl_app,
            &ui_rx,
            &ui_tx,
            out_dir,
            true,
        )?;
        verify_snow_girl_and_menu(
            driver,
            &snow_geom,
            snow_skin.definition.scale.max,
            &sdl_app,
            &ui_rx,
            &ui_tx,
            &pause_wake,
            &ctx,
            out_dir,
        )?;
        cases.pass(
            "native.click-through",
            format!("Separate windows, cross-process clicks and popup. Experimental alternative: {candidate:?}"),
        );
        logln!("[Gate 3 PASS] Cross-process click-through, opacity, drag region and native popup");
    } else {
        cases.skip(
            "native.click-through",
            "No separate windows or click target",
        );
        logln!(
            "[SKIP] Separate window presentations, cross-process click-through and popup capture"
        );
    }
    // Restore normal host cleanly
    sdl_win.show();
    let mut normal_host = GameWindow::attach(parent, &menu_bar, ui_tx.clone())?;
    let (game_rect, _) = probe::tiling(&mut normal_host, &sdl_win)?;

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
    parent.activate();
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 50);

    let outer_dlg = Dialog::modal(
        1,
        parent,
        &[],
        &build_settings_dialog_spec(),
        Some(pause_wake.clone()),
        true,
        ui_tx.clone(),
    )?;
    let controls = probe::control_inspector();
    if let Some(inspector) = controls {
        inspector.clipping(&outer_dlg)?;
    } else {
        cases.skip("native.clipping", "No native child windows");
        logln!("[SKIP] Native child clipping inspection");
    }
    require(
        outer_dlg.current_tab() == 0 && outer_dlg.tab_count() >= 2,
        "Missing first dialog page",
    )?;
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 60);
    super::ui::write_capture(&outer_dlg, &out_dir.join("m0_dialog_tab.png"), false, false)?;

    // Nested second pseudo-modal dialog (e.g. Palette Editor)
    let nested_spec = DialogSpec {
        title: "Nested Child Dialog (M0)".to_string(),
        width_dip: 300,
        height_dip: 0,
        tabs: vec![DialogTabSpec {
            title: "Colors".to_string(),
            layout: DialogLayoutSpec::Control(DialogControlSpec {
                id: 501,
                text: "Nested dialog ownership".to_string(),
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
    let nested_dlg = Dialog::modal(
        2,
        outer_dlg.window(),
        &[parent],
        &nested_spec,
        Some(pause_wake.clone()),
        false,
        ui_tx.clone(),
    )?;
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 40);
    if let Some(inspector) = controls {
        require(
            !inspector.enabled(outer_dlg.window()) && !inspector.enabled(parent),
            "Nested dialog left an owner enabled",
        )?;
    }
    // Drive the actual Escape key through the active dialog.
    probe::cancel_dialog(&nested_dlg)?;
    let mut nested_closed = false;
    for _ in 0..20 {
        pump_once(&sdl_app, Some(nested_dlg.window()), &mut events);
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
        return Err("Gate 4 FAIL: Escape did not close nested pseudo-modal dialog".to_string());
    }
    drop(nested_dlg);
    outer_dlg.select_tab(1);
    require(outer_dlg.current_tab() == 1, "Missing second dialog page")?;
    if let Some(inspector) = controls {
        inspector.clipping(&outer_dlg)?;
        require(
            inspector.enabled(outer_dlg.window()) && !inspector.enabled(parent),
            "Nested owner restoration failed",
        )?;
    }
    drop(outer_dlg);
    if let Some(inspector) = controls {
        require(inspector.enabled(parent), "Dialog parent is still disabled")?;
    }
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 50);

    if controls.is_some() {
        cases.pass("native.clipping", "Two tabs and nested dialog enablement");
    }
    cases.pass("m0.dialogs", "Nested dialog, Escape and tab selection");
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
                require(
                    recorder.completed_count() == 9,
                    "Not all nine frames completed",
                )?;
                let summary = recorder.drain_and_close(last)?;
                if !summary.bad_seq_errors.is_empty()
                    || !summary.bad_pixel_errors.is_empty()
                    || summary.last_seq != 9
                    || summary.total_frames != 9
                {
                    return Err(format!(
                        "Gate 4 FAIL: 8+1 stop summary mismatch: {summary:?}"
                    ));
                }
                logln!(
                    "[Gate 4 PASS] Modal tabs, nested Escape and owner restoration, 8+1 full-queue stop wrote contiguous 1..=9 frames including held 9th!"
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
    cases.pass("m0.queue", "500 wake-ups, 8+1 stop, nine contiguous frames");
    // Gate 5: Window Mode Switching & Fullscreen Round-Trip with In-Flight Recording
    // ------------------------------------------------------------------------
    let mut recorder5 = OffscreenRecorder::new()?;
    emu_worker.send(EmuCmd::BeginRecording);
    emu_worker.send(EmuCmd::ProduceExact(30));

    let mut active_surf = ctx.create_surface(
        normal_host.render_target(),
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
    let before_fullscreen = probe::window_bounds(&sdl_win)?;
    normal_host.set_window_fullscreen(&sdl_win, true, &menu_bar)?;
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 200);
    let (fs_game, _) = normal_host.sync_layout();
    ctx.configure_surface(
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
    ctx.render_frame(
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
        return Err(format!(
            "Gate 5 FAIL: unexpected Zapper center map {mapped:?}"
        ));
    }

    // Phase 5b: Fullscreen -> Normal
    normal_host.set_window_fullscreen(&sdl_win, false, &menu_bar)?;
    pump_for_ms(&sdl_app, &ui_rx, &mut events, 200);
    let (back_game, _) = probe::tiling(&mut normal_host, &sdl_win)?;
    if probe::window_bounds(&sdl_win)? != before_fullscreen || back_game != game_rect {
        return Err(format!(
            "Gate 5 FAIL: fullscreen changed window {before_fullscreen:?} to {:?}, game {game_rect:?} to {back_game:?}",
            probe::window_bounds(&sdl_win)?
        ));
    }
    ctx.configure_surface(
        &mut active_surf,
        back_game.w as u32,
        back_game.h as u32,
        false,
        false,
    )?;
    step_recording(&mut recorder5)?;

    // Phase 5c: Normal -> Skin (strictly drop surface before host) -> Normal
    drop(active_surf);
    drop(normal_host);
    sdl_win.hide();

    let skin_host = SkinWindow::create(
        SkinSpec {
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
    let skin_surf = ctx.create_surface(
        skin_host.render_target(),
        vp_rect.w as u32,
        vp_rect.h as u32,
        true,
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
    ctx.render_frame(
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
    let mut normal_host_restored = GameWindow::attach(parent, &menu_bar, ui_tx.clone())?;
    let (final_game, _) = probe::tiling(&mut normal_host_restored, &sdl_win)?;
    let final_surf = ctx.create_surface(
        normal_host_restored.render_target(),
        final_game.w as u32,
        final_game.h as u32,
        false,
        false,
    )?;

    // Wait for production, not GPU submission. The last frame can occupy the
    // ninth slot until StopRecording transfers it to the drain queue.
    let submit_deadline = Instant::now() + Duration::from_secs(5);
    while emu_worker.record_queue.last_produced() < 30 {
        if Instant::now() >= submit_deadline {
            return Err(format!(
                "Gate 5 FAIL: produced {} of 30 frames",
                emu_worker.record_queue.last_produced()
            ));
        }
        step_recording(&mut recorder5)?;
        pump_once(&sdl_app, None, &mut events);
        std::thread::sleep(Duration::from_millis(2));
    }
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
        || last5 != 30
    {
        return Err(format!("Gate 5 FAIL: recording corruption across switches: {summary5:?} (completed={completed5})"));
    }

    drop(final_surf);
    drop(normal_host_restored);
    drop(emu_worker);
    drop(subclass);
    require(
        Rc::strong_count(&init_popup_seen) == 1,
        "Closing the event hook retained the menu callback",
    )?;

    logln!(
        "[Gate 5 PASS] In-flight offscreen recording continuous across Normal <-> Fullscreen <-> Skin ({} contiguous 2x frames verified), strict surface-before-host drop & VideoLayout inverse={mapped:?} verified.",
        summary5.total_frames
    );
    cases.pass(
        "m0.recording",
        format!(
            "{} frames across fullscreen and skin changes",
            summary5.total_frames
        ),
    );
    cases.pass("m0.hooks", "Menu callback released on hook teardown");
    logln!("=== All applicable M0 checks passed ===");

    std::fs::write(out_dir.join("m0_report.txt"), report)
        .map_err(|e| format!("write m0_report.txt: {e}"))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn evaluate_skin_option(
    driver: &dyn LayeredInspector,
    mode: Presentation,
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
    let mut host = driver.create(
        mode,
        SkinSpec {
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

    let ctx = PresentContext::new(mode == Presentation::Combined)?;
    let surf = match mode {
        Presentation::Combined => {
            ctx.create_surface(host.render_target(), aw as u32, ah as u32, true, false)?
        }
        Presentation::Separate => ctx.create_surface(
            host.render_target(),
            vp_rect.w as u32,
            vp_rect.h as u32,
            false,
            false,
        )?,
    };

    let nes_frame = generate_deterministic_frame(7);
    ctx.upload_nes_rgba(&nes_frame);
    let render_skin =
        |s: &ActiveSurface, h: &SkinWindow, vp_op: f32, sk_op: f32| -> Result<(), String> {
            let vr = h.viewport_rect_client();
            match mode {
                Presentation::Combined => ctx.render_frame(
                    s,
                    (vr.x, vr.y, vr.w, vr.h),
                    vp_op,
                    Some((geom.design_w, geom.design_h, &geom.rgba, sk_op)),
                ),
                Presentation::Separate => ctx.render_frame(s, (0, 0, vr.w, vr.h), 1.0, None),
            }
        };
    render_skin(&surf, &host, 1.0, 1.0)?;

    let target = driver.target(&host, &out_dir.join(format!("target_clicks_{mode:?}.txt")))?;
    let mut events = Vec::new();
    pump_for_ms(sdl_app, ui_rx, &mut events, 140);

    // 1. Click transparent hole (alpha == 0 outside viewport) -> MUST reach separate process!
    let hole_pt = find_skin_point(geom, aw, ah, 1.0, SkinHitResult::Transparent, false)
        .ok_or_else(|| "No transparent hole point found".to_string())?;
    driver.click(&host, hole_pt, false);
    pump_for_ms(sdl_app, ui_rx, &mut events, 140);
    if target.clicks()? != 1 {
        return Err(format!(
            "{mode:?}: click at transparent hole {:?} did not reach separate OS process (count={})",
            hole_pt,
            target.clicks()?
        ));
    }

    // 2. Click opaque artwork (alpha > 0) -> MUST NOT reach separate process!
    let art_pt = find_skin_point(geom, aw, ah, 1.0, SkinHitResult::Client, false)
        .ok_or_else(|| "No artwork point found".to_string())?;
    driver.click(&host, art_pt, false);
    pump_for_ms(sdl_app, ui_rx, &mut events, 120);
    if target.clicks()? != 1 {
        return Err(format!(
            "{mode:?}: click on opaque artwork {art_pt:?} leaked to background process!"
        ));
    }

    // 3. Click visible viewport (viewportOpacity=1.0) -> MUST NOT reach separate process!
    let vp_center = (vp_rect.x + vp_rect.w / 2, vp_rect.y + vp_rect.h / 2);
    driver.click(&host, vp_center, false);
    pump_for_ms(sdl_app, ui_rx, &mut events, 120);
    if target.clicks()? != 1 {
        return Err(format!(
            "{mode:?}: click on visible viewport leaked to background process!"
        ));
    }

    if save_screenshots {
        render_skin(&surf, &host, 1.0, 1.0)?;
        pump_for_ms(sdl_app, ui_rx, &mut events, 80);
        let (cw, ch, rgba) = driver.capture(&host, geom)?;
        save_rgba_png(&out_dir.join("m0_skin_famicom.png"), cw, ch, &rgba)?;

        // Exercise independent skinOpacity=0.45 and viewportOpacity=0.55
        host.set_visuals(scale, 0.55, 0.45, 140)?;
        render_skin(&surf, &host, 0.55, 0.45)?;
        pump_for_ms(sdl_app, ui_rx, &mut events, 80);
        let (ow, oh, o_rgba) = driver.capture(&host, geom)?;
        save_rgba_png(&out_dir.join("m0_skin_opacity.png"), ow, oh, &o_rgba)?;
    }

    // 4. Set viewportOpacity = 0.0 -> clicking inside viewport MUST reach separate process!
    host.set_visuals(scale, 0.0, 1.0, 1)?;
    render_skin(&surf, &host, 0.0, 1.0)?;
    pump_for_ms(sdl_app, ui_rx, &mut events, 120);
    driver.click(&host, vp_center, false);
    pump_for_ms(sdl_app, ui_rx, &mut events, 140);
    let final_target_clicks = target.clicks()?;

    drop(target);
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
    driver: &dyn LayeredInspector,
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
    let host = driver.create(
        Presentation::Separate,
        SkinSpec {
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

    let surf = present_ctx.create_surface(
        host.render_target(),
        vp_rect.w as u32,
        vp_rect.h as u32,
        false,
        false,
    )?;
    present_ctx.upload_nes_rgba(&generate_deterministic_frame(21));
    present_ctx.render_frame(&surf, (0, 0, vp_rect.w, vp_rect.h), 1., None)?;
    host.window().activate();
    let mut events = Vec::new();
    pump_for_ms(sdl_app, ui_rx, &mut events, 100);
    let (sw, sh, s_rgba) = driver.capture(&host, geom)?;
    save_rgba_png(&out_dir.join("m0_skin_snow.png"), sw, sh, &s_rgba)?;

    let drag_pt = find_skin_point(geom, aw, ah, 1.0, SkinHitResult::Drag, false)
        .ok_or_else(|| "snow-girl: no drag region point found".to_string())?;
    events.clear();
    driver.click(&host, drag_pt, true);
    pump_for_ms(sdl_app, ui_rx, &mut events, 120);
    let menu_req = events
        .iter()
        .find_map(|e| match e {
            UiEvent::SkinMenuRequested { client_x, client_y } => Some((*client_x, *client_y)),
            _ => None,
        })
        .ok_or_else(|| {
            "snow-girl: right click on drag region did not emit SkinMenuRequested".to_string()
        })?;

    let (w, h, rgba) = driver.popup(
        &host,
        menu_req,
        &build_demo_menu_spec("Recent: SMB.nes"),
        pause_wake,
    )?;
    save_rgba_png(&out_dir.join("m0_skin_menu.png"), w, h, &rgba)?;

    drop(surf);
    drop(host);
    Ok(())
}

// The fixture ramps red from left to right. Check the composited window
// separately from GPU readback, allowing for color management and chrome.
fn contains_game(bytes: &[u8]) -> Result<bool, String> {
    let (info, pixels) = decode_png(bytes)?;
    let (w, h) = (info.width as usize, info.height as usize);
    let step = info.color_type.samples();
    if step < 3 || w < 16 || h < 16 {
        return Ok(false);
    }
    let mid = (h / 2 * w + w / 2) * step;
    let dx = (w.min(h) / 6) * step;
    Ok(pixels[mid + dx].saturating_sub(pixels[mid - dx]) > 24)
}

fn verify_live(host: &mut Host, out: &Path, cases: &mut Cases) -> Result<(), String> {
    host.pump(None);
    let ctx = PresentContext::new(false)?;
    let backend = crate::video::wgpu_renderer::active_gpu_backend();
    require(
        backend.matches_adapter(ctx.adapter().get_info().backend),
        format!("Expected {backend:?}, got {}", ctx.backend_name),
    )?;
    println!("GPU adapter: {:?}", ctx.adapter().get_info());
    let smallest = host
        .normal
        .resize_game_area(256, 240, true)
        .ok_or("1x resize failed")?;
    require(
        (smallest.w, smallest.h) == (256, 240),
        "Incorrect 1x drawable",
    )?;
    host.normal
        .resize_game_area(768, 720, true)
        .ok_or("Resize failed")?;
    host.pump(None);
    let (game, status) = host.normal.sync_layout();
    require(
        (game.w, game.h) == (768, 720),
        format!("Wrong drawable size {game:?}"),
    )?;
    host.window.window()?.activate();
    host.pump(None);
    let mut events = Vec::new();
    let _ = host.rx.try_iter().count();
    probe::click_game(&host.normal, &host.window)?;
    pump_for_ms(&host.sdl, &host.rx, &mut events, 120);
    require(
        events
            .iter()
            .any(|e| matches!(e, UiEvent::GameMouseDown { x: 384, y: 360, .. })),
        format!("Mouse mapping {events:?}"),
    )?;
    let status = status.ok_or("Missing normal status row")?;
    let size = host.window.size_in_pixels();
    require(
        (game.w as u32, (game.h + status.h) as u32) == size && game.bottom() == status.y,
        "Drawable and status do not tile",
    )?;
    let segments = &["demo.nes*", "Running", "NTSC", "Slot 1", "● REC", "60 FPS"];
    host.normal.set_status_segments(segments);
    let writes = host.normal.status_write_count();
    host.normal.set_status_segments(segments);
    require(
        writes > 0 && host.normal.status_write_count() == writes,
        "Status row was rewritten",
    )?;
    let pixels = frame();
    // Exercise the M0 blitter, then reattach the live desktop renderer to
    // the same view. The Canvas must retain just one drawable layer.
    let surface = ctx.create_surface(
        host.normal.render_target(),
        size.0,
        game.h as _,
        false,
        false,
    )?;
    ctx.upload_nes_rgba(&pixels);
    ctx.render_frame(&surface, (0, 0, game.w, game.h), 1., None)?;
    drop(surface);
    drop(ctx);
    let mut view = DesktopView::new()?;
    view.normal(host.normal.render_target(), size.0, game.h as _, false)?;
    let owner = host.window.window()?;
    for (name, fullscreen) in [("window", false), ("fullscreen", true), ("restored", false)] {
        host.fullscreen(fullscreen)?;
        let (r, _) = host.normal.sync_layout();
        view.resize(r.w as _, r.h as _, true)?;
        let offscreen = view.counters.offscreen;
        view.present_frame(Some(&pixels))?;
        let (w, h, rgba) = view.capture()?;
        let center = ((h / 2 * w + w / 2) * 4) as usize;
        require(
            (w, h) == (r.w as u32, r.h as u32)
                && rgba[center] > 100
                && rgba[center + 1] > 100
                && rgba[center + 3] == 255,
            format!("Invalid GPU viewport {w}x{h}"),
        )?;
        crate::probe::save_rgba_png(&out.join(format!("{name}-viewport.png")), w, h, &rgba)?;
        // Compositors can commit the new view hierarchy asynchronously.
        // Pump through the first refresh before inspecting the window.
        let mut verified = false;
        for _ in 0..8 {
            host.pump(None);
            host.sdl.delay_precise(24_000_000);
            let Some(bytes) = probe::window_composite(owner) else {
                println!("[SKIP] {name}: live composite unavailable");
                break;
            };
            std::fs::write(out.join(format!("{name}.png")), &bytes).map_err(|e| e.to_string())?;
            if contains_game(&bytes)? {
                verified = true;
                break;
            }
            view.present_frame(Some(&pixels))?;
        }
        if !verified {
            require(
                view.counters.offscreen > offscreen || probe::window_composite(owner).is_none(),
                format!("Composited pixels missing from {name}"),
            )?;
            println!("[SKIP] {name}: verified GPU viewport only");
            cases.skip(
                &format!("native.composite.{name}"),
                "Live composite unavailable or occluded",
            );
        } else {
            cases.pass(
                &format!("native.composite.{name}"),
                "Composited game pixels",
            );
        }
    }
    require(
        host.window.size_in_pixels() == size,
        "Fullscreen changed restored size",
    )?;
    let audio = AudioSubsystem::init()?;
    let stream = audio.open(48000, 2, "")?;
    stream.put(&[0; 4096])?;
    stream.resume()?;
    stream.set_frequency_ratio(1.)?;
    stream.clear_and_pause()?;
    let [idle, small, pressed, held, released] = yukines_native_ui::probe::gamepad_samples()?;
    require(
        idle.held() == 0 && small.held() == 0 && released.held() == 0,
        "Gamepad neutral state, dead zone or button release",
    )?;
    require(
        pressed.nes_buttons == 0x81 // A and Right
            && pressed.pressed_bindings.count_ones() == 2
            && pressed.pressed_bindings == held.held()
            && held.pressed_bindings == 0,
        format!("Gamepad input mapping or repeated edge: {pressed:?}, {held:?}"),
    )?;
    println!("PASS SDL3 virtual gamepad hotplug, dead zone, button and stick mapping");
    println!(
        "PASS SDL3 audio, GPU, status row, fullscreen and restoration: {:?}",
        view.counters
    );
    Ok(())
}
