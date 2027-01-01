use super::{create_desktop, ids, manager, recording, ConfigStore, Desktop, ShaderSource, Startup};
use crate::probe::{avi::movi_packets, slang_fixtures as fixtures};
use crate::video::live_display::OverlayMode;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use yukines_desktop::avi_recorder::strict_verify_avi_riff;
use yukines_desktop::config::ParameterValues;
use yukines_desktop::nsf_screen;
use yukines_desktop::probe_report::Cases;
use yukines_desktop::skin::definition::LoadedSkin;
use yukines_desktop::ui::shader_parameters::{ShaderParameterState, RESET_ALL};
use yukines_desktop::video_frame::{RgbaFrame, NES_SIZE};
use yukines_desktop::video_layout::FrameCrop;
use yukines_native_ui::{dialog_ids, pause_bits, sdl_host::SdlApp, DialogValue, MouseBtn, UiEvent};

pub fn run(out: &Path, cases: &mut Cases) -> Result<(), String> {
    let out = std::path::absolute(out).map_err(|error| error.to_string())?;
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?.as_millis();
    let dir = out.join(format!("run-{}-{timestamp}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let mut report = vec![format!("YukiNES desktop Slang probe ({})", env!("CARGO_BIN_NAME"))];
    let result = run_cases(&dir, &mut report, cases);
    report.push(match &result {
        Ok(()) => "PASS".into(),
        Err(error) => format!("FAIL: {error}"),
    });
    let report = report.join("\n");
    println!("{report}");
    let report_path = out.join("report.txt");
    write(&report_path, report)?;
    result.map_err(|error| format!("{error}. See {}", report_path.display()))
}

fn run_cases(dir: &Path, report: &mut Vec<String>, cases: &mut Cases) -> Result<(), String> {
    let presets = dir.join("Presets 预设");
    fixtures::write_desktop_cases(&presets)?;
    let rom = dir.join("hires.nes");
    write(&rom, fixtures::vt_rom())?;
    let nsf = dir.join("transport.nsf");
    write(&nsf, fixtures::nsf_file())?;

    let missing = ShaderSource::RetroArch("missing.slangp".into());
    let mut config = ConfigStore::open(dir.to_owned());
    config.values.set_shader_source(None, &missing);
    config.values.set("Scale", 2);
    config.values.set("EnableAudio", false);
    config.values.set("RecordResolution", 2);
    // check_avi compares uncompressed BGR rows in the interleaved AVI.
    config.values.set("RecordCodec", "RGB24");
    config.save().map_err(|error| error.to_string())?;

    let sdl = yukines_native_ui::probe::initialize_keyboard_probe()?;
    let (app, events) = create_desktop(
        &sdl, Startup { rom: Some(rom), ..Startup::default() }, dir.to_owned(), dir.to_owned(),
    )?;
    let mut probe = Probe { app, sdl: &sdl, events, dir, presets };
    probe.app.worker.pause.set_bits(pause_bits::USER);
    probe.app.worker.call(|_| Ok(()))?;
    require(probe.app.media().path.is_some(), &probe.app.status)?;

    probe.wait("startup fallback", |p| p.app.status.contains("RetroArch preset failed"))?;
    require(probe.app.view.display().active_shader() == ShaderSource::None, "startup fallback did not use display.wgsl")?;
    let saved = ConfigStore::open(dir.to_owned()).values;
    require(saved.shader_source() == missing && saved.recent_presets().is_empty(), "failed startup altered config or recent presets")?;
    probe.app.save_screenshot(&dir.join("startup-fallback.png"), false)?;
    report.push("Startup failure fell back to display.wgsl and preserved the saved selection.".into());

    cases.pass("slang.fallback", "Saved preset survives startup failure");
    require(probe.app.view.target_size() == (512, 480), "Saved 2x scale was lost at startup")?;
    probe.state_tips(report)?;
    for scale in 1..=6 {
        probe.app.command(ids::SCALE_ITEM + scale - 1)?;
        probe.tick()?;
        if matches!(scale, 1 | 6) {
            let before = yukines_native_ui::probe::window_bounds(&probe.app.sdl_window)?;
            probe.app.toggle_fullscreen()?;
            probe.app.toggle_fullscreen()?;
            probe.tick()?;
            let after = yukines_native_ui::probe::window_bounds(&probe.app.sdl_window)?;
            require(before == after, &format!("{scale}x fullscreen round trip moved {before:?} to {after:?}"))?;
        }
        let (game, _) = yukines_native_ui::probe::tiling(&mut probe.app.normal, &probe.app.sdl_window)?;
        let expected = (256 * u32::from(scale), 240 * u32::from(scale));
        require(
            probe.app.view.target_size() == expected && (game.w as u32, game.h as u32) == expected,
            &format!("{scale}x game area was {game:?}, surface {:?}", probe.app.view.target_size()),
        )?;
    }
    probe.app.toggle_fullscreen()?;
    let fullscreen = probe.app.view.target_size();
    probe.app.command(ids::SCALE_ITEM + 1)?;
    require(probe.app.view.target_size() == fullscreen, "Scale changed the fullscreen surface")?;
    probe.app.toggle_fullscreen()?;
    probe.tick()?;
    require(probe.app.view.target_size() == (512, 480), "Pending 2x scale was lost on fullscreen exit")?;
    // SDL can report new backing pixels before the display scale in one pump.
    // Simulate this order without requiring a second physical monitor.
    for dpi_change in [true, false] {
        let game = probe.app.normal.resize_game_area(384, 360, false).ok_or("Probe resize failed")?;
        require(game.h != 480, "Probe did not change the game height")?;
        probe.app.tx.send(UiEvent::WindowResized { width: game.w as u32, height: game.h as u32 })
            .map_err(|e| e.to_string())?;
        if dpi_change {
            probe.app.tx.send(UiEvent::DpiChanged { dpi: 192 }).map_err(|e| e.to_string())?;
        }
        probe.tick()?;
        if dpi_change {
            require(probe.app.view.target_size() == (512, 480), "Resize before DPI change lost 2x")?;
        } else {
            require(probe.app.view.target_size().1 == game.h as u32, "Manual resize lost its height")?;
        }
    }
    probe.app.command(ids::SCALE_ITEM + 1)?;
    probe.tick()?;
    require(probe.app.view.target_size() == (512, 480), "Reselecting 2x did not undo manual resize")?;
    cases.pass("desktop.scale", "Saved scale, 1x–6x, fullscreen, DPI changes and manual resizing");
    probe.crt_fast_forward(report)?;
    cases.pass("slang.crt_fast_forward", report.last().cloned().unwrap_or_default());
    probe.outputs(report)?;
    cases.pass("slang.outputs", report.last().cloned().unwrap_or_default());
    probe.parameters(report)?;
    cases.pass(
        "slang.parameters",
        report.last().cloned().unwrap_or_default(),
    );
    probe.skin(report)?;
    cases.pass("slang.skin", report.last().cloned().unwrap_or_default());
    probe.scissor(report)?;
    cases.pass("slang.scissor", report.last().cloned().unwrap_or_default());
    probe.timeline(report)?;
    cases.pass("slang.timeline", report.last().cloned().unwrap_or_default());
    probe.movie_history(report)?;
    cases.pass(
        "slang.movie_history",
        report.last().cloned().unwrap_or_default(),
    );
    probe.geometry_and_nsf(nsf, report)?;
    cases.pass(
        "slang.geometry_and_nsf",
        report.last().cloned().unwrap_or_default(),
    );
    probe.app.command(ids::TURN_OFF)?;
    probe.tick()?;
    probe.native_settings(report, cases)?;
    cases.pass(
        "slang.settings",
        "Live locale changes, Apply and tab persistence",
    );
    Ok(())
}

struct Probe<'a> {
    app: Desktop,
    sdl: &'a SdlApp,
    events: Receiver<UiEvent>,
    dir: &'a Path,
    presets: PathBuf,
}

impl Probe<'_> {
    fn native_settings(
        &mut self,
        report: &mut Vec<String>,
        cases: &mut Cases,
    ) -> Result<(), String> {
        use yukines_desktop::{i18n, ui::settings};
        use yukines_native_ui::probe::{menu_shortcuts, open_document, Shortcut};
        if let Some(press) = menu_shortcuts() {
            press(self.app.main_window, Shortcut::Preferences)?;
        } else {
            // An isolated desktop has no physical keyboard focus. Drive the
            // same logical key and action dispatch as a focused game window.
            let keycode = yukines_native_ui::sdl_input::binding_key("F12").ok_or("Missing F12")?;
            for down in [true, false] {
                self.app.event(UiEvent::LogicalKey {
                    keycode, modifiers: 0, down, repeat: false,
                })?;
            }
            let (_, actions) = self.app.router.update(&self.app.store.values, [None; 4], true);
            require(actions == ["Settings"], "F12 did not request Settings")?;
            self.app.shortcut(actions[0])?;
        }
        self.tick()?;
        for (code, scale) in [("zh", 3), ("ja", 1), ("en", 3)] {
            let lang = i18n::available_languages().iter().position(|l| l.code == code)
                .ok_or_else(|| format!("Missing {code} catalog"))?;
            let id = self.app.window_of_kind("Settings").ok_or("Settings did not open")?;
            let dialog = self.app.window_of(id).and_then(|w| w.native.as_ref()).ok_or("Missing native settings")?;
            dialog.select_tab(settings::TAB_GENERAL);
            require(dialog.select_item(settings::ids::LANGUAGE, lang), "Language picker failed")?;
            dialog.select_tab(settings::TAB_VIDEO);
            require(dialog.select_item(settings::ids::SCALE, scale as usize - 1), "Window scale picker failed")?;
            self.tick()?;
            self.click_dialog_button(id, dialog_ids::APPLY)?;
            let saved = ConfigStore::open(self.dir.to_owned());
            require(i18n::current_code() == code && saved.values.text("Language", "") == code,
                "Language change was not applied and persisted")?;
            // The preceding NSF scenario left a cropped 239×224 image rotated by 270 degrees.
            let actual = self.app.view.target_size();
            require(saved.values.window_scale() == scale as i32 && actual == (224 * scale, 239 * scale),
                &format!("Settings applied {actual:?} to the rotated, cropped game area at {scale}x"))?;
            let current = self.app.window_of_kind("Settings").ok_or("Settings closed on Apply")?;
            let dialog = self.app.window_of(current).and_then(|w| w.native.as_ref()).ok_or("Missing refreshed settings")?;
            require(dialog.current_tab() == settings::TAB_VIDEO, "Language change reset the active tab")?;
            require(self.app.worker.pause.load() & pause_bits::MODAL != 0, "Settings lost modal pause")?;
        }
        let id = self.app.window_of_kind("Settings").ok_or("Missing Settings")?;
        let path = self.dir.join("Open 文档 テスト.nes");
        write(&path, fixtures::vt_rom())?;
        self.drop_files(&[&path], None)?;
        open_document(self.app.owner(), &path)?;
        self.tick()?;
        require(self.app.media().path.is_none(), "Document opened behind modal settings")?;
        self.click_dialog_button(id, dialog_ids::CANCEL)?;
        require(self.app.worker.pause.load() & pause_bits::MODAL == 0, "Settings leaked modal pause")?;
        report.push("Settings, Apply, live language changes, tab and config persistence passed.".into());
        self.timer_settings()?;
        report.push("Tools opened RTA and Timer, and the nested split editor saved its plan.".into());
        open_document(self.app.owner(), &path)?;
        self.tick()?;
        require(self.app.media().path.as_deref() == Some(&path), "Native document event did not reach the session")?;
        self.app.command(ids::TURN_OFF)?;
        cases.pass("native.document", "Unicode media path opened");
        report.push("Native document open respected modal settings and opened a Unicode path.".into());

        let missing = self.dir.join("missing.nes");
        let other = self.dir.join("Drop 🎮 #100%.nes");
        write(&other, fixtures::vt_rom())?;
        self.drop_files(&[self.dir, &missing], None)?;
        self.drop_files(&[&missing, self.dir, &other, &path], Some(&other))?;
        self.app.show_skin(&manager::skins_dir().join("famicom-girl/skin.json"))?;
        self.drop_files(&[&path], Some(&path))?;
        self.app.command(ids::FULLSCREEN)?;
        self.drop_files(&[&other], Some(&other))?;
        self.app.command(ids::FULLSCREEN)?;
        self.app.command(ids::SKIN_NONE)?;
        self.app.command(ids::TURN_OFF)?;
        cases.pass("native.file_drop", "Normal, skin and fullscreen file drops");
        report.push("File drops respected modal settings and opened only the first regular file in normal, skin and fullscreen windows.".into());
        Ok(())
    }

    fn timer_settings(&mut self) -> Result<(), String> {
        use yukines_desktop::rta::splits::SplitPlan;
        use yukines_desktop::ui::{settings, timer_manager::ids as timer};

        for (command, tab) in [
            (ids::SETTINGS_RTA, settings::TAB_RTA),
            (ids::SETTINGS_TIMER, settings::TAB_TIMER),
        ] {
            self.app.command(command)?;
            self.tick()?;
            let id = self.app.window_of_kind("Settings").ok_or("Missing RTA or timer settings")?;
            let native = self.app.window_of(id).and_then(|w| w.native.as_ref()).ok_or("Missing settings dialog")?;
            require(native.current_tab() == tab, "Tools opened the wrong settings tab")?;
            if tab == settings::TAB_TIMER {
                self.click_dialog_button(id, settings::ids::TIMER_OPEN_MANAGER)?;
                let child = self.app.window_of_kind("TimerManager").ok_or("Missing timer manager")?;
                self.click_dialog_button(child, timer::SPLIT_EXAMPLE)?;
                self.click_dialog_button(child, timer::SPLIT_APPLY)?;
                self.click_dialog_button(child, dialog_ids::CANCEL)?;
                require(self.app.worker.pause.load() & pause_bits::MODAL != 0, "Timer manager unpaused Settings")?;
            }
            self.click_dialog_button(id, dialog_ids::CANCEL)?;
        }
        let saved = ConfigStore::open(self.dir.to_owned());
        let plan = SplitPlan::from_json(saved.values.text("RtaTimerSplitPlanJson", ""))?;
        require(plan == SplitPlan::mega_man_example(), "Missing saved split plan")
    }

    fn drop_files(&mut self, paths: &[&Path], expected: Option<&Path>) -> Result<(), String> {
        let target = self.app.view.render_target().ok_or("Missing file drop viewport")?;
        yukines_native_ui::probe::drop_on_viewport(target, paths)?;
        let count = self.tick_with_redraw(true)?;
        require(count == usize::from(expected.is_some()), "Unexpected number of file drop events")?;
        require(self.app.media().path.as_deref() == expected, "Wrong media after file drop")
    }

    fn tick(&mut self) -> Result<(), String> {
        self.tick_with_redraw(true).map(|_| ())
    }

    fn tick_with_redraw(&mut self, repeat: bool) -> Result<usize, String> {
        let mut events = Vec::new();
        self.app.pump_events(self.sdl, &self.events, &mut events);
        let mut opened = 0;
        for event in events {
            // Expose requests force a redraw even with unchanged video. Keep
            // those OS repaints out of the fast-forward render count.
            if !repeat && matches!(event, UiEvent::WindowExposed) {
                continue;
            }
            opened += usize::from(matches!(event, UiEvent::OpenFile(_)));
            if !self.app.event(event)? {
                return Err("Desktop window closed during the probe".into());
            }
        }
        if let Some(recorder) = &mut self.app.recorder {
            recording::pump(&self.app.worker, recorder)?;
        }
        self.app.update_and_present(repeat)?;
        self.app.update_status();
        self.sdl.delay_precise(2_000_000);
        Ok(opened)
    }

    fn wait(&mut self, what: &str, done: impl Fn(&Self) -> bool) -> Result<(), String> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            self.tick()?;
            if done(self) {
                return Ok(());
            }
        }
        let viewport = self.app.view.layout.output_rect;
        Err(format!(
            "{what} timed out (status={:?}, active_shader={:?}, viewport={}x{})",
            self.app.status, self.app.view.display().active_shader(), viewport.w, viewport.h,
        ))
    }

    fn select(&mut self, name: &str) {
        self.app.select_shader(ShaderSource::RetroArch(manager::config_path(
            self.dir, &self.presets.join(name),
        )));
    }

    fn is_active(&self, name: &str) -> bool {
        self.app.view.display().active_shader() == ShaderSource::RetroArch(self.presets.join(name))
    }

    fn activate(&mut self, name: &str) -> Result<(), String> {
        self.select(name);
        self.wait(name, |p| p.is_active(name))
    }

    fn step(&mut self) -> Result<RgbaFrame, String> {
        let expected = self.video().0 + 1;
        self.app.command(ids::FRAME_ADVANCE)?;
        // tick() consumes shader notices after present(). A worker publication
        // during its final delay still needs a subsequent present().
        self.wait("single frame presentation", |p| p.app.view.presented_video_sequence() >= expected)?;
        require(self.video().0 == expected, "single-frame step advanced more than once")?;
        Ok(self.app.worker.frame())
    }

    fn video(&self) -> (u64, u64, usize) {
        let frame = self.app.worker.published.lock().expect("published frame");
        (frame.video_sequence, frame.video_epoch, frame.video_count)
    }

    fn center_pixel(&self) -> Result<[u8; 4], String> {
        let rect = self.app.view.layout.output_rect;
        let (width, _, rgba) = self.app.view.capture()?;
        let pixel = ((rect.y + rect.h / 2) as usize * width as usize + (rect.x + rect.w / 2) as usize) * 4;
        rgba.get(pixel..pixel + 4).and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(|| "Viewport has not rendered its current size".into())
    }

    fn state_tips(&mut self, report: &mut Vec<String>) -> Result<(), String> {
        use yukines_desktop::i18n::{self, t, tf};
        let language = i18n::current_code();
        let paused = self.app.view.capture()?;
        let raw = self.app.worker.frame();
        let video = self.video();
        let slot = [("slot", "3")];
        i18n::set_language("zh")?;
        self.app.shortcut("SaveStateSlot3")?;
        self.app.update_and_present(false)?;
        require(self.app.slot() == 2 && self.app.tips.current(Instant::now())
            == Some((tf("tip.slot_saved", &slot).as_str(), false)), "wrong quick-save tip")?;
        let saved = self.app.view.capture()?;
        require(saved != paused, "paused quick-save did not redraw the viewport")?;
        self.app.save_screenshot(&self.dir.join("tip-save-zh.png"), false)?;
        require(self.app.shortcut("LoadStateSlot10").is_err(), "slot 10 should be empty")?;
        self.app.update_and_present(false)?;
        require(self.app.slot() == 2 && self.app.tips.current(Instant::now())
            == Some((tf("tip.slot_empty", &[("slot", "10")]).as_str(), true)),
            "empty-slot error changed the selected slot or displayed the wrong number")?;
        require(self.app.view.capture()? != saved, "paused error did not replace the success tip")?;
        self.app.save_screenshot(&self.dir.join("tip-empty-zh.png"), false)?;
        require(self.video() == video && self.app.worker.frame().pixels == raw.pixels,
            "tips changed the raw game or advanced the paused timeline")?;
        self.expire_tips()?;
        require(self.app.view.capture()? == paused, "expired tip left pixels on the paused frame")?;

        i18n::set_language("ja")?;
        self.app.command(ids::LOAD_STATE)?;
        self.app.update_and_present(false)?;
        require(self.app.tips.current(Instant::now()) == Some((tf("tip.slot_loaded", &slot).as_str(), false)),
            "menu load did not report the selected slot")?;
        self.app.save_screenshot(&self.dir.join("tip-load-ja.png"), false)?;
        i18n::set_language("en")?;
        let invalid = self.dir.join("invalid.state");
        write(&invalid, b"invalid state")?;
        require(self.app.state(Some(invalid), false).is_err()
            && self.app.tips.current(Instant::now()) == Some((t("tip.file_load_failed").as_str(), true)),
            "invalid file did not show a load error")?;
        self.app.update_and_present(false)?;
        self.app.save_screenshot(&self.dir.join("tip-error-en.png"), false)?;
        let blocked = self.dir.join("missing-dir").join("save.state");
        require(self.app.state(Some(blocked), true).is_err()
            && self.app.tips.current(Instant::now()) == Some((t("tip.file_save_failed").as_str(), true)),
            "failed write did not show a save error")?;
        let states = super::DataDirectory::States;
        let original = states.configured(&self.app.store.values).to_owned();
        states.set(&mut self.app.store.values, "invalid.state");
        self.app.tips.clear();
        require(self.app.command(ids::SAVE_STATE_AS).is_err()
            && self.app.tips.current(Instant::now()) == Some((t("tip.file_save_failed").as_str(), true)),
            "invalid destination folder did not show a save error")?;
        states.set(&mut self.app.store.values, &original);
        let empty = self.dir.join("empty.avi");
        self.app.start_avi(empty.clone())?;
        self.app.command(ids::RECORD_AVI)?;
        require(!empty.exists() && self.app.tips.current(Instant::now()) == Some((t("tip.avi_empty").as_str(), false)),
            "empty recording was reported as saved")?;
        self.expire_tips()?;
        i18n::set_language(&language)?;
        report.push("Paused OSD tips for slots, empty slots, invalid files and failed writes passed.".into());
        Ok(())
    }

    fn expire_tips(&mut self) -> Result<(), String> {
        self.app.tips.current(Instant::now() + Duration::from_secs(4));
        self.app.update_and_present(false)
    }

    fn crt_fast_forward(&mut self, report: &mut Vec<String>) -> Result<(), String> {
        use yukines_desktop::config::CRT_DIFFUSION_SHADER;
        use yukines_desktop::input::InputState;

        const FRAMES: u64 = 600;
        let crt = ShaderSource::built_in(CRT_DIFFUSION_SHADER);
        self.app.select_shader(crt.clone());
        self.wait("CRT diffusion", |p| p.app.view.display().active_shader() == crt)?;
        self.expire_tips()?;
        self.app.worker.take_stats()?;
        self.app.worker.call(|engine| {
            engine.advance_limit = Some(FRAMES);
            Ok(())
        })?;
        let initial = self.video().0;
        self.app.worker.set_input(InputState { fast: true, ..Default::default() }, false);
        self.app.view.counters = Default::default();
        let start = Instant::now();
        self.app.worker.pause.clear_bits(pause_bits::USER);
        while !self.app.worker.pause.is_paused()
            || self.app.view.presented_video_sequence() < initial + FRAMES
        {
            require(start.elapsed() < Duration::from_secs(30), "CRT fast-forward timed out")?;
            // Match the desktop loop: don't force another pass on unchanged input.
            self.tick_with_redraw(false)?;
            let advanced = self.app.view.presented_video_sequence() - initial;
            require(advanced % 20 == 0, "CRT rendered an intermediate fast-forward frame")?;
        }
        let elapsed = start.elapsed().as_secs_f64();
        self.app.worker.set_input(InputState::default(), false);
        let (stats, _) = self.app.worker.take_stats()?;
        let counts = &self.app.view.counters;
        let draws = counts.submissions + counts.offscreen;
        require(stats.completed == FRAMES && stats.published == FRAMES / 20
            && (1..=stats.published).contains(&draws) && stats.core_discontinuities == 0
            && self.video().0 == initial + FRAMES && self.app.view.display().active_shader() == crt,
            "CRT fast-forward lost a frame or fell back to a different shader")?;
        self.app.save_screenshot(&self.dir.join("crt-fast-forward.png"), false)?;
        report.push(format!(
            "CRT diffusion: {FRAMES} steps, {} previews, {draws} renders in {elapsed:.3}s ({:.1} emulated fps)",
            stats.published, FRAMES as f64 / elapsed
        ));
        Ok(())
    }

    fn outputs(&mut self, report: &mut Vec<String>) -> Result<(), String> {
        // A newer request must supersede any pending result from a broken preset.
        let logs = self.app.log.len();
        self.select(fixtures::BAD_SHADER);
        self.activate(fixtures::REFERENCE)?;
        require(!self.app.log[logs..].iter().any(|line| line.contains(fixtures::BAD_SHADER)), "superseded result reached the desktop")?;
        require(self.center_pixel()? == fixtures::LUT_RGBA, "LUT RGB or forced alpha mismatch")?;

        let avi = self.dir.join("shader-switch.avi");
        self.app.start_avi(avi.clone())?;
        let mut frames = vec![self.step()?];
        self.app.save_screenshot(&self.dir.join("lut-viewport.png"), false)?;
        let raw_path = self.dir.join("unaltered.png");
        self.app.save_screenshot(&raw_path, true)?;
        check_png(&raw_path, frames[0].size, &frames[0].pixels)?;
        let (w, h, pixels) = self.app.view.capture()?;
        check_png(&self.dir.join("lut-viewport.png"), (w, h), &pixels)?;

        self.select(fixtures::PARAMETER);
        require(self.is_active(fixtures::REFERENCE), "shader changed before first frame validation")?;
        frames.push(self.step()?);
        self.wait("asynchronous switch during AVI", |p| p.is_active(fixtures::PARAMETER))?;
        frames.push(self.step()?);
        let file = self.presets.join(fixtures::PARAMETER);
        let original = fs::read_to_string(&file).map_err(|error| error.to_string())?;
        write(&file, original.replace("POC_GAIN = 0.5", "POC_GAIN = 0.0"))?;
        let log_index = self.app.log.len();
        self.app.command(ids::RELOAD_SLANG)?;
        frames.push(self.step()?);
        self.wait("hot reload", |p| p.app.log.len() > log_index)?;
        require(self.is_active(fixtures::PARAMETER) && self.center_pixel()? == [0, 0, 0, 255], "hot reload did not apply the new parameter default")?;
        self.app.save_screenshot(&self.dir.join("reloaded-viewport.png"), false)?;

        write(&file, "shaders = 1\nshader0 = missing.slang\n")?;
        let log_index = self.app.log.len();
        self.app.command(ids::RELOAD_SLANG)?;
        self.wait("failed hot reload", |p| p.app.log.len() > log_index)?;
        require(self.app.status.contains("failed") && self.is_active(fixtures::PARAMETER)
            && self.center_pixel()? == [0, 0, 0, 255], "failed hot reload replaced the active chain")?;
        write(&file, original)?;
        self.app.shortcut("ToggleAviRecording")?;
        require(!self.app.build_snapshot(false).recording_avi, "AVI shortcut did not stop recording")?;
        check_avi(&avi, &frames)?;
        report.push("Async supersession, successful and failed hot reload, Slang screenshot, raw PNG and ordered 2× AVI pixels passed.".into());
        Ok(())
    }

    fn open_parameters(&mut self) -> Result<u32, String> {
        self.app.command(ids::SHADER_PARAMETERS)?;
        self.app.window_of_kind("Shader Parameters").ok_or_else(|| "Shader Parameters did not open".into())
    }

    fn step_parameter(&mut self, dialog: u32, row: usize, delta: i32) -> Result<(), String> {
        let stepped = self.app.window_of(dialog).and_then(|window| window.native.as_ref())
            .is_some_and(|native| native.step_float_spin(ShaderParameterState::value_id(row), delta));
        require(stepped, "parameter FloatSpin is missing")?;
        self.tick()
    }

    fn type_parameter(&mut self, dialog: u32, row: usize, text: &str) -> Result<(), String> {
        let typed = self.app.window_of(dialog).and_then(|window| window.native.as_ref())
            .is_some_and(|native| native.enter_control_text(ShaderParameterState::value_id(row), text));
        require(typed, "parameter FloatSpin is missing")?;
        self.tick()
    }

    fn click_dialog_button(&mut self, dialog: u32, control: u16) -> Result<(), String> {
        let clicked = self.app.window_of(dialog).and_then(|window| window.native.as_ref())
            .is_some_and(|native| native.click_control(control));
        require(clicked, "dialog button is missing")?;
        self.tick()
    }

    fn parameter_pixel(&self, upper: u8, lower: u8) -> Result<(), String> {
        let pixel = self.center_pixel()?;
        require(pixel[0].abs_diff(upper) <= 1 && pixel[1].abs_diff(lower) <= 1 && pixel[2..] == [0, 255],
            &format!("expected parameter channels [{upper}, {lower}, 0, 255], got {pixel:?}"))
    }

    fn reload_parameters(&mut self) -> Result<(), String> {
        let previous = self.app.view.display().shader_generation();
        self.app.command(ids::RELOAD_SLANG)?;
        self.wait("parameter reload", |p| {
            let current = p.app.view.display().shader_generation();
            current.is_some() && current != previous
        })
    }

    fn parameters(&mut self, report: &mut Vec<String>) -> Result<(), String> {
        let name = fixtures::PARAMETER_REFERENCE;
        let path = self.presets.join(name);
        let original = fs::read(&path).map_err(|error| error.to_string())?;
        let dir = self.dir;
        let saved = || ConfigStore::open(dir.to_owned()).values.preset_parameters(dir, &path);
        self.activate(name)?;
        require(self.app.build_snapshot(false).can_edit_shader_parameters, "parameter action is disabled for active preset")?;
        self.parameter_pixel(128, 64)?;

        let id = self.open_parameters()?;
        // Initial bloom=0.25 (step 0.25); stepping +3 reaches 1.0.
        self.step_parameter(id, 0, 3)?;
        // The lower-case parameter is declared in an include before BLOOM.
        self.parameter_pixel(128, 255)?;
        self.click_dialog_button(id, dialog_ids::CANCEL)?;
        self.parameter_pixel(128, 64)?;
        require(saved().is_empty(), "Cancel wrote an override")?;

        let id = self.open_parameters()?;
        self.step_parameter(id, 0, 2)?;
        self.type_parameter(id, 1, "1.0")?;
        self.click_dialog_button(id, dialog_ids::APPLY)?;
        let applied = ParameterValues::from([("bloom".into(), 0.75), ("BLOOM".into(), 1.0)]);
        require(self.app.window_of(id).is_some() && saved() == applied, "Apply did not save both cases and keep the editor open")?;
        self.type_parameter(id, 1, "0.0")?;
        self.parameter_pixel(0, 191)?;
        self.click_dialog_button(id, dialog_ids::CANCEL)?;
        self.parameter_pixel(255, 191)?;
        self.reload_parameters()?;
        self.parameter_pixel(255, 191)?;

        let id = self.open_parameters()?;
        self.click_dialog_button(id, ShaderParameterState::reset_id(1))?;
        self.parameter_pixel(128, 191)?;
        self.click_dialog_button(id, dialog_ids::OK)?;
        let accepted = ParameterValues::from([("bloom".into(), 0.75)]);
        require(self.app.window_of(id).is_none() && saved() == accepted, "OK did not persist only the remaining non-default value")?;
        self.reload_parameters()?;
        self.parameter_pixel(128, 191)?;

        // Open an editor on the old chain after reload starts, then let the
        // candidate replace it while a trial value is live.
        let previous = self.app.view.display().shader_generation();
        self.app.command(ids::RELOAD_SLANG)?;
        let stale = self.open_parameters()?;
        let spin = ShaderParameterState::value_id(0);
        self.app.on_dialog_value(stale, spin, DialogValue::Text("0.0".into()))?;
        self.wait("reload invalidates the old editor", |p| p.app.view.display().shader_generation() != previous)?;
        require(self.app.window_of(stale).is_none(), "reload kept an obsolete parameter window")?;
        self.app.on_dialog_button(stale, dialog_ids::APPLY)?;
        self.app.close_dialog(stale, true)?;
        self.parameter_pixel(128, 191)?;
        require(saved() == accepted, "a stale Apply or OK changed the overrides")?;

        let stale = self.open_parameters()?;
        self.app.on_dialog_value(stale, spin, DialogValue::Text("1.0".into()))?;
        self.select(fixtures::BAD_SHADER);
        self.select(fixtures::REFERENCE);
        self.select(name);
        self.reload_parameters()?;
        self.app.on_dialog_value(stale, spin, DialogValue::Text("0.0".into()))?;
        self.app.close_dialog(stale, true)?;
        require(self.is_active(name) && saved() == accepted, "rapid switch/reload accepted a stale edit")?;
        self.parameter_pixel(128, 191)?;

        let id = self.open_parameters()?;
        let exported_name = "exported-custom.slangp";
        let exported = self.presets.join(exported_name);
        self.app.view.display().shader_parameter_editor()
            .ok_or("parameter editor missing for preset export")?
            .save_as_preset(&exported)?;
        self.click_dialog_button(id, RESET_ALL)?;
        self.parameter_pixel(128, 64)?;
        self.click_dialog_button(id, dialog_ids::OK)?;
        self.reload_parameters()?;
        self.parameter_pixel(128, 64)?;
        require(saved().is_empty() && fs::read(&path).map_err(|error| error.to_string())? == original,
            "reset did not remove overrides or changed the original preset")?;
        // Loading the exported #reference preset reproduces the saved parameter overrides.
        self.activate(exported_name)?;
        self.parameter_pixel(128, 191)?;
        self.activate(name)?;

        let stale = self.open_parameters()?;
        self.app.select_shader(ShaderSource::None);
        require(self.app.window_of(stale).is_none() && !self.app.build_snapshot(false).can_edit_shader_parameters,
            "disabling the chain kept its parameter editor or menu action")?;
        self.activate(fixtures::REFERENCE)?;
        require(!self.app.build_snapshot(false).can_edit_shader_parameters, "parameterless Slang preset enabled the editor")?;
        report.push("Shader parameter preview, Cancel, Apply, OK, reference defaults, case-sensitive overrides and reload/switch races passed.".into());
        Ok(())
    }

    fn fullscreen_shortcut(&mut self, press_alt: bool, release_alt: bool) -> Result<(), String> {
        use yukines_native_ui::probe::post_alt_enter;
        post_alt_enter(self.app.owner(), true, press_alt)?;
        self.tick()?;
        let focused = self.app.owner().has_foreground();
        let (input, actions) = self.app.router.update(&self.app.store.values, [None; 4], focused);
        require(input.pad[0] & 8 == 0, "Alt+Enter leaked into Start")?;
        require(actions == ["Fullscreen"], "Alt+Enter did not request fullscreen")?;
        self.app.shortcut(actions[0])?;
        self.tick()?;
        post_alt_enter(self.app.owner(), false, release_alt)?;
        self.tick()?;
        require(self.app.owner().has_foreground(), "Lost focus after releasing Alt+Enter")?;
        let (_, actions) = self.app.router.update(&self.app.store.values, [None; 4], true);
        require(actions.is_empty(), "Alt+Enter fired again on release")
    }

    fn skin(&mut self, report: &mut Vec<String>) -> Result<(), String> {
        self.activate(fixtures::REFERENCE)?;
        // Two complete press/release cycles, then keep Alt down across the handoff.
        for hold in [false, false, true] {
            self.fullscreen_shortcut(true, !hold)?;
            require(self.app.fullscreen, "Alt+Enter did not enter fullscreen")?;
            self.fullscreen_shortcut(!hold, true)?;
            require(!self.app.fullscreen, "Alt+Enter did not exit fullscreen")?;
        }
        let skin_path = manager::skins_dir().join("famicom-girl/skin.json");
        let skin_id = LoadedSkin::load(&skin_path)?.definition.id;
        let source = self.app.store.values.shader_source();
        self.app.store.values.set_shader_source(Some(&skin_id), &source);
        manager::set_skin_override(&mut self.app.store.values, &skin_id, "Opacity", 0.5);
        let log_index = self.app.log.len();
        self.app.show_skin(&skin_path)?;
        self.tick()?;
        require(self.app.view.skin.is_some() && self.is_active(fixtures::REFERENCE), "skin surface lost the compiled preset")?;
        require(self.center_pixel()? == fixtures::LUT_RGBA, "skin layer is not opaque straight RGBA")?;
        let host = self.app.view.skin.as_ref().expect("skin installed");
        require((host.viewport_opacity() - 0.5).abs() < 0.01, "skin did not apply viewport opacity")?;
        require(!self.app.view.premultiplied() || (self.app.view.last_present_opacity() - 0.5).abs() < 0.01,
            "premultiplied skin did not apply opacity in Present")?;
        let language = yukines_desktop::i18n::current_code();
        yukines_desktop::i18n::set_language("zh")?;
        self.app.shortcut("SaveStateSlot3")?;
        self.app.update_and_present(false)?;
        self.app.save_screenshot(&self.dir.join("skin-tip.png"), false)?;
        self.app.command(ids::SHOW_INPUT)?;
        self.tick()?;
        require(self.center_pixel()? == fixtures::LUT_RGBA, "OSD changed the game's straight RGBA")?;
        self.app.save_screenshot(&self.dir.join("skin-viewport.png"), false)?;
        self.expire_tips()?;
        yukines_desktop::i18n::set_language(&language)?;
        let skin_window = self.app.owner();
        for hold in [false, false, true] {
            self.fullscreen_shortcut(true, !hold)?;
            require(self.app.fullscreen && self.app.view.render_target() == Some(self.app.normal.render_target()),
                "fullscreen pointer target is still the skin viewport")?;
            self.fullscreen_shortcut(!hold, true)?;
            require(!self.app.fullscreen && self.app.owner() == skin_window, "Fullscreen did not restore the skin")?;
        }
        self.app.command(ids::SKIN_NONE)?;
        self.app.command(ids::SHOW_INPUT)?;
        self.tick()?;
        require(self.app.view.skin.is_none() && self.is_active(fixtures::REFERENCE) && self.app.log.len() == log_index,
            "fullscreen or skin unload reloaded the same active shader")?;
        report.push("Repeated Alt+Enter with released and held Alt, normal and skin focus, OSD, viewport opacity and surface reuse passed.".into());
        Ok(())
    }

    fn scissor(&mut self, report: &mut Vec<String>) -> Result<(), String> {
        self.app.command(ids::SCALE_ITEM + 1)?;
        self.tick()?;
        let log_index = self.app.log.len();
        self.select(fixtures::RESIZE_SCISSOR);
        self.wait("first-frame validation failure", |p| p.app.log.len() > log_index)?;
        require(
            self.app.status.contains("first Slang frame") && self.is_active(fixtures::REFERENCE),
            &format!(
                "first-frame validation failure did not retain the previous preset (status={:?}, active_shader={:?})",
                self.app.status, self.app.view.display().active_shader(),
            ),
        )?;
        self.app.command(ids::SCALE_ITEM)?;
        self.app.command(ids::RELOAD_SLANG)?;
        self.wait("scissor fixture at 1x", |p| p.is_active(fixtures::RESIZE_SCISSOR))?;
        let renders = |p: &Self| p.app.view.counters.present_returns + p.app.view.counters.offscreen;
        let previous = renders(self);
        self.app.command(ids::SCALE_ITEM + 1)?;
        self.wait("2x viewport exceeding the fixture's 320px feedback target", |p| {
            let viewport = p.app.view.layout.output_rect;
            renders(p) > previous && viewport.w.max(viewport.h) > 320
        })?;
        require(
            self.is_active(fixtures::RESIZE_SCISSOR),
            &format!(
                "paused resize ran the temporal shader (status={:?}, active_shader={:?})",
                self.app.status, self.app.view.display().active_shader(),
            ),
        )?;
        self.step()?;
        let active_shader = self.app.view.display().active_shader();
        let viewport = self.app.view.layout.output_rect;
        require(
            self.app.status.contains("after resize") && active_shader == ShaderSource::None,
            &format!(
                "resize validation failure did not fall back cleanly (status={:?}, active_shader={active_shader:?}, viewport={}x{})",
                self.app.status, viewport.w, viewport.h,
            ),
        )?;
        report.push("First-frame and post-resize scissor validation failures were caught on the live device.".into());
        Ok(())
    }

    fn movie_history(&mut self, report: &mut Vec<String>) -> Result<(), String> {
        use yukines_desktop::ui::history_dialog as viewer;
        let path = self.dir.join("recorded.ymv");
        let record = path.clone();
        require(self.app.worker.call(move |engine| engine.start_movie(record, true, false))?.is_none(),
            "unexpected YMV warning")?;
        require(self.app.shortcut("LoadStateSlot10").is_err() && self.app.media().movie_recording,
            "loading an empty slot interrupted recording")?;
        let mut frames = Vec::new();
        for index in 0..8 {
            if index == 2 {
                self.app.command(ids::SOFT_RESET)?;
            }
            frames.push(self.step()?);
        }
        self.app.shortcut("ToggleMovieRecording")?;
        require(!self.app.build_snapshot(false).movie_active, "movie shortcut did not stop YMV recording")?;
        require(self.app.worker.call(move |engine| engine.start_movie(path, false, false))?.is_none(),
            "unexpected YMV warning")?;
        for original in &frames {
            require(self.step()?.pixels == original.pixels, "movie playback differed from recording")?;
        }
        require(!self.app.media().movie_playing && self.app.worker.pause.is_paused(),
            "playback did not stop at the last frame")?;
        let live = self.video();
        for commit in [false, true] {
            self.app.command(ids::HISTORY)?;
            let id = self.app.window_of_kind("History").ok_or("history did not open")?;
            let native = self.app.window_of(id).and_then(|w| w.native.as_ref()).ok_or("history window")?;
            require(native.move_trackbar(viewer::POSITION, 3), "history slider missing")?;
            self.tick()?;
            self.app.on_dialog_button(id, viewer::NEXT)?;
            require(matches!(self.app.window_of(id).map(|w| &w.window),
                Some(super::BusinessWindow::History(state)) if state.position() == 4),
                "slider + next did not land on frame four")?;
            if !commit {
                self.app.on_dialog_button(id, viewer::PLAY)?;
                let start = Instant::now();
                while matches!(self.app.window_of(id).map(|w| &w.window),
                    Some(super::BusinessWindow::History(state)) if state.playing)
                {
                    self.app.tick_history()?;
                    self.tick()?;
                    require(start.elapsed() < Duration::from_secs(5), "history playback stalled")?;
                }
                require(matches!(self.app.window_of(id).map(|w| &w.window),
                    Some(super::BusinessWindow::History(state)) if state.position() == state.total),
                    "history playback did not reach the final frame")?;
                // Restart at the beginning, then cancel with a preview pending.
                self.app.on_dialog_button(id, viewer::PLAY)?;
            }
            require(self.video() == live, "preview changed the live timeline")?;
            self.app.close_dialog(id, commit)?;
            if !commit {
                require(self.video() == live && self.app.worker.frame().pixels == frames[7].pixels,
                    "history cancel did not restore the live frame")?;
            }
        }
        self.app.worker.pause.set_bits(pause_bits::USER);
        self.app.worker.call(|_| Ok(()))?;
        require(self.video().1 > live.1, "takeover did not invalidate temporal feedback")?;
        report.push("Movie recording, replay, slider seek, single frame, preview playback, cancel and takeover passed.".into());
        let archive = self.dir.join("recorded.fm2.zip");
        let target = archive.clone();
        self.app.worker.call(move |engine| engine.start_movie(target, true, true))?;
        frames.clear();
        for _ in 0..8 {
            frames.push(self.step()?);
        }
        self.app.shortcut("ToggleMovieRecording")?;
        let bytes = fs::read(&archive).map_err(|e| e.to_string())?;
        require(bytes.starts_with(b"PK\x03\x04") && !self.dir.join("recorded.fm2").exists(),
            "compressed FM2 recording produced the wrong file")?;
        let replay = archive.clone();
        require(self.app.worker.call(move |engine| engine.start_movie(archive, false, false))?.is_none(),
            "unexpected compressed FM2 warning")?;
        for frame in frames {
            require(self.step()?.pixels == frame.pixels, "compressed FM2 replay differs")?;
        }
        require(!self.app.media().movie_playing && self.app.worker.pause.is_paused(),
            "compressed FM2 did not stop on the final frame")?;
        self.app.worker.call(move |engine| engine.start_movie(replay, false, false))?;
        self.app.shortcut("ToggleMovieRecording")?;
        require(!self.app.media().movie_playing, "movie shortcut did not stop FM2 playback")?;
        report.push("FM2 ZIP recording and direct replay matched on all eight frames.".into());
        Ok(())
    }

    fn timeline(&mut self, report: &mut Vec<String>) -> Result<(), String> {
        self.activate(fixtures::TEMPORAL)?;
        // Compare the shader output without transient reload or state tips.
        self.expire_tips()?;
        let paused = self.app.view.capture()?;
        for _ in 0..3 {
            self.tick()?;
        }
        require(self.app.view.capture()? == paused, "paused redraw advanced the temporal chain")?;
        let state = self.dir.join("temporal.state");
        self.app.state(Some(state.clone()), true)?;
        self.expire_tips()?;
        for _ in 0..13 {
            self.step()?;
        }
        require(self.app.view.capture()? != paused, "single-frame steps did not change the temporal effect")?;
        self.app.save_screenshot(&self.dir.join("temporal-advanced.png"), false)?;

        let (_, epoch, count) = self.video();
        self.app.worker.input.lock().expect("input").rewind = true;
        self.step()?;
        require(self.video().1 > epoch && self.video().2 < count, "entering rewind did not move back on a new video epoch")?;
        let epoch = self.video().1;
        self.app.worker.input.lock().expect("input").rewind = false;
        self.step()?;
        require(self.video().1 > epoch, "exiting rewind did not start a new video epoch")?;

        let epoch = self.video().1;
        self.app.state(Some(state.clone()), false)?;
        self.wait("temporal after read-state", |p| p.is_active(fixtures::TEMPORAL))?;
        require(self.video().1 > epoch, "load state did not invalidate the timeline")?;
        require(self.app.view.display().overlay_present(), "file load did not show a tip")?;
        self.expire_tips()?;
        require(self.app.view.capture()? == paused, "load state retained temporal feedback from later frames")?;

        // Soft reset and hard reset must not reload or rebuild the active shader.
        let epoch = self.video().1;
        let generation = self.app.view.display().shader_generation();
        self.app.command(ids::SOFT_RESET)?;
        self.tick()?;
        require(
            self.is_active(fixtures::TEMPORAL)
                && self.video().1 == epoch
                && self.app.view.display().shader_generation() == generation,
            "soft reset unnecessarily reloaded the active shader",
        )?;
        self.app.command(ids::HARD_RESET)?;
        self.tick()?;
        require(
            self.is_active(fixtures::TEMPORAL)
                && self.video().1 == epoch
                && self.app.view.display().shader_generation() == generation,
            "hard reset unnecessarily reloaded the active shader",
        )?;

        let id = self.open_parameters()?;
        self.type_parameter(id, 0, "1.0")?;
        self.click_dialog_button(id, dialog_ids::OK)?;
        let previous = self.app.view.display().shader_generation();
        self.app.state(Some(state), false)?;
        self.wait("temporal rebuild with a saved parameter", |p| {
            p.is_active(fixtures::TEMPORAL) && p.app.view.display().shader_generation() != previous
        })?;
        let restored = self.app.view.display().shader_parameter_editor()
            .ok_or("temporal preset lost its parameter editor")?;
        require(restored.values().get("POC_FEEDBACK_GAIN") == Some(&1.0),
            "temporal chain rebuild lost its saved parameter override")?;
        report.push("Temporal pause, single step, rewind entry/exit, load state and no-reload reset passed.".into());
        Ok(())
    }

    fn geometry_and_nsf(&mut self, nsf: PathBuf, report: &mut Vec<String>) -> Result<(), String> {
        self.activate(fixtures::CASE_SENSITIVE)?;
        let [upper, lower, _, _] = self.center_pixel()?;
        require(upper.abs_diff(64) <= 1 && lower.abs_diff(191) <= 1, "BLOOM and bloom did not stay independent")?;
        self.app.store.values.set("OverscanCrop", true);
        self.app.store.values.set("FlipHorizontal", true);
        self.app.store.values.set("Rotation", 90);
        self.activate(fixtures::SOURCE_SIZE)?;
        // The reset vector runs ROM initialization, which clears $0FFF.
        self.step()?;
        self.check_input_size(NES_SIZE)?;
        for (register, size) in [(4, (512, 480)), (0, NES_SIZE)] {
            self.app.worker.call(move |engine| {
                engine.app.host.system_ram_slice_mut()[0xFFF] = register;
                Ok(())
            })?;
            self.step()?;
            let actual = self.step()?.size;
            require(
                actual == size,
                &format!("VT369 did not publish the expected native size ($0FFF={register}, expected={size:?}, actual={actual:?})"),
            )?;
            self.check_input_size(size)?;
            self.app.save_screenshot(&self.dir.join(format!("vt369-{}.png", size.0)), false)?;
        }

        let crop = FrameCrop::from_overscan(NES_SIZE, [8, 8, 8, 9]);
        let (x, y) = self.client_point(&crop, (42, 73), 1);
        self.app.event(UiEvent::GameMouseDown { button: MouseBtn::Left, x, y })?;
        let (input, _) = self.app.router.update(&self.app.store.values, [None; 4], true);
        require(input.pointer == Some((42, 73)) && input.click, "transformed game pointer missed the requested NES pixel")?;
        self.app.event(UiEvent::GameMouseUp { button: MouseBtn::Left, x, y })?;

        self.app.open(nsf, false)?;
        self.app.worker.pause.set_bits(pause_bits::USER);
        self.app.worker.call(|_| Ok(()))?;
        self.tick()?;
        self.check_input_size(NES_SIZE)?;
        require(self.app.view.display().overlay_mode() == OverlayMode::Nsf, "NSF screen was not composed before Slang")?;
        self.app.worker.pause.clear_bits(pause_bits::USER);
        self.wait("NSF spectrum", |p| {
            p.app.worker.published.lock().expect("published frame").spectrum.iter()
                .any(|level| *level > 0.02)
        })?;
        self.app.save_screenshot(&self.dir.join("nsf-transformed.png"), false)?;
        self.wait("NSF previous-track restart threshold", |p| p.app.media().nsf_elapsed_ms >= 2_000)?;
        self.app.worker.pause.set_bits(pause_bits::USER);
        self.app.worker.call(|_| Ok(()))?;
        let initial = self.app.media();
        require(!initial.nsf_shuffle && !initial.nsf_repeat, "NSF playback modes did not default to off")?;
        require(initial.nsf_elapsed_ms >= 2_000, "NSF clock did not reach two seconds before pause")?;
        for (degrees, rotation) in [(90, 1), (180, 2), (270, 3)] {
            self.app.store.values.set("Rotation", degrees);
            self.app.apply_video();
            self.tick()?;
            self.check_input_size(NES_SIZE)?;
            for (button, shuffle, repeat) in [
                (nsf_screen::SHUFFLE, true, false),
                (nsf_screen::PREVIOUS, true, false),
                (nsf_screen::REPEAT, true, true),
                (nsf_screen::PREVIOUS, true, true),
                (nsf_screen::NEXT, true, true),
                (nsf_screen::SHUFFLE, false, true),
                (nsf_screen::REPEAT, false, false),
            ] {
                let before = self.app.media();
                let (left, top, w, h) = button;
                let (x, y) = self.client_point(&crop, (left + w / 2, top + h / 2), rotation);
                self.app.event(UiEvent::GameMouseDown { button: MouseBtn::Left, x, y })?;
                self.app.event(UiEvent::GameMouseUp { button: MouseBtn::Left, x, y })?;
                self.tick()?;
                let after = self.app.media();
                require(self.app.worker.pause.load() & pause_bits::USER != 0, "NSF controls cleared pause")?;
                require((after.nsf_shuffle, after.nsf_repeat) == (shuffle, repeat),
                    &format!("NSF mode mismatch after clicking {button:?} at {degrees} degrees"))?;
                if button == nsf_screen::PREVIOUS {
                    let (song, total) = before.song.ok_or("Missing NSF track")?;
                    let expected = if before.nsf_elapsed_ms >= 2_000 {
                        song
                    } else if song == 1 {
                        total
                    } else {
                        song - 1
                    };
                    require(after.song == Some((expected, total)) && after.nsf_elapsed_ms == 0,
                        "NSF Previous did not restart or step back according to the playback clock")?;
                } else if button == nsf_screen::NEXT {
                    let (song, total) = before.song.ok_or("Missing NSF track")?;
                    let next = if song == total { 1 } else { song + 1 };
                    require(after.song == Some((next, total)), "NSF Next did not advance with both modes on")?;
                } else {
                    require(after.song == before.song && after.nsf_elapsed_ms == before.nsf_elapsed_ms,
                        "NSF mode change moved the paused track or clock")?;
                    let saved = ConfigStore::open(self.dir.to_owned());
                    require(saved.issue().is_none() && saved.values.flag("NsfShuffle", false) == shuffle
                        && saved.values.flag("NsfRepeat", false) == repeat,
                        "NSF playback modes were not persisted")?;
                }
            }
        }
        report.push("Native VT369 size round-trip, Slang OriginalSize, rotated pointer, paused NSF transport and playback mode persistence passed.".into());
        Ok(())
    }

    fn check_input_size(&self, size: (u32, u32)) -> Result<(), String> {
        let crop = FrameCrop::from_overscan(size, [8, 8, 8, 9]);
        let (w, h) = if self.app.view.layout.rotation & 1 != 0 {
            (crop.height, crop.width)
        } else {
            (crop.width, crop.height)
        };
        let pixel = self.center_pixel()?;
        let channel = |size| (size as f32 * 255.0 / 1024.0).round() as u8;
        require(pixel[0].abs_diff(channel(w)) <= 1 && pixel[1].abs_diff(channel(h)) <= 1 && pixel[3] == 255,
            &format!("Slang OriginalSize was wrong for {w}×{h}: {pixel:?}"))
    }

    fn client_point(&self, crop: &FrameCrop, (x, y): (i32, i32), rotation: u32) -> (i32, i32) {
        let u = 1.0 - (f64::from(x) + 0.5 - f64::from(crop.x)) / f64::from(crop.width);
        let v = (f64::from(y) + 0.5 - f64::from(crop.y)) / f64::from(crop.height);
        let (u, v) = match rotation {
            1 => (1.0 - v, u),
            2 => (1.0 - u, 1.0 - v),
            3 => (v, 1.0 - u),
            _ => (u, v),
        };
        let rect = self.app.view.layout.output_rect;
        (rect.x + (u * f64::from(rect.w)) as i32, rect.y + (v * f64::from(rect.h)) as i32)
    }
}

fn require(ok: bool, message: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(message.to_owned()) }
}

fn write(path: &Path, bytes: impl AsRef<[u8]>) -> Result<(), String> {
    fs::write(path, bytes).map_err(|error| format!("{}: {error}", path.display()))
}

fn check_png(path: &Path, size: (u32, u32), rgba: &[u8]) -> Result<(), String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut reader = png::Decoder::new(file).read_info().map_err(|error| error.to_string())?;
    let mut bytes = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut bytes).map_err(|error| error.to_string())?;
    require((info.width, info.height) == size && &bytes[..info.buffer_size()] == rgba,
        &format!("PNG {} does not match the intended pixels", path.display()))
}

fn check_avi(path: &Path, frames: &[RgbaFrame]) -> Result<(), String> {
    let audit = strict_verify_avi_riff(path)?;
    require((audit.width, audit.height) == (512, 480)
        && audit.decoded_chunk_count as usize == frames.len(), "AVI size or recorded frame count changed")?;
    require(audit.audio.is_some() && audit.audio_frames > 0, "Muted playback lost the AVI audio stream")?;
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    let packets = movi_packets(&bytes, &audit, b"00dc")?;
    require(packets.len() == frames.len(), "Missing RGB24 packets in interleaved AVI")?;
    let frame_bytes = (audit.width * audit.height * 3) as usize;
    for (index, (frame, payload)) in frames.iter().zip(packets).enumerate() {
        let (src_w, src_h) = (frame.size.0 as usize, frame.size.1 as usize);
        let mut expected = Vec::with_capacity(frame_bytes);
        for y in (0..src_h * 2).rev() {
            let sy = y / 2;
            for x in 0..src_w * 2 {
                let sx = x / 2;
                let off = (sy * src_w + sx) * 4;
                expected.extend_from_slice(&[
                    frame.pixels[off + 2],
                    frame.pixels[off + 1],
                    frame.pixels[off],
                ]);
            }
        }
        require(payload == expected.as_slice(), &format!("2× AVI frame {} differs from 2× nearest-neighbor", index + 1))?;
    }
    Ok(())
}
