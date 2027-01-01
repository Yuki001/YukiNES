use crate::app_session::{palette, MediaStatus, PreparedMedia, RtaMediaInfo, MEDIA_FILTER};

#[path = "probe/slang.rs"]
pub(crate) mod slang_probe;
#[path = "history_window.rs"]
mod history_window;
use crate::desktop_view::DesktopView;
use crate::emu_thread::session_worker::{Engine, SessionWorker};
use crate::recording;
use crate::video::live_display::{Overlay, OverlayMode};
use crate::video::readback::OffscreenRecorder;
use crate::video::slang_display::SlangNotice;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use yukines_bridge::{TapeFormat, TapeStatus};
use yukines_desktop::config::{Config, ConfigStore, DataDirectory, ShaderSource};
use yukines_desktop::i18n::{self, t, tf};
use yukines_desktop::input::{claim_gamepads, slot_shortcut_target, InputRouter};
use yukines_desktop::osd::{self, OsdState};
use yukines_desktop::rta::history::RunHistory;
use yukines_desktop::rta::session::{RaceEvent, RaceEventKind, RaceSession};
use yukines_desktop::rta::splits::SplitPlan;
use yukines_desktop::rta::timer::{RtaTimer, SystemTimeSource};
use yukines_desktop::rta::timer_commands::{command_from_action, TimerCommand, TimerState, TimerTriggerSource};
use yukines_desktop::rta::timer_config::{ResetProtection, TimerConfig};
use yukines_desktop::rta::timer_display::{finish_summary_rows, timer_rows};
use yukines_desktop::skin::definition::LoadedSkin;
use yukines_desktop::skin::manager;
use yukines_desktop::ui::barcode_dialog::{self, BarcodeState};
use yukines_desktop::ui::cheat_finder as finder;
use yukines_desktop::ui::cheats_dialog::{ids as cheat_ids, CheatEditState, CheatsState};
use yukines_desktop::ui::color_dialog::{ids as color_ids, ColorTuningState};
use yukines_desktop::ui::dialogs::{PatchPicker, SessionAction, PATCH_SKIP};
use yukines_desktop::ui::dip_dialog::{self, DipState};
use yukines_desktop::ui::header_dialog::HeaderState;
use yukines_desktop::ui::input_dialog::{self, InputState};
use yukines_desktop::ui::log_dialog::{LogState, NsfState};
use yukines_desktop::ui::menus::{self, ids, MenuSnapshot, SkinEntry};
use yukines_desktop::ui::movie_dialog;
use yukines_desktop::ui::palette_dialog::PaletteState;
use yukines_desktop::ui::peripheral_guide::{self, PeripheralGuideState};
use yukines_desktop::ui::shader_parameters::ShaderParameterState;
use yukines_desktop::ui::settings::{self, SettingsState};
use yukines_desktop::ui::stereo_dialog::StereoState;
use yukines_native_ui::sdl_host::{SdlApp, SdlWindow, SdlWindowOptions};
use yukines_native_ui::sdl_input::{GamepadState, Gamepads};
use yukines_native_ui::host::{
    choose_file_in, choose_file_with_all_label, choose_folder, confirm, mouse_buttons, pump_once,
    set_keyboard_passthrough, show_notice, Dialog, DialogOptions, GameWindow, MenuBar,
    RawMouse, WindowEvents, WindowId,
};
use yukines_native_ui::graphics::RenderTarget;
use yukines_native_ui::{
    pause_bits, DialogModel, DialogSpec, DialogValue, PauseWakeHandle, UiEvent,
};

#[derive(Default)]
pub struct Startup {
    pub rom: Option<PathBuf>,
    pub tape: Option<PathBuf>,
    pub study_bios: Option<PathBuf>,
}

impl Startup {
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut start = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let slot = match arg.as_str() {
                "--studybox" => &mut start.tape,
                "--studybox-bios" => &mut start.study_bios,
                unknown if unknown.starts_with('-') => {
                    return Err(format!("Unknown option {unknown}"))
                }
                rom if start.rom.is_none() => {
                    start.rom = Some(rom.into());
                    continue;
                }
                rom => return Err(format!("Unexpected extra media path {rom}")),
            };
            let path = args
                .next()
                .filter(|value| !value.starts_with("--"))
                .ok_or_else(|| format!("{arg} needs a file path"))?;
            *slot = Some(path.into());
        }
        Ok(start)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum WindowPreset {
    // Startup or an explicit scale change may restore a maximized window.
    Requested,
    // Remember the preset separately from any subsequent manual resize.
    Applied((u32, u32)),
    // Reapply only after the user returns to an ordinary window.
    Restore,
}

struct Desktop {
    dialogs: Vec<OpenWindow>,
    view: DesktopView,
    normal: GameWindow,
    menu: MenuBar,
    snapshot: Arc<Mutex<MenuSnapshot>>,
    shader_popup_snapshot: Arc<Mutex<MenuSnapshot>>,
    worker: SessionWorker,
    store: ConfigStore,
    dir: PathBuf,
    bios_dir: PathBuf,
    // The renderer releases its targets first. Keep callbacks alive through window teardown.
    sdl_window: SdlWindow,
    window_events: WindowEvents,
    main_window: WindowId,
    tx: Sender<UiEvent>,
    skin: Option<LoadedSkin>,
    router: InputRouter,
    status: String,
    tips: osd::Tips,
    recorder: Option<OffscreenRecorder>,
    wav: bool,
    study_bios_override: Option<PathBuf>,
    fullscreen: bool,
    window_preset: WindowPreset,
    fps: f32,
    fps_frames: u64,
    fps_last: Instant,
    last_revision: u64,
    overlay_key: Option<u64>,
    osd_renderer: yukines_native_ui::text_layer::LayerRenderer,
    rta_banner_until: Option<Instant>,
    last_media_epoch: u64,
    last_timer_media_epoch: u64,
    rta_timer: RtaTimer<SystemTimeSource>,
    race_session: RaceSession,
    run_history: RunHistory,
    pending_race_events: Vec<RaceEvent>,
    timer_reset_armed_at: Option<Instant>,
    timer_media: Option<RtaMediaInfo>,
    last_rewind: bool,
    last_game_input_active: bool,
    gameplay_focus: bool,
    log: Vec<String>,
    next_dialog_id: u32,
    log_window: Option<u32>,
    cached_skins: Vec<SkinEntry>,
    cached_shaders: Vec<String>,
    cached_slots_used: [bool; 10],
    menu_dirty: bool,
    last_snapshot_refresh: Instant,
}

/// One open native business window plus its declarative view-model.
struct OpenWindow {
    id: u32,
    parent: Option<u32>,
    window: BusinessWindow,
    native: Option<Dialog>,
}

/// Native business windows share the same lifecycle contract.
#[allow(clippy::large_enum_variant)]
enum BusinessWindow {
    Settings(SettingsState),
    Input(InputState),
    Cheats(CheatsState),
    CheatEdit(CheatEditState),
    Palette(PaletteState),
    ColorTuning(ColorTuningState),
    Stereo(StereoState),
    Header(HeaderState),
    Patch(PatchPicker),
    Barcode(BarcodeState),
    DipSwitches(DipState),
    History(yukines_desktop::ui::history_dialog::Viewer),
    Movie(yukines_desktop::ui::movie_dialog::MovieWindow),
    TimerManager(yukines_desktop::ui::timer_manager::TimerManagerState),
    PeripheralGuide(PeripheralGuideState),
    Log(LogState),
    Nsf(NsfState),
    ShaderParameters(ShaderParameterState),
}

impl BusinessWindow {
    fn spec(&self) -> DialogSpec {
        match self {
            Self::Settings(state) => state.spec(),
            Self::Input(state) => state.spec(),
            Self::Cheats(state) => state.spec(),
            Self::CheatEdit(state) => state.spec(),
            Self::Palette(state) => state.spec(),
            Self::ColorTuning(state) => state.spec(),
            Self::Stereo(state) => state.spec(),
            Self::Header(state) => state.spec(),
            Self::Patch(state) => state.spec(),
            Self::Barcode(state) => state.spec(),
            Self::History(state) => state.spec(),
            Self::Movie(state) => state.spec(),
            Self::TimerManager(state) => state.spec(),
            Self::DipSwitches(state) => state.spec(),
            Self::PeripheralGuide(state) => state.spec(),
            Self::Log(state) => state.spec(),
            Self::Nsf(state) => state.spec(),
            Self::ShaderParameters(state) => state.spec(),
        }
    }

    fn model(&self) -> &DialogModel {
        match self {
            Self::Settings(state) => &state.model,
            Self::Input(state) => &state.model,
            Self::Cheats(state) => &state.model,
            Self::CheatEdit(state) => &state.model,
            Self::Palette(state) => &state.model,
            Self::ColorTuning(state) => &state.model,
            Self::Stereo(state) => &state.model,
            Self::Header(state) => &state.model,
            Self::Patch(state) => &state.model,
            Self::Barcode(state) => &state.model,
            Self::History(state) => &state.model,
            Self::Movie(state) => &state.model,
            Self::TimerManager(state) => &state.model,
            Self::DipSwitches(state) => &state.model,
            Self::PeripheralGuide(state) => &state.model,
            Self::Log(state) => &state.model,
            Self::Nsf(state) => &state.model,
            Self::ShaderParameters(state) => &state.model,
        }
    }

    fn is_dirty(&self) -> bool {
        match self {
            Self::Input(state) => state.is_dirty(),
            Self::Settings(state) => state.is_dirty(),
            _ => self.model().is_dirty(),
        }
    }

    fn apply_value(&mut self, id: u16, value: DialogValue) -> Vec<SessionAction> {
        match self {
            Self::Settings(state) => state.apply_value(id, value),
            Self::Input(state) => state.apply_value(id, value),
            Self::Cheats(state) => state.apply_value(id, value),
            Self::CheatEdit(state) => state.apply_value(id, value),
            Self::Palette(state) => state.apply_value(id, value),
            Self::ColorTuning(state) => state.apply_value(id, value),
            Self::Stereo(state) => state.apply_value(id, value),
            Self::Header(state) => state.apply_value(id, value),
            Self::Patch(state) => {
                state.model.set(id, value);
                Vec::new()
            }
            Self::Barcode(state) => {
                state.model.set(id, value);
                Vec::new()
            }
            Self::History(state) => {
                state.playing = false;
                state.seek(value.as_int().max(1) as usize);
                Vec::new()
            }
            Self::Movie(state) => {
                if state.model.set(id, value) {
                    state.after_value_change(id);
                }
                Vec::new()
            }
            Self::TimerManager(state) => state.apply_value(id, value),
            Self::DipSwitches(state) => {
                state.model.set(id, value);
                Vec::new()
            }
            Self::Log(state) => state.apply_value(id, value),
            Self::PeripheralGuide(_) => Vec::new(),
            Self::Nsf(state) => state.apply_value(id, value),
            Self::ShaderParameters(_) => Vec::new(),
        }
    }

    fn apply(&mut self) -> Result<Vec<SessionAction>, String> {
        match self {
            Self::Settings(state) => state.apply(),
            Self::Input(state) => state.apply(),
            Self::Cheats(state) => state.apply(),
            Self::CheatEdit(state) => state.apply(),
            Self::Palette(state) => state.apply(),
            Self::ColorTuning(state) => state.apply(),
            Self::Stereo(state) => state.apply(),
            Self::Header(state) => state.apply(),
            Self::Movie(_)
            | Self::Log(_)
            | Self::Patch(_)
            | Self::Barcode(_)
            | Self::DipSwitches(_)
            | Self::History(_)
            | Self::PeripheralGuide(_) => Ok(Vec::new()),
            Self::Nsf(state) => state.select(),
            Self::ShaderParameters(_) | Self::TimerManager(_) => Ok(Vec::new()),
        }
    }

    fn cancel(&mut self) -> Vec<SessionAction> {
        match self {
            Self::Settings(state) => state.cancel(),
            Self::Input(state) => state.cancel(),
            Self::Cheats(state) => state.cancel(),
            Self::CheatEdit(state) => state.cancel(),
            Self::Palette(state) => state.cancel(),
            Self::ColorTuning(state) => state.cancel(),
            Self::Stereo(state) => state.cancel(),
            Self::Header(state) => state.cancel(),
            Self::Movie(_)
            | Self::Log(_)
            | Self::Patch(_)
            | Self::Barcode(_)
            | Self::DipSwitches(_)
            | Self::History(_)
            | Self::PeripheralGuide(_) => Vec::new(),
            Self::Nsf(state) => state.cancel(),
            Self::ShaderParameters(_) | Self::TimerManager(_) => Vec::new(),
        }
    }

    fn is_modeless(&self) -> bool {
        matches!(self, Self::Log(_))
    }

    fn config(&self) -> Option<&Config> {
        match self {
            Self::Settings(state) => Some(&state.config),
            Self::Input(state) => Some(&state.config),
            Self::ColorTuning(state) => Some(&state.config),
            Self::Stereo(state) => Some(&state.config),
            _ => None,
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Settings(_) => "Settings",
            Self::Input(_) => "InputConfig",
            Self::Cheats(_) => "Cheats",
            Self::CheatEdit(_) => "CheatEdit",
            Self::Palette(_) => "PaletteEditor",
            Self::ColorTuning(_) => "ColorTuning",
            Self::Stereo(_) => "StereoSetup",
            Self::Header(_) => "HeaderEditor",
            Self::Patch(_) => "PatchPicker",
            Self::Barcode(_) => "BarcodeReader",
            Self::History(_) => "History",
            Self::Movie(state) => state.name(),
            Self::TimerManager(_) => "TimerManager",
            Self::DipSwitches(_) => "DipSwitches",
            Self::PeripheralGuide(_) => "PeripheralGuide",
            Self::Log(_) => "Log",
            Self::Nsf(_) => "NsfTrackList",
            Self::ShaderParameters(_) => "Shader Parameters",
        }
    }
}

// Keep servicing input between frames. A publication can end the wait
// immediately, including one that arrived during a slow present.
pub(crate) fn wait_for_video(
    sdl: &SdlApp,
    ready: &mut yukines_native_ui::system::VideoWaiter,
    playing: bool,
) -> bool {
    if playing {
        if let Some(woke) = ready.wait(Duration::from_micros(1500)) {
            return woke;
        }
    }
    sdl.delay_precise(2_000_000);
    false
}

pub fn run(start: Startup) -> Result<(), String> {
    let installation = yukines_desktop::installation::Installation::current()?;
    let bios_dir = installation.bios_directory();
    let dir = installation.data;
    let sdl = SdlApp::init()?;
    let mut gamepads = Gamepads::open().ok();
    let (mut app, rx) = create_desktop(&sdl, start, dir, bios_dir)?;
    let mut video_ready = app.worker.video_notifications()?;
    let mut events = Vec::new();
    let mut running = true;
    let mut raw_mouse = RawMouse::default();
    let mut keyboard_device = None;
    sdl.run_loop(|| {
        if app.menu_dirty || app.last_snapshot_refresh.elapsed() >= Duration::from_millis(250) {
            app.refresh_menu_snapshot(false);
        }
        events.clear();
        let active_dialog = app
            .dialogs
            .last()
            .and_then(|window| window.native.as_ref())
            .map(Dialog::window);
        let media = app.media();
        let toggles = (app.router.fast_toggle, app.router.slow_toggle);
        if keyboard_device != media.keyboard_device {
            app.router.set_keyboard_connected(false);
            keyboard_device = media.keyboard_device;
        }
        app.router.set_keyboard_connected(keyboard_device.is_some());
        set_keyboard_passthrough(app.router.keyboard_passthrough());
        app.refresh_attached_devices(&media);
        if let Err(error) = raw_mouse.set_enabled(media.has_mouse) {
            app.status = error;
        }
        pump_once(&sdl, active_dialog, &mut events);
        events.extend(rx.try_iter());
        let mut audio_device_changed = false;
        let mut handled_skin_menu = false;
        for event in events.drain(..) {
            if event == UiEvent::AudioDeviceChanged {
                audio_device_changed = true;
                continue;
            }
            if matches!(event, UiEvent::SkinMenuRequested { .. }) {
                if handled_skin_menu {
                    continue;
                }
                handled_skin_menu = true;
            }
            match app.event(event) {
                Ok(false) => running = false,
                Ok(true) => {}
                Err(error) => {
                    app.status = error.clone();
                    if app.tips.current(std::time::Instant::now()).is_none() {
                        app.tips.error(error);
                    }
                }
            }
        }
        if !running {
            return false;
        }
        if audio_device_changed
            && app.store.values.flag("EnableAudio", true)
            && app.media().path.is_some()
        {
            if let Err(error) = app.worker.call(Engine::restart_audio) {
                app.status = error;
            }
        }
        let pads = gamepads.as_mut().map_or_else(Vec::new, |devices| {
            devices.sample(app.store.values.number("JoystickDeadZone", 0.35))
        });
        app.capture_gamepad(&pads);
        let media = app.media();
        let four_players = if media.path.is_some() {
            media.four_players
        } else {
            matches!(app.store.values.int("ControllerMode", 0), 2 | 3)
        };
        let (pads, changed) = claim_gamepads(&mut app.store.values, &pads, four_players);
        if changed {
            app.save_preferences();
        }
        let focused = app.owner().has_foreground();
        let mut aim = None;
        if !focused {
            app.router.clear();
        } else if let Some(target) = app.view.render_target() {
            if let Some(((x, y), down)) = target.pointer() {
                app.router.pointer = app.view.pointer(x, y);
                if media.has_light_gun && !media.movie_playing {
                    aim = osd::Crosshair::at(app.store.values.crosshair_style(), &app.view.layout, x, y);
                }
                app.router.click &= down;
            }
        }
        use yukines_bridge::ExpansionDevice::{CityPatrolmanLightgun, Pachinko};
        if focused && (media.has_mouse || matches!(media.expansion_device, Some(CityPatrolmanLightgun | Pachinko)))
        {
            app.router.mouse_buttons = mouse_buttons();
        }
        app.router.set_peripherals(media.expansion_device, media.snes_ports);
        let gameplay_focus = focused
            && app.worker.pause.load()
                & (pause_bits::MENU | pause_bits::MODAL | pause_bits::SIZEMOVE)
                == 0;
        app.gameplay_focus = gameplay_focus;
        let crosshair = aim.filter(|_| gameplay_focus);
        let aim_changed = app.view.crosshair != crosshair;
        app.view.crosshair = crosshair;
        RenderTarget::hide_cursor_over(
            app.view.render_target().filter(|_| crosshair.is_some()),
        );
        let (mut input, actions) = app.router.update_with_ports(
            &app.store.values,
            media.port_settings(&app.store.values),
            pads,
            gameplay_focus,
        );
        input.background = !focused;
        if input.rewind && !app.last_rewind {
            app.record_race_event(RaceEventKind::Rewind, TimerTriggerSource::Keyboard, None);
        }
        app.last_rewind = input.rewind;
        app.worker.set_input(input, gameplay_focus && media.has_mouse);
        let toggles_now = (app.router.fast_toggle, app.router.slow_toggle);
        if toggles_now != toggles {
            if app.router.fast_toggle {
                app.show_tip("status.fast");
            } else if app.router.slow_toggle {
                let speed = settings::speed_percent(app.store.values.slow_speed_permille());
                app.tips.show(app.tip_text("status.slow", &[("speed", &speed)]));
            } else {
                app.show_tip("tip.speed_normal");
            }
        }
        app.menu_dirty |= toggles_now != toggles;
        for action in actions {
            if let Err(error) = app.shortcut(action) {
                app.status = error.clone();
                if app.tips.current(std::time::Instant::now()).is_none() {
                    app.tips.error(error);
                }
            }
        }
        if let Some(recorder) = &mut app.recorder {
            if let Err(error) = recording::pump(&app.worker, recorder) {
                let _ = app.stop_avi();
                app.error_tip("tip.avi_failed");
                app.status = error;
            }
        }
        if let Err(error) = app.tick_history() {
            app.status = error;
        }
        if let Err(error) = app.update_and_present(aim_changed) {
            app.status = error;
        }
        app.update_status();
        // Uncapped fast-forward must not be throttled by the UI event pump.
        if !(input.fast && app.store.values.int("FastForwardSpeed", 0) == 0) {
            if let Some(delay) = app.history_playback_delay() {
                if !delay.is_zero() {
                    sdl.delay_precise(delay.min(Duration::from_millis(2)).as_nanos() as u64);
                }
            } else {
                let playing = media.path.is_some() && !app.worker.pause.is_paused();
                wait_for_video(&sdl, &mut video_ready, playing);
            }
        }
        true
    });
    set_keyboard_passthrough(false);
    app.stop_recordings()
}

fn create_desktop(
    sdl: &SdlApp, start: Startup, dir: PathBuf, bios_dir: PathBuf,
) -> Result<(Desktop, mpsc::Receiver<UiEvent>), String> {
    let mut store = ConfigStore::open(dir.clone());
    i18n::set_locales_dir(Some(dir.join("Locales")));
    let available_languages = i18n::available_languages();
    let (startup_lang, first_run_lang) =
        i18n::resolve_startup_language(&mut store.values, &available_languages);
    let _ = i18n::set_language(&startup_lang);
    if first_run_lang && store.issue().is_none() {
        let _ = store.save();
    }
    let window = SdlWindow::create(
        sdl,
        SdlWindowOptions {
            title: "YukiNES",
            width: 720,
            height: 560,
            resizable: true,
            hidden: true,
            transparent: false,
            borderless: false,
        },
    )?;
    let main_window = window.window()?;
    window.set_always_on_top(store.values.always_on_top())?;
    let (tx, rx) = mpsc::channel();
    let pause = PauseWakeHandle::new();

    let initial_skins = manager::available_skins();
    let initial_shaders =
        crate::video::shader_lib::discover_display_presets(&shader_dir_or_default());
    let snapshot = Arc::new(Mutex::new(MenuSnapshot::default()));
    let mut menu_snapshot = MenuSnapshot::default();
    fill_config_snapshot(
        &mut menu_snapshot,
        &store.values,
        &initial_skins,
        &initial_shaders,
        available_languages,
    );
    if let Ok(mut guard) = snapshot.lock() {
        *guard = menu_snapshot.clone();
    }
    let menu = MenuBar::application(
        &menus::build_menu(&menu_snapshot, false),
        menus::SYSTEM_COMMANDS,
    )?;
    let shader_popup_snapshot = Arc::new(Mutex::new(menu_snapshot));
    let callback_handle = menu.handle();
    let callback_snapshot = Arc::clone(&snapshot);
    let callback_shader_popup = Arc::clone(&shader_popup_snapshot);
    let window_events = WindowEvents::install(
        main_window,
        pause.clone(),
        tx.clone(),
        &menu,
        Some(Box::new(move |popup| {
            let Ok(mut snapshot) = callback_snapshot.lock() else {
                return;
            };
            // Discover skins/shaders from disk on demand when opening those popups rather than
            // polling the filesystem every frame in the main loop.
            match callback_handle.popup_id(popup) {
                Some(ids::SKIN_ROOT) => {
                    snapshot.skins = manager::available_skins();
                }
                Some(ids::SHADER) => {
                    snapshot.shader_presets =
                        crate::video::shader_lib::discover_display_presets(&shader_dir_or_default());
                }
                Some(ids::LANGUAGE) => {
                    snapshot.languages = i18n::available_languages()
                        .into_iter()
                        .map(|lang| (lang.code, lang.name))
                        .collect();
                    snapshot.active_language = i18n::current_code();
                }
                _ => {}
            }
            if menus::apply_snapshot(&snapshot, &callback_handle, popup).is_ok()
                && callback_handle.popup_id(popup) == Some(ids::SHADER)
            {
                *callback_shader_popup.lock().expect("shader popup snapshot") = snapshot.clone();
            }
        })),
    )?;
    let normal = GameWindow::attach(main_window, &menu, tx.clone())?;
    let worker = SessionWorker::start(pause, false, &dir)?;
    let history_path = RunHistory::path_in(&dir);
    let mut app = Desktop {
        view: DesktopView::new()?,
        normal,
        menu,
        snapshot,
        shader_popup_snapshot,
        worker,
        store,
        dir,
        bios_dir,
        sdl_window: window,
        main_window,
        tx,
        skin: None,
        router: InputRouter::default(),
        status: String::new(),
        tips: osd::Tips::default(),
        recorder: None,
        wav: false,
        study_bios_override: start.study_bios,
        fullscreen: false,
        window_preset: WindowPreset::Requested,
        fps: 0.0,
        fps_frames: 0,
        fps_last: Instant::now(),
        last_revision: 0,
        overlay_key: None,
        osd_renderer: Default::default(),
        rta_banner_until: None,
        last_media_epoch: 0,
        last_timer_media_epoch: 0,
        rta_timer: RtaTimer::default(),
        race_session: RaceSession::default(),
        run_history: RunHistory::load(&history_path),
        pending_race_events: Vec::new(),
        timer_reset_armed_at: None,
        timer_media: None,
        last_rewind: false,
        last_game_input_active: false,
        gameplay_focus: false,
        log: Vec::new(),
        dialogs: Vec::new(),
        next_dialog_id: 1,
        log_window: None,
        cached_skins: initial_skins,
        cached_shaders: initial_shaders,
        cached_slots_used: [false; 10],
        menu_dirty: true,
        last_snapshot_refresh: Instant::now(),
        window_events,
    };
    app.apply_timer_config();
    app.show_normal()?;
    app.update_status();
    if let Some(issue) = app.store.issue() {
        show_notice(main_window, &t("dialog.notice.preferences_title"), issue);
    }
    let skin = app.store.values.text("SkinPath", "").to_owned();
    if !skin.is_empty() {
        if let Err(error) = app.show_skin(Path::new(&skin)) {
            app.status = error;
        }
    }
    let initial = match (start.rom, start.tape) {
        (Some(rom), tape) => app.begin_open(rom, false, tape),
        (None, Some(tape)) => app.open(tape, false),
        (None, None) => match app.study_bios_override.clone() {
            Some(bios) => app.open(bios, true),
            None => Ok(()),
        },
    };
    if let Err(error) = initial {
        app.status = error;
    }

    Ok((app, rx))
}

fn fill_config_snapshot(
    snapshot: &mut MenuSnapshot,
    cfg: &Config,
    skins: &[SkinEntry],
    shaders: &[String],
    languages: Vec<i18n::LanguageInfo>,
) {
    snapshot.set_recording_shortcuts(cfg);
    snapshot.scale = cfg.window_scale();
    snapshot.always_on_top = cfg.always_on_top();
    snapshot.composite_mode = cfg.text("CompositeVideo", "Off").to_string();
    snapshot.composite_merge_fields = cfg.flag("CompositeMergeFields", false);
    snapshot.show_fps = cfg.flag("ShowFpsOsd", false);
    snapshot.show_input = cfg.flag("ShowInputOsd", false);
    snapshot.show_frame_counter = cfg.flag("ShowFrameCounterOsd", false);
    snapshot.show_lag_counter = cfg.flag("ShowLagCounterOsd", false);
    snapshot.show_movie_status = cfg.flag("ShowMovieStatusOsd", false);
    snapshot.rta_mode = cfg.flag("RtaMode", false);
    snapshot.rta_timer_enabled = cfg.flag("RtaTimerEnabled", false);
    snapshot.input_players = cfg.int("InputHudPlayers", 1).clamp(1, 4) as u8;
    snapshot.vsync = cfg.flag("VideoVSync", false);
    snapshot.slot = cfg.int("StateSlot", 0).clamp(0, 9) as u8;
    snapshot.skins = skins.to_vec();
    snapshot.shader_presets = shaders.to_vec();
    snapshot.shader = cfg.effective_shader(None).builtin_name().unwrap_or_default().to_owned();
    snapshot.recent_presets = cfg.recent_presets();
    snapshot.palette = cfg.text("PaletteName", "Default").to_string();
    snapshot.languages = languages
        .into_iter()
        .map(|lang| (lang.code, lang.name))
        .collect();
    snapshot.active_language = i18n::current_code();
}

fn shader_dir_or_default() -> PathBuf {
    crate::video::shader_lib::locate_shaders_dir().unwrap_or_else(|_| PathBuf::from("."))
}

impl Desktop {
    fn apply_timer_config(&mut self) {
        let cfg = &self.store.values;
        self.rta_timer.set_config(TimerConfig::from_config(cfg));
        let json = cfg.text("RtaTimerSplitPlanJson", "");
        self.rta_timer.set_split_plan(SplitPlan::from_json(json).unwrap_or_default());
    }

    fn published_frame_count(&self) -> u64 {
        self.worker
            .published
            .lock()
            .expect("published frame poisoned")
            .frame_count
    }

    fn record_race_event(
        &mut self,
        kind: RaceEventKind,
        source: TimerTriggerSource,
        detail: Option<String>,
    ) {
        let frame = self.published_frame_count();
        let event = self.race_session.record(kind, source, frame, detail);
        self.pending_race_events.push(event);
    }

    /// All timer shortcuts and menu actions funnel through this single command
    /// entry so keyboard, gamepad and future automatic rules share one path.
    fn timer_command(
        &mut self,
        command: TimerCommand,
        source: TimerTriggerSource,
    ) -> Result<(), String> {
        let media = self.media();
        if !self.rta_timer.config().enabled || media.path.is_none() || media.song.is_some() {
            return Ok(());
        }
        if command == TimerCommand::Reset {
            let protection = self.rta_timer.config().reset_protection;
            if protection != ResetProtection::Immediate {
                let now = Instant::now();
                let armed = self
                    .timer_reset_armed_at
                    .is_some_and(|at| now.duration_since(at) <= Duration::from_secs(3));
                if !armed {
                    self.timer_reset_armed_at = Some(now);
                    self.tips.show(t("tip.rta.timer_reset_confirm"));
                    return Ok(());
                }
                self.timer_reset_armed_at = None;
            }
        }
        self.rta_timer.execute(command, source);
        self.collect_timer_run(false)?;
        self.update_status();
        Ok(())
    }

    fn collect_timer_run(&mut self, media_changed: bool) -> Result<(), String> {
        let Some(record) = self.race_session.take_run(
            &mut self.rta_timer,
            self.timer_media.as_ref(),
            media_changed,
        ) else {
            return Ok(());
        };
        let show_summary = record.completed && self.rta_timer.config().show_end_summary;
        let anomalies = record.anomalies.join(", ");
        let mut snapshot = self.rta_timer.snapshot();
        snapshot.is_pb = self.run_history.add(record);
        self.race_session.finish();
        if let Err(error) = self.run_history.save(&RunHistory::path_in(&self.dir)) {
            self.tips.error(error.clone());
            return Err(error);
        }
        if show_summary {
            self.tips.show(finish_summary_rows(&snapshot, &anomalies).join(" | "));
        }
        Ok(())
    }

    fn sync_rta_timer(&mut self, snapshot: &crate::desktop_view::PresentSnapshot) -> Result<(), String> {
        let rta_mode = self.store.values.flag("RtaMode", false);
        let crc32 = snapshot.media.rta.as_ref().and_then(|info| info.crc32);
        let pal_or_dendy = snapshot
            .media
            .rta
            .as_ref()
            .and_then(|info| info.region.as_deref())
            .is_some_and(|region| matches!(region, "Pal" | "Dendy"));
        let previous_crc = self.timer_media.as_ref().and_then(|info| info.crc32);
        if crc32 != previous_crc || snapshot.media_epoch != self.last_timer_media_epoch {
            // The outgoing attempt still owns its old identity and frame rate.
            let saved = self.collect_timer_run(true);
            self.last_timer_media_epoch = snapshot.media_epoch;
            self.timer_media = snapshot.media.rta.clone();
            self.timer_reset_armed_at = None;
            self.last_game_input_active = false;
            self.rta_timer.execute(TimerCommand::Reset, TimerTriggerSource::System);
            let reset = self.pending_race_events.iter().any(|event| {
                matches!(event.kind, RaceEventKind::SoftReset | RaceEventKind::HardReset)
            });
            if crc32 != previous_crc {
                self.pending_race_events.clear();
                if let Some(crc) = crc32 {
                    self.race_session.start(Some(format!("{crc:08X}")), snapshot.frame_count);
                    self.record_race_event(RaceEventKind::RomLoaded, TimerTriggerSource::System, None);
                } else {
                    self.record_race_event(RaceEventKind::RomClosed, TimerTriggerSource::System, None);
                }
            } else if crc32.is_some() && !reset {
                self.record_race_event(RaceEventKind::PowerCycle, TimerTriggerSource::System, None);
            }
            saved?;
        }
        self.rta_timer.set_media_context(rta_mode, crc32, pal_or_dendy);
        if !self.rta_timer.config().enabled {
            self.pending_race_events.clear();
            return Ok(());
        }
        let input_active = self.gameplay_focus && snapshot.active_pads.iter().any(|pad| *pad != 0);
        if input_active && !self.last_game_input_active && self.rta_timer.state() == TimerState::Idle {
            self.record_race_event(RaceEventKind::FirstInput, TimerTriggerSource::System, None);
        }
        self.last_game_input_active = input_active;
        let events = std::mem::take(&mut self.pending_race_events);
        if !events.is_empty() {
            self.rta_timer.tick(&events);
        }
        self.rta_timer
            .on_emulator_frame(snapshot.frame_count, snapshot.lag_count);
        self.rta_timer.tick(&[]);
        self.rta_timer.set_anomaly_count(self.race_session.anomaly_count());
        // Keep the previous best for comparison while showing a finished run.
        if self.rta_timer.state() == TimerState::Finished {
            return self.collect_timer_run(false);
        }
        let method = self.rta_timer.config().timing_method;
        let category = yukines_desktop::rta::splits::RunCategory {
            rom_crc32: crc32,
            rta_mode,
            timing_method: method,
            practice: !rta_mode,
        };
        let pb = self
            .run_history
            .personal_best(&category)
            .map(|best| best.time_for(method));
        self.rta_timer.set_personal_best(pb);
        self.collect_timer_run(false)
    }

    fn clear_overlay(&mut self) -> Result<(), String> {
        self.overlay_key = None;
        self.osd_renderer = Default::default();
        self.view.set_overlay(None)
    }

    fn update_and_present(&mut self, repeat: bool) -> Result<(), String> {
        let snapshot = self.view.snapshot_published(&self.worker);
        self.sync_rta_timer(&snapshot)?;
        let overlay = self.update_overlay_from(&snapshot);
        if overlay.is_err() {
            let _ = self.clear_overlay();
        }
        let previous = self.view.display().shader_generation();
        if self.view.present_snapshot(snapshot, repeat || overlay.is_err())? {
            self.resize_normal_client()?;
        }
        self.sync_shader_activation(previous);
        self.handle_shader_notice();
        overlay
    }

    fn show_popup(&mut self, x: i32, y: i32) -> Result<bool, String> {
        self.clear_input();
        RenderTarget::hide_cursor_over(None);
        let snapshot = self.build_snapshot(true);
        let spec = menus::build_menu(&snapshot, true);
        if let Some(id) = self.owner().popup(x, y, &spec, Some(&self.worker.pause))? {
            if id == ids::EXIT || id == ids::SKIN_EXIT {
                return Ok(!self.can_discard_floppy()? || !self.stop_data_recorder()?);
            }
            self.dispatch_menu(id, snapshot.shader_selection(id))?;
            self.menu_dirty = true;
        }
        Ok(true)
    }

    fn event(&mut self, event: UiEvent) -> Result<bool, String> {
        match event {
            UiEvent::QuitRequested | UiEvent::CloseRequested | UiEvent::MenuCommand(ids::EXIT) => {
                return Ok(!self.can_discard_floppy()? || !self.stop_data_recorder()?);
            }
            UiEvent::OpenFile(path) => {
                // An earlier event in this batch may have opened a modal picker.
                if self.worker.pause.load() & pause_bits::MODAL == 0
                    && self.dialogs.iter().all(|d| d.window.is_modeless())
                {
                    self.begin_open(path, false, None)?;
                }
            }
            UiEvent::MenuCommand(id) => {
                if id == ids::SKIN_EXIT {
                    return Ok(!self.can_discard_floppy()? || !self.stop_data_recorder()?);
                }
                let selection = self.shader_popup_snapshot.lock()
                    .expect("shader popup snapshot").shader_selection(id);
                self.dispatch_menu(id, selection)?;
                self.menu_dirty = true;
            }
            UiEvent::SkinMenuRequested { client_x, client_y } if !self.fullscreen => {
                return self.show_popup(client_x, client_y);
            }
            UiEvent::GameMouseUp {
                button: yukines_native_ui::MouseBtn::Right,
                x,
                y,
            } if self.fullscreen => {
                let (x, y) = self.normal.game_to_client(x, y);
                return self.show_popup(x, y);
            }
            UiEvent::WindowExposed => self.update_and_present(true)?,
            UiEvent::SkinScaleChanged if self.skin.is_some() && !self.fullscreen => {
                self.apply_skin_visuals()?;
            }
            UiEvent::WindowResized { .. } | UiEvent::DpiChanged { .. }
                if self.skin.is_none() || self.fullscreen =>
            {
                if !self.fullscreen
                    && (self.sdl_window.is_maximized() || matches!(event, UiEvent::DpiChanged { .. }))
                {
                    self.remember_window_preset();
                }
                let (rect, _) = self.normal.sync_layout();
                self.view.resize(
                    rect.w as u32,
                    rect.h as u32,
                    self.store.values.flag("VideoVSync", false),
                )?;
                self.apply_video();
            }
            UiEvent::MenuOpened | UiEvent::SizeMoveEntered => self.clear_input(),
            UiEvent::MenuClosed | UiEvent::SizeMoveExited => {}
            UiEvent::FocusLost if !self.owner().has_foreground() => {
                self.clear_input();
                if self.store.values.flag("PauseInBackground", false) {
                    self.worker.pause.set_bits(pause_bits::BACKGROUND);
                }
            }
            UiEvent::FocusGained => self.worker.pause.clear_bits(pause_bits::BACKGROUND),
            UiEvent::LogicalKey {
                keycode,
                modifiers,
                down,
                repeat,
            } if (!down || !repeat)
                && self.worker.pause.load()
                    & (pause_bits::MENU | pause_bits::MODAL | pause_bits::SIZEMOVE) == 0 => {
                self.router.window_key(keycode, modifiers, down, self.fullscreen);
                self.menu_dirty = true;
            }
            UiEvent::GameMouseDelta { dx, dy } => self.router.move_mouse(dx, dy),
            UiEvent::GameMouseMove { x, y } => self.router.pointer = self.view.pointer(x, y),
            UiEvent::GameMouseDown {
                button: yukines_native_ui::MouseBtn::Left,
                x,
                y,
            } => {
                let mapped = self.view.pointer(x, y);
                let media = self.media();
                if media.song.is_some() && self.handle_nsf_click(mapped)? {
                    // The click was consumed by the NSF transport.
                } else {
                    self.router.pointer = mapped;
                    self.router.click = true;
                }
            }
            UiEvent::GameMouseUp {
                button: yukines_native_ui::MouseBtn::Left,
                x,
                y,
            } => {
                self.router.pointer = self.view.pointer(x, y);
                self.router.click = false;
            }
            UiEvent::DialogValueChanged {
                dialog_id,
                control_id,
                value,
            } => self.on_dialog_value(dialog_id, control_id, value)?,
            UiEvent::DialogButtonClicked {
                dialog_id,
                control_id,
            } => self.on_dialog_button(dialog_id, control_id)?,
            UiEvent::DialogClosed {
                dialog_id,
                accepted,
            } => self.close_dialog(dialog_id, accepted)?,
            _ => {}
        }
        Ok(true)
    }

    fn clear_input(&mut self) {
        self.router.clear();
        self.worker.set_input(Default::default(), false);
    }

    // -----------------------------------------------------------------
    // Native business windows (M4)
    // -----------------------------------------------------------------

    fn window_index(&self, id: u32) -> Option<usize> {
        self.dialogs.iter().position(|window| window.id == id)
    }

    fn window_of(&self, id: u32) -> Option<&OpenWindow> {
        self.window_index(id).map(|index| &self.dialogs[index])
    }

    fn dialog_window(&self, id: u32) -> Option<WindowId> {
        self.window_of(id)
            .and_then(|window| window.native.as_ref())
            .map(Dialog::window)
    }

    fn window_of_kind(&self, name: &str) -> Option<u32> {
        self.dialogs
            .iter()
            .find(|window| window.window.name() == name)
            .map(|window| window.id)
    }

    fn window_mut(&mut self, id: u32) -> Option<&mut OpenWindow> {
        let index = self.window_index(id)?;
        self.dialogs.get_mut(index)
    }

    fn capture_gamepad(&mut self, devices: &[GamepadState]) {
        let Some(pad) = devices.iter().find(|pad| pad.pressed_bindings != 0) else {
            return;
        };
        for window in self.dialogs.iter_mut().rev() {
            let Some(native) = &window.native else { continue };
            if !native.window().has_foreground() {
                continue;
            }
            if let Some(control) = native.active_gamepad_capture() {
                match &mut window.window {
                    BusinessWindow::Input(state) => state.bind_gamepad(control, pad, devices),
                    BusinessWindow::Settings(state) => {
                        let button = i64::from(pad.pressed_bindings.trailing_zeros());
                        state.apply_value(control, DialogValue::Int(button));
                    }
                    _ => continue,
                }
                native.write_values(window.window.model());
                native.set_apply_enabled(window.window.is_dirty());
                break;
            }
        }
    }

    fn sync_parent_settings(&mut self, parent: Option<u32>) -> Result<(), String> {
        if let Some(index) = parent.and_then(|id| self.window_index(id)) {
            let effective = self.media().effective(&self.store.values, None);
            if let BusinessWindow::Settings(state) = &mut self.dialogs[index].window {
                state.adopt_child_config(&effective);
                self.sync_native(self.dialogs[index].id)?;
            }
        }
        Ok(())
    }

    /// Opens a business window. `parent` is the id of the dialog that owns it.
    fn open_window(
        &mut self,
        window: BusinessWindow,
        parent: Option<u32>,
        modeless: bool,
    ) -> Result<u32, String> {
        let id = self.next_dialog_id;
        self.next_dialog_id += 1;
        let spec = window.spec();
        let name = window.name();
        // Keep the simulation running while adjusting temporal presets.
        let pause = (!modeless && !matches!(window, BusinessWindow::ShaderParameters(_)))
            .then(|| self.worker.pause.clone());
        let owner = parent
            .and_then(|parent_id| self.dialog_window(parent_id))
            .unwrap_or_else(|| self.owner());
        let extra: Vec<WindowId> = if !modeless && self.skin.is_some() && !self.fullscreen {
            vec![self.main_window]
        } else {
            Vec::new()
        };
        let native = Dialog::show(
            id, owner, &extra, &spec, pause,
            DialogOptions {
                modeless,
                clear_modal_on_drop: !modeless && parent.is_none(),
                ..Default::default()
            },
            self.tx.clone(),
        )?;
        native.write_values(window.model());
        if let BusinessWindow::Settings(state) = &window {
            state.show_timer_swatches(&native);
        }
        native.set_apply_enabled(false);
        self.dialogs.push(OpenWindow {
            id,
            parent,
            window,
            native: Some(native),
        });
        self.log(format!("Opened {name} window"));
        Ok(id)
    }

    fn refresh_attached_devices(&mut self, media: &MediaStatus) {
        for dialog in &mut self.dialogs {
            if let BusinessWindow::Settings(state) = &mut dialog.window {
                let current = settings::AttachedDevices::active(media, self.router.keyboard_passthrough());
                if state.attached != current {
                    state.attached = current;
                    if let Some(native) = &dialog.native {
                        for (i, value) in current.values().into_iter().enumerate() {
                            native.set_control_text(settings::ids::ATTACHED_BASE + i as u16, &value);
                        }
                    }
                }
            }
        }
    }

    fn open_settings(&mut self, tab: usize) -> Result<(), String> {
        if let Some(existing) = self.window_of_kind("Settings") {
            if let Some(native) = self
                .window_index(existing)
                .and_then(|index| self.dialogs[index].native.as_ref())
            {
                native.select_tab(tab);
            }
            return Ok(());
        }
        let media = self.media();
        let stem = media
            .path
            .as_deref()
            .filter(|_| media.has_game_profile())
            .and_then(Path::file_stem)
            .and_then(|stem| stem.to_str())
            .map(str::to_owned);
        let mut state = SettingsState::new(
            &media.effective(&self.store.values, None),
            self.aspect_locked(),
            stem,
            &self.dir,
        );
        state.attached = settings::AttachedDevices::active(&media, self.router.keyboard_passthrough());
        if let Some(id) = self.skin_id() {
            state.edit_skin_shader(id);
        }
        let locked = state.aspect_locked;
        let id = self.open_window(BusinessWindow::Settings(state), None, false)?;
        if let Some(native) = self
            .window_index(id)
            .and_then(|index| self.dialogs[index].native.as_ref())
        {
            native.select_tab(tab.min(native.tab_count().saturating_sub(1)));
            native.set_control_enabled(settings::ids::ASPECT, !locked);
        }
        Ok(())
    }

    fn open_timer_manager(&mut self, parent: Option<u32>) -> Result<(), String> {
        if self.window_of_kind("TimerManager").is_some() {
            return Ok(());
        }
        let split_json = parent
            .and_then(|id| self.window_of(id))
            .map(|window| window.window.model().text_at(settings::ids::TIMER_SPLIT_PLAN_JSON))
            .unwrap_or_else(|| self.store.values.text("RtaTimerSplitPlanJson", ""))
            .to_owned();
        let state = yukines_desktop::ui::timer_manager::TimerManagerState::new(
            self.run_history.records.clone(),
            split_json,
        );
        self.open_window(BusinessWindow::TimerManager(state), parent, false)?;
        Ok(())
    }

    fn open_input(&mut self, tab: usize, parent: Option<u32>) -> Result<(), String> {
        if let Some(existing) = self.window_of_kind("InputConfig") {
            if let Some(native) = self
                .window_index(existing)
                .and_then(|index| self.dialogs[index].native.as_ref())
            {
                native.select_tab(tab);
            }
            return Ok(());
        }
        let media = self
            .media()
            .path
            .as_deref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| t("common.no_media"));
        let state = InputState::new(&self.media().effective(&self.store.values, None), media);
        let id = self.open_window(BusinessWindow::Input(state), parent, false)?;
        if let Some(native) = self
            .window_index(id)
            .and_then(|index| self.dialogs[index].native.as_ref())
        {
            native.select_tab(tab);
        }
        Ok(())
    }

    fn open_peripheral_guide(&mut self, parent: Option<u32>) -> Result<(), String> {
        let _ = self.open_window(
            BusinessWindow::PeripheralGuide(PeripheralGuideState::new()),
            parent,
            false,
        )?;
        Ok(())
    }

    fn open_cheats(&mut self) -> Result<(), String> {
        let mut state = CheatsState::for_path(self.media().cheat_path().map(Path::to_owned));
        state.set_finder(self.worker.call(|engine| Ok(engine.app.finder.clone()))?);
        let resume = state.finder.scans > 0;
        let has_matches = !state.finder.results.is_empty();
        let id = self.open_window(BusinessWindow::Cheats(state), None, false)?;
        if let Some(native) = self.window_of(id).and_then(|w| w.native.as_ref()) {
            Self::enable_finder_actions(native, has_matches);
            if resume {
                native.select_tab(1);
                native.focus_control(finder::VALUE);
            }
        }
        Ok(())
    }

    fn enable_finder_actions(native: &Dialog, has_matches: bool) {
        for control in [finder::INCREASED, finder::DECREASED, finder::UNCHANGED, finder::FREEZE, finder::ADD] {
            native.set_control_enabled(control, has_matches);
        }
    }

    fn finder_action(&mut self, id: u32, control: u16) -> Result<(), String> {
        let Some(index) = self.window_index(id) else { return Ok(()) };
        let window = &mut self.dialogs[index];
        let BusinessWindow::Cheats(state) = &mut window.window else { return Ok(()) };
        let Some(native) = &window.native else { return Ok(()) };
        if matches!(control, finder::ADD | finder::FREEZE | finder::RESULTS) {
            if state.add_result(control == finder::FREEZE) {
                state.status = t("finder.added");
                native.select_tab(0);
                native.focus_control(cheat_ids::LIST);
                return self.sync_native(id);
            }
            native.set_control_text(finder::STATUS, &state.finder.status());
            return Ok(());
        }
        let filter = match state.filter(control) {
            Ok(filter) => filter,
            Err(error) => {
                native.set_control_text(finder::STATUS, &error);
                return Ok(());
            }
        };
        let wram = state.model.bool_at(finder::WRAM, false);
        let snapshot = self.worker.call(move |engine| {
            let app = &mut engine.app;
            let read = app.host.cheat_memory().map_err(|e| e.to_string())?;
            app.finder.scan(read, wram, filter);
            Ok(app.finder.clone())
        })?;
        state.set_finder(snapshot);
        Self::enable_finder_actions(native, !state.finder.results.is_empty());
        native.set_list_items(finder::RESULTS, &state.finder.items(), 0);
        native.set_control_text(finder::STATUS, &state.finder.status());
        Ok(())
    }

    fn open_cheat_edit(&mut self, parent: u32, index: Option<usize>) -> Result<(), String> {
        let existing = {
            let Some(window) = self.window_of(parent) else {
                return Ok(());
            };
            match &window.window {
                BusinessWindow::Cheats(state) => match index {
                    Some(index) => state
                        .cheats
                        .get(index)
                        .map(|cheat| (index, cheat.clone())),
                    None => None,
                },
                _ => return Ok(()),
            }
        };
        let state = CheatEditState::new(existing.as_ref().map(|(index, cheat)| (*index, cheat)));
        self.open_window(BusinessWindow::CheatEdit(state), Some(parent), false)?;
        Ok(())
    }

    fn open_palette(&mut self, parent: Option<u32>) -> Result<(), String> {
        let palette = yukines_desktop::app_session::palette(&self.media().effective(&self.store.values, None))
            .unwrap_or_else(|_| yukines_bridge::tools::palette_preset(0).unwrap_or_default());
        let state = PaletteState::new(palette);
        self.open_window(BusinessWindow::Palette(state), parent, false)?;
        Ok(())
    }

    fn open_color_tuning(&mut self, parent: Option<u32>) -> Result<(), String> {
        let state = ColorTuningState::new(&self.media().effective(&self.store.values, None));
        self.open_window(BusinessWindow::ColorTuning(state), parent, false)?;
        Ok(())
    }

    fn open_stereo(&mut self, parent: Option<u32>) -> Result<(), String> {
        let state = StereoState::new(&self.media().effective(&self.store.values, None));
        self.open_window(BusinessWindow::Stereo(state), parent, false)?;
        Ok(())
    }

    fn open_header(&mut self) -> Result<(), String> {
        let media = self.media();
        let Some(path) = media.path else {
            return Err(t("header.err_no_rom"));
        };
        let bytes = self
            .worker
            .call(|engine| Ok(engine.app.raw_bytes().to_vec()))?;
        if bytes.len() < 16 {
            return Err(t("header.err_no_ines"));
        }
        let state = HeaderState::open(&path, bytes, media.archived)?;
        let read_only = state.read_only;
        let id = self.open_window(BusinessWindow::Header(state), None, false)?;
        if read_only {
            if let Some(native) = self
                .window_index(id)
                .and_then(|index| self.dialogs[index].native.as_ref())
            {
                native.set_control_enabled(yukines_desktop::ui::header_dialog::ids::SAVE, false);
            }
        }
        Ok(())
    }

    fn open_nsf_list(&mut self) -> Result<(), String> {
        let info = self
            .worker
            .call(|engine| Ok(engine.app.host.nsf_info()))?
            .ok_or_else(|| t("status.err_open_nsf"))?;
        if let Some(existing) = self.window_of_kind("NsfTrackList") {
            if let Some(native) = self
                .window_index(existing)
                .and_then(|index| self.dialogs[index].native.as_ref())
            {
                native.focus_control(yukines_desktop::ui::log_dialog::nsf_ids::TRACKS);
            }
            return Ok(());
        }
        let state = NsfState::from_info(&info);
        self.open_window(BusinessWindow::Nsf(state), None, false)?;
        Ok(())
    }

    fn open_log(&mut self) -> Result<(), String> {
        if let Some(existing) = self.log_window {
            if let Some(native) = self.dialog_window(existing) {
                native.activate();
                return Ok(());
            }
            self.log_window = None;
        }
        let mut state = LogState::new(400);
        for line in &self.log {
            state.append(line.clone());
        }
        let id = self.open_window(BusinessWindow::Log(state), None, true)?;
        self.log_window = Some(id);
        Ok(())
    }

    fn on_dialog_value(
        &mut self,
        dialog_id: u32,
        control: u16,
        value: DialogValue,
    ) -> Result<(), String> {
        let Some(index) = self.window_index(dialog_id) else {
            return Ok(());
        };
        let window = &mut self.dialogs[index];
        if let BusinessWindow::ShaderParameters(state) = &mut window.window {
            match value {
                DialogValue::Int(0) => {
                    if let (Some(native), Some(text)) = (&window.native, state.text_for(control)) {
                        native.set_control_text(control, text);
                    }
                }
                DialogValue::Int(delta) => {
                    if state.step(control, delta) {
                        self.view.preview_shader_parameters(state);
                        if let (Some(native), Some(text)) = (&window.native, state.text_for(control)) {
                            native.set_control_text(control, text);
                            native.set_apply_enabled(state.model.is_dirty());
                        }
                    }
                }
                DialogValue::Text(text) => {
                    if state.set_text(control, &text) {
                        self.view.preview_shader_parameters(state);
                        if let Some(native) = &window.native {
                            native.set_apply_enabled(state.model.is_dirty());
                        }
                    }
                }
                _ => {}
            }
            return Ok(());
        }
        let actions = self.dialogs[index].window.apply_value(control, value);
        if matches!(self.dialogs[index].window, BusinessWindow::Movie(_)) {
            self.sync_movie_native(dialog_id);
            return self.run_actions(actions);
        }
        if matches!(self.dialogs[index].window, BusinessWindow::Settings(_))
            && control == settings::ids::DATA_KIND
        {
            return self.sync_native(dialog_id);
        }
        if control == finder::WRAM && matches!(self.dialogs[index].window, BusinessWindow::Cheats(_)) {
            return self.finder_action(dialog_id, finder::RESET);
        }
        if matches!(self.dialogs[index].window, BusinessWindow::History(_)) {
            return self.show_history_frame(dialog_id);
        }
        if matches!(self.dialogs[index].window, BusinessWindow::TimerManager(_))
            && control == yukines_desktop::ui::timer_manager::ids::HISTORY
        {
            return self.sync_native(dialog_id);
        }
        let dirty = self.dialogs[index].window.is_dirty();
        // Dialogs whose edits derive other control values (palette swatch ->
        // RGB sliders, stereo preset -> per-channel tracks) re-push the model.
        let derived = matches!(
            self.dialogs[index].window,
            BusinessWindow::Palette(_) | BusinessWindow::Stereo(_)
        );
        if let Some(native) = &self.dialogs[index].native {
            native.set_apply_enabled(dirty);
            if derived {
                native.write_values(self.dialogs[index].window.model());
                if let BusinessWindow::Palette(state) = &self.dialogs[index].window {
                    native.set_grid_colors(
                        yukines_desktop::ui::palette_dialog::ids::GRID,
                        state.colors(),
                    );
                }
            }
            match &self.dialogs[index].window {
                BusinessWindow::Settings(settings) => {
                    native.set_control_enabled(settings::ids::ASPECT, !settings.aspect_locked);
                    settings.show_timer_swatch(native, control);
                }
                BusinessWindow::Input(state) => {
                    let summary = state.conflict_summary();
                    for pad in 0..2 {
                        native.set_control_text(input_dialog::ids::CONFLICT_HINT_BASE + pad, &summary);
                    }
                }
                BusinessWindow::Header(state) => native.set_control_enabled(
                    yukines_desktop::ui::header_dialog::ids::SAVE,
                    !state.read_only,
                ),
                _ => {}
            }
        }
        self.run_actions(actions)
    }

    fn on_dialog_button(&mut self, dialog_id: u32, control: u16) -> Result<(), String> {
        use yukines_desktop::ui::header_dialog::ids as header_ids;
        use yukines_desktop::ui::log_dialog::{log_ids, nsf_ids};
        use yukines_desktop::ui::palette_dialog::ids as palette_ids;
        use yukines_desktop::ui::stereo_dialog::ids as stereo_ids;

        let Some(name) = self.window_of(dialog_id).map(|window| window.window.name()) else {
            return Ok(());
        };
        if let Some(index) = self.window_index(dialog_id) {
            if matches!(self.dialogs[index].window, BusinessWindow::ShaderParameters(_)) {
                if control == yukines_desktop::ui::shader_parameters::SAVE_PRESET {
                    if let Some(path) = self.pick(
                        &t("dialog.file.save_preset_title"),
                        &t("dialog.file.slang_label"),
                        "*.slangp",
                        true,
                    )? {
                        if let Some(BusinessWindow::ShaderParameters(state)) =
                            self.window_mut(dialog_id).map(|window| &mut window.window)
                        {
                            let saved = state.save_as_preset(&path)?;
                            let label = saved
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_else(|| saved.to_string_lossy().into_owned());
                            let message = tf("shader_params.saved", &[("label", &label)]);
                            self.status = message.clone();
                            self.log(message);
                        }
                    }
                    return Ok(());
                }
                if control == yukines_native_ui::dialog_ids::APPLY {
                    self.commit_shader_parameters(dialog_id);
                } else if let BusinessWindow::ShaderParameters(state) = &mut self.dialogs[index].window {
                    if state.reset(control) {
                        self.view.preview_shader_parameters(state);
                    }
                }
                return self.sync_native(dialog_id);
            }
        }
        // `Apply` commits without closing; the dialog stays open and the apply
        // button goes back to disabled until the next edit.
        if control == yukines_native_ui::dialog_ids::APPLY {
            let staged_color = match self.window_of(dialog_id).map(|w| &w.window) {
                Some(BusinessWindow::ColorTuning(state)) => Some(state.stage_config()),
                _ => None,
            };
            let actions = if let Some(staged) = staged_color {
                // Persist before advancing the rollback baseline so a failed
                // profile write leaves Cancel able to restore the prior state.
                self.commit_dialog_config(staged.clone())?;
                match self.window_mut(dialog_id).map(|window| &mut window.window) {
                    Some(BusinessWindow::ColorTuning(state)) => state.commit_staged(staged),
                    _ => return Ok(()),
                }
            } else {
                let actions = match self.window_mut(dialog_id).map(|window| &mut window.window) {
                    Some(window) => window.apply()?,
                    None => return Ok(()),
                };
                if let Some(config) = self.window_of(dialog_id).and_then(|w| w.window.config()) {
                    self.commit_dialog_config(config.clone())?;
                }
                actions
            };
            if matches!(name, "InputConfig" | "ColorTuning" | "StereoSetup") {
                self.sync_parent_settings(self.window_of(dialog_id).and_then(|window| window.parent))?;
            }
            self.sync_native(dialog_id)?;
            self.run_actions(actions)?;
            return Ok(());
        }
        if matches!(name, "MoviePlay" | "MovieRecord") {
            match control {
                movie_dialog::ids::BROWSE => self.browse_movie_dialog(dialog_id)?,
                movie_dialog::ids::METADATA => self.show_movie_metadata(dialog_id)?,
                _ => {}
            }
            return Ok(());
        }
        match (name, control) {
            ("PatchPicker", PATCH_SKIP) => {
                if let Some(index) = self.window_index(dialog_id) {
                    return self.finish_picker(index, true, true);
                }
            }
            ("History", _) => self.history_button(dialog_id, control)?,
            ("BarcodeReader", barcode_dialog::GENERATE) => {
                if let Some(BusinessWindow::Barcode(state)) =
                    self.window_mut(dialog_id).map(|window| &mut window.window)
                {
                    state.generate();
                }
                self.sync_native(dialog_id)?;
                if let Some(native) = self.window_of(dialog_id).and_then(|w| w.native.as_ref()) {
                    native.set_control_text(barcode_dialog::STATUS, &t("barcode.prompt"));
                    native.focus_control(barcode_dialog::CODE);
                }
            }
            ("DipSwitches", dip_dialog::ALL_OFF) => {
                if let Some(BusinessWindow::DipSwitches(state)) =
                    self.window_mut(dialog_id).map(|window| &mut window.window)
                {
                    state.clear_all();
                }
                self.sync_native(dialog_id)?;
                self.update_dip_summary(dialog_id);
            }
            ("DipSwitches", dip_dialog::APPLY_RESET) => {
                if let Some(BusinessWindow::DipSwitches(state)) =
                    self.window_of(dialog_id).map(|window| &window.window)
                {
                    let value = state.value();
                    self.apply_dip_switch(value, true)?;
                }
                self.close_dialog(dialog_id, false)?;
            }
            ("PeripheralGuide", peripheral_guide::COPY) => {
                yukines_native_ui::system::set_clipboard_text(&peripheral_guide::guide_text());
            }
            ("InputConfig", input_dialog::ids::DEFAULTS | input_dialog::ids::UNSET_ALL) => {
                self.on_dialog_value(dialog_id, control, DialogValue::Bool(true))?;
                self.sync_native(dialog_id)?;
            }
            ("Settings", settings::ids::RECENT_CLEAR) => {
                self.store.values.set("RecentRoms", Vec::<String>::new());
                self.save_preferences();
                self.log(t("status.recent_cleared"));
            }
            ("Settings", settings::ids::CONFIG_FOLDER)
            | ("Settings", settings::ids::OPEN_FOLDER) => {
                self.open_config_folder()?;
            }
            ("Settings", settings::ids::OPEN_LOG) => self.open_log()?,
            ("Settings", settings::ids::PALETTE_EDITOR) => {
                self.open_palette(Some(dialog_id))?
            }
            ("Settings", settings::ids::COLOR_TUNING) => {
                self.open_color_tuning(Some(dialog_id))?
            }
            ("Settings", settings::ids::STEREO_SETUP) => self.open_stereo(Some(dialog_id))?,
            ("Settings", settings::ids::INPUT_CONFIG) => self.open_input(input_dialog::TAB_PAD1, Some(dialog_id))?,
            ("Settings", settings::ids::FOURSCORE_CONFIG) => {
                self.open_input(input_dialog::TAB_FOURSCORE, Some(dialog_id))?
            }
            ("Settings", settings::ids::PERIPHERAL_GUIDE) => {
                self.open_peripheral_guide(Some(dialog_id))?
            }
            ("Settings", settings::ids::AUDIO_ENABLE_ALL)
            | ("Settings", settings::ids::AUDIO_DISABLE_ALL)
            | ("Settings", settings::ids::AUDIO_RESET_VOLUMES) => {
                if let Some(BusinessWindow::Settings(state)) =
                    self.window_mut(dialog_id).map(|window| &mut window.window)
                {
                    match control {
                        settings::ids::AUDIO_ENABLE_ALL => state.enable_all_channels(),
                        settings::ids::AUDIO_DISABLE_ALL => state.disable_all_channels(),
                        _ => state.reset_channel_volumes(),
                    }
                }
                self.sync_native(dialog_id)?;
            }
            ("Settings", settings::ids::TIMER_COLOR_RESET) => {
                if let Some(BusinessWindow::Settings(state)) =
                    self.window_mut(dialog_id).map(|window| &mut window.window)
                {
                    state.reset_timer_colors();
                }
                self.sync_native(dialog_id)?;
            }
            ("Settings", settings::ids::TIMER_SPLIT_EXAMPLE) => {
                if let Some(BusinessWindow::Settings(state)) =
                    self.window_mut(dialog_id).map(|window| &mut window.window)
                {
                    state.load_split_example();
                }
                self.sync_native(dialog_id)?;
            }
            ("Settings", settings::ids::TIMER_EXPORT_JSON)
            | ("Settings", settings::ids::TIMER_EXPORT_CSV) => {
                let csv = control == settings::ids::TIMER_EXPORT_CSV;
                if let Some(mut path) = self.pick(
                    &t("dialog.file.export_title"),
                    &t("dialog.file.export_label"),
                    "*.json;*.csv",
                    true,
                )? {
                    if path.extension().is_none() {
                        path.set_extension(if csv { "csv" } else { "json" });
                    }
                    let result = if csv {
                        self.run_history.export_csv(&path)
                    } else {
                        self.run_history.export_json(&path)
                    };
                    match result {
                        Ok(()) => self.show_tip("tip.rta.history_exported"),
                        Err(error) => self.tips.error(error),
                    }
                }
            }
            ("Settings", settings::ids::TIMER_CLEAR_HISTORY) => {
                if confirm(
                    self.owner(),
                    &t("dialog.rta.clear_history_title"),
                    &t("dialog.rta.clear_history_text"),
                ) {
                    self.run_history.clear();
                    if let Err(error) = self.run_history.save(&RunHistory::path_in(&self.dir)) {
                        self.tips.error(error);
                    } else {
                        self.show_tip("tip.rta.history_cleared");
                    }
                }
            }
            ("Settings", settings::ids::TIMER_OPEN_MANAGER) => {
                self.open_timer_manager(Some(dialog_id))?;
            }
            ("TimerManager", yukines_desktop::ui::timer_manager::ids::DELETE) => {
                let index = match self.window_mut(dialog_id).map(|w| &w.window) {
                    Some(BusinessWindow::TimerManager(state)) => Some(state.selected()),
                    _ => None,
                };
                if let Some(index) = index {
                    if self.run_history.delete(index).is_some() {
                        self.run_history.save(&RunHistory::path_in(&self.dir))?;
                        let parent = self.window_of(dialog_id).and_then(|w| w.parent);
                        self.close_dialog(dialog_id, false)?;
                        self.open_timer_manager(parent)?;
                    }
                }
            }
            ("TimerManager", yukines_desktop::ui::timer_manager::ids::CLEAR) => {
                if confirm(
                    self.owner(),
                    &t("dialog.rta.clear_history_title"),
                    &t("dialog.rta.clear_history_text"),
                ) {
                    self.run_history.clear();
                    self.run_history.save(&RunHistory::path_in(&self.dir))?;
                    let parent = self.window_of(dialog_id).and_then(|w| w.parent);
                    self.close_dialog(dialog_id, false)?;
                    self.open_timer_manager(parent)?;
                }
            }
            ("TimerManager", yukines_desktop::ui::timer_manager::ids::EXPORT_JSON)
            | ("TimerManager", yukines_desktop::ui::timer_manager::ids::EXPORT_CSV) => {
                let csv = control == yukines_desktop::ui::timer_manager::ids::EXPORT_CSV;
                if let Some(mut path) = self.pick(
                    &t("dialog.file.export_title"),
                    &t("dialog.file.export_label"),
                    "*.json;*.csv",
                    true,
                )? {
                    if path.extension().is_none() {
                        path.set_extension(if csv { "csv" } else { "json" });
                    }
                    let result = if csv {
                        self.run_history.export_csv(&path)
                    } else {
                        self.run_history.export_json(&path)
                    };
                    match result {
                        Ok(()) => self.show_tip("tip.rta.history_exported"),
                        Err(error) => self.tips.error(error),
                    }
                }
            }
            ("TimerManager", yukines_desktop::ui::timer_manager::ids::SPLIT_EXAMPLE) => {
                self.set_dialog_value(
                    dialog_id,
                    yukines_desktop::ui::timer_manager::ids::SPLIT_JSON,
                    DialogValue::Text(SplitPlan::mega_man_example().to_json().replace('\n', " ")),
                );
            }
            ("TimerManager", yukines_desktop::ui::timer_manager::ids::SPLIT_APPLY) => {
                let json = match self.window_mut(dialog_id).map(|w| &w.window) {
                    Some(BusinessWindow::TimerManager(state)) => Some(state.split_plan_json()),
                    _ => None,
                };
                if let Some(json) = json {
                    match SplitPlan::from_json(&json) {
                        Ok(plan) => {
                            self.store.values.set("RtaTimerSplitPlanJson", &json);
                            self.rta_timer.set_split_plan(plan);
                            self.save_preferences();
                            if let Some(parent) = self.window_of(dialog_id).and_then(|w| w.parent) {
                                self.set_dialog_value(
                                    parent,
                                    settings::ids::TIMER_SPLIT_PLAN_JSON,
                                    DialogValue::Text(json),
                                );
                            }
                            self.show_tip("tip.rta.split_plan_saved");
                        }
                        Err(error) => self.tips.error(error),
                    }
                }
            }
            ("Settings", settings::ids::SHORTCUT_CLEAR_BASE..=settings::ids::SHORTCUT_CLEAR_END)
            | ("Settings", settings::ids::SHORTCUT_RESET) => {
                if let Some(BusinessWindow::Settings(state)) =
                    self.window_mut(dialog_id).map(|window| &mut window.window)
                {
                    if control == settings::ids::SHORTCUT_RESET {
                        state.reset_shortcuts();
                    } else {
                        state.clear_shortcut(control);
                    }
                }
                self.sync_native(dialog_id)?;
            }
            ("Settings", settings::ids::CROP_NTSC) => {
                for (id, value) in [
                    (settings::ids::CROP_TOP, 8),
                    (settings::ids::CROP_BOTTOM, 8),
                    (settings::ids::CROP_LEFT, 8),
                    (settings::ids::CROP_RIGHT, 9),
                ] {
                    self.set_dialog_value(dialog_id, id, DialogValue::Int(value));
                }
            }
            ("Settings", settings::ids::CROP_PAL) => {
                for (id, value) in [
                    (settings::ids::CROP_TOP, 0),
                    (settings::ids::CROP_BOTTOM, 16),
                    (settings::ids::CROP_LEFT, 0),
                    (settings::ids::CROP_RIGHT, 0),
                ] {
                    self.set_dialog_value(dialog_id, id, DialogValue::Int(value));
                }
            }
            ("Settings", settings::ids::CROP_ZERO) => {
                for id in [
                    settings::ids::CROP_TOP,
                    settings::ids::CROP_BOTTOM,
                    settings::ids::CROP_LEFT,
                    settings::ids::CROP_RIGHT,
                ] {
                    self.set_dialog_value(dialog_id, id, DialogValue::Int(0));
                }
            }
            ("Settings", settings::ids::FDS_BROWSE)
            | ("Settings", settings::ids::STUDY_BROWSE)
            | ("Settings", settings::ids::GG_BROWSE) => {
                if let Some(path) = self.pick(
                    &t("dialog.file.bios_title"),
                    &t("dialog.file.bios_label"),
                    "*.rom;*.nes;*.bin",
                    false,
                )? {
                    let target = match control {
                        settings::ids::FDS_BROWSE => settings::ids::FDS_BIOS,
                        settings::ids::STUDY_BROWSE => settings::ids::STUDY_BIOS,
                        _ => settings::ids::GG_BIOS,
                    };
                    self.set_dialog_value(
                        dialog_id,
                        target,
                        DialogValue::Text(path.to_string_lossy().into_owned()),
                    );
                }
            }
            ("Settings", settings::ids::VT369_BROWSE) => {
                if let Some(path) = self.pick(
                    &t("dialog.file.vt369_title"),
                    &t("dialog.file.vt369_label"),
                    "*.bin",
                    false,
                )? {
                    self.set_dialog_value(
                        dialog_id,
                        settings::ids::VT369_BIOS,
                        DialogValue::Text(path.to_string_lossy().into_owned()),
                    );
                }
            }
            ("Settings", settings::ids::DATA_BROWSE) => {
                if let Some(BusinessWindow::Settings(state)) =
                    self.window_of(dialog_id).map(|w| &w.window)
                {
                    let owner = self.dialog_window(dialog_id).unwrap_or_else(|| self.owner());
                    let initial = self.dir.join(state.model.text_at(settings::ids::DATA_PATH).trim());
                    let kind = DataDirectory::ALL[state.model.index_at(settings::ids::DATA_KIND, 0)];
                    if let Some(path) = choose_folder(owner, &t(kind.label()), &initial)? {
                        self.set_dialog_value(dialog_id, settings::ids::DATA_PATH,
                            DialogValue::Text(path.to_string_lossy().into_owned()));
                    }
                }
            }
            ("Settings", settings::ids::EPSM_BROWSE) => {
                if let Some(path) = self.pick(
                    &t("dialog.file.epsm_rom_title"),
                    &t("settings.general.epsm_rom"),
                    "*.bin;*.rom",
                    false,
                )? {
                    settings::validate_epsm_rom(&path)?;
                    self.set_dialog_value(
                        dialog_id,
                        settings::ids::EPSM_ROM,
                        DialogValue::Text(path.to_string_lossy().into_owned()),
                    );
                }
            }
            ("Settings", settings::ids::SHADER_BROWSE | settings::ids::SHADER_CLEAR) => {
                let Some(BusinessWindow::Settings(settings)) =
                    self.window_of(dialog_id).map(|window| &window.window)
                else {
                    return Ok(());
                };
                let slang = settings.browsing_slang();
                let clear = control == settings::ids::SHADER_CLEAR;
                let path = if clear {
                    None
                } else {
                    let (title, label, pattern) = if slang {
                        (
                            t("dialog.file.load_slang_title"),
                            t("dialog.file.slang_label"),
                            "*.slangp",
                        )
                    } else {
                        (
                            t("dialog.file.wgsl_title"),
                            t("dialog.file.wgsl_label"),
                            "*.wgsl",
                        )
                    };
                    let owner = self.dialog_window(dialog_id).unwrap_or_else(|| self.owner());
                    choose_file_with_all_label(
                        owner,
                        &title,
                        &label,
                        pattern,
                        &t("common.all_files"),
                        false,
                    )?
                };
                if path.is_some() || clear {
                    if let Some(BusinessWindow::Settings(state)) =
                        self.window_mut(dialog_id).map(|window| &mut window.window)
                    {
                        state.edit_shader_file(path.as_deref(), slang);
                    }
                    self.sync_native(dialog_id)?;
                }
            }
            ("Settings", settings::ids::PALETTE_BROWSE) => {
                if let Some(path) = self.pick(
                    &t("dialog.file.palette_title"),
                    &t("dialog.file.palette_label"),
                    "*.pal",
                    false,
                )? {
                    self.set_dialog_value(
                        dialog_id,
                        settings::ids::PALETTE_FILE,
                        DialogValue::Text(path.to_string_lossy().into_owned()),
                    );
                }
            }
            ("Cheats", finder::RESET..=finder::ADD) => self.finder_action(dialog_id, control)?,
            ("Cheats", cheat_ids::ADD) => self.open_cheat_edit(dialog_id, None)?,
            ("Cheats", cheat_ids::EDIT) => {
                let index = match self.window_of(dialog_id).map(|window| &window.window) {
                    Some(BusinessWindow::Cheats(state)) => state.selected(),
                    _ => None,
                };
                match index {
                    Some(index) => self.open_cheat_edit(dialog_id, Some(index))?,
                    None => self.log(t("cheats.status_select_before_edit")),
                }
            }
            ("NsfTrackList", nsf_ids::TRACKS) => {
                let actions = match self.window_mut(dialog_id).map(|window| &mut window.window) {
                    Some(BusinessWindow::Nsf(state)) => state.select()?,
                    _ => Vec::new(),
                };
                self.run_actions(actions)?;
            }
            ("Cheats", cheat_ids::DELETE) => {
                if let Some(BusinessWindow::Cheats(state)) =
                    self.window_mut(dialog_id).map(|window| &mut window.window)
                {
                    if let Some(index) = state.selected() {
                        state.delete(index);
                    }
                }
                self.sync_native(dialog_id)?;
            }
            ("Cheats", cheat_ids::TOGGLE) => {
                if let Some(BusinessWindow::Cheats(state)) =
                    self.window_mut(dialog_id).map(|window| &mut window.window)
                {
                    if let Some(index) = state.selected() {
                        state.toggle(index);
                    }
                }
                self.sync_native(dialog_id)?;
            }
            ("Cheats", cheat_ids::CLEAR_ALL) => {
                if let Some(BusinessWindow::Cheats(state)) =
                    self.window_mut(dialog_id).map(|window| &mut window.window)
                {
                    state.clear_all();
                }
                self.sync_native(dialog_id)?;
            }
            ("Cheats", cheat_ids::IMPORT) => {
                if let Some(path) = self.pick(
                    &t("dialog.file.cheats_import_title"),
                    &t("dialog.file.cheats_label"),
                    "*.cht;*.xml;*.json",
                    false,
                )? {
                    if let Some(BusinessWindow::Cheats(state)) =
                        self.window_mut(dialog_id).map(|window| &mut window.window)
                    {
                        if let Err(error) = state.import(&path) {
                            state.status = error;
                        }
                    }
                    self.sync_native(dialog_id)?;
                }
            }
            ("Cheats", cheat_ids::EXPORT) => {
                if let Some(path) = self.pick(
                    &t("dialog.file.cheats_export_title"),
                    &t("dialog.file.cheats_label"),
                    "*.cht",
                    true,
                )? {
                    if let Some(BusinessWindow::Cheats(state)) =
                        self.window_mut(dialog_id).map(|window| &mut window.window)
                    {
                        state.export(&path)?;
                    }
                }
            }
            ("Cheats", cheat_ids::SAVE) => {
                let actions = match self.window_mut(dialog_id).map(|window| &mut window.window) {
                    Some(BusinessWindow::Cheats(state)) => state.save()?,
                    _ => Vec::new(),
                };
                self.run_actions(actions)?;
            }
            ("PaletteEditor", palette_ids::MONOCHROME) => {
                let actions = match self.window_mut(dialog_id).map(|window| &mut window.window) {
                    Some(BusinessWindow::Palette(state)) => state.monochrome(),
                    _ => Vec::new(),
                };
                self.sync_native(dialog_id)?;
                self.run_actions(actions)?;
            }
            ("PaletteEditor", palette_ids::GREEN_SCREEN) => {
                let actions = match self.window_mut(dialog_id).map(|window| &mut window.window) {
                    Some(BusinessWindow::Palette(state)) => state.green(),
                    _ => Vec::new(),
                };
                self.sync_native(dialog_id)?;
                self.run_actions(actions)?;
            }
            ("PaletteEditor", palette_ids::RESET) => {
                let actions = match self.window_mut(dialog_id).map(|window| &mut window.window) {
                    Some(BusinessWindow::Palette(state)) => state.reset(),
                    _ => Vec::new(),
                };
                self.sync_native(dialog_id)?;
                self.run_actions(actions)?;
            }
            ("PaletteEditor", palette_ids::IMPORT) => {
                if let Some(path) = self.pick(
                    &t("dialog.file.palette_import_title"),
                    &t("dialog.file.palette_label"),
                    "*.pal",
                    false,
                )? {
                    let actions = match self.window_mut(dialog_id).map(|window| &mut window.window) {
                        Some(BusinessWindow::Palette(state)) => state.import(&path)?,
                        _ => Vec::new(),
                    };
                    self.sync_native(dialog_id)?;
                    self.run_actions(actions)?;
                }
            }
            ("PaletteEditor", palette_ids::EXPORT) => {
                if let Some(path) = self.pick(
                    &t("dialog.file.palette_export_title"),
                    &t("dialog.file.palette_label"),
                    "*.pal",
                    true,
                )? {
                    if let Some(BusinessWindow::Palette(state)) =
                        self.window_mut(dialog_id).map(|window| &mut window.window)
                    {
                        state.export(&path)?;
                    }
                    self.sync_native(dialog_id)?;
                }
            }
            ("ColorTuning", color_ids::RESET) => {
                let actions = match self.window_mut(dialog_id).map(|window| &mut window.window) {
                    Some(BusinessWindow::ColorTuning(state)) => state.reset(),
                    _ => Vec::new(),
                };
                self.sync_native(dialog_id)?;
                self.run_actions(actions)?;
            }
            ("StereoSetup", stereo_ids::RESET) => {
                if let Some(BusinessWindow::Stereo(state)) =
                    self.window_mut(dialog_id).map(|window| &mut window.window)
                {
                    state.reset();
                }
                self.sync_native(dialog_id)?;
            }
            ("HeaderEditor", header_ids::SAVE) => {
                let actions = match self.window_mut(dialog_id).map(|window| &mut window.window) {
                    Some(BusinessWindow::Header(state)) => match state.write_back() {
                        Ok(actions) => actions,
                        Err(error) => {
                            state.status = error.clone();
                            vec![SessionAction::Status(error)]
                        }
                    },
                    _ => Vec::new(),
                };
                self.sync_native(dialog_id)?;
                self.run_actions(actions)?;
            }
            ("NsfTrackList", nsf_ids::REFRESH) => {
                if let Some(info) = self.worker.call(|engine| Ok(engine.app.host.nsf_info()))? {
                    if let Some(BusinessWindow::Nsf(state)) =
                        self.window_mut(dialog_id).map(|window| &mut window.window)
                    {
                        *state = NsfState::from_info(&info);
                    }
                    self.sync_native(dialog_id)?;
                }
            }
            ("NsfTrackList", nsf_ids::SELECT) => {
                let actions = match self.window_mut(dialog_id).map(|window| &mut window.window) {
                    Some(BusinessWindow::Nsf(state)) => state.select()?,
                    _ => Vec::new(),
                };
                self.run_actions(actions)?;
            }
            ("Log", log_ids::COPY) => {
                let text = match self.window_of(dialog_id).map(|window| &window.window) {
                    Some(BusinessWindow::Log(state)) => state.text(),
                    _ => String::new(),
                };
                yukines_native_ui::system::set_clipboard_text(&text);
            }
            ("Log", log_ids::CLEAR) => {
                if let Some(BusinessWindow::Log(state)) =
                    self.window_mut(dialog_id).map(|window| &mut window.window)
                {
                    state.clear();
                }
                self.sync_native(dialog_id)?;
            }
            ("Log", log_ids::CLOSE) => self.close_dialog(dialog_id, false)?,
            _ => {}
        }
        Ok(())
    }

    fn set_dialog_value(&mut self, dialog_id: u32, control: u16, value: DialogValue) {
        let Some(index) = self.window_index(dialog_id) else {
            return;
        };
        let actions = self.dialogs[index].window.apply_value(control, value);
        let dirty = self.dialogs[index].window.is_dirty();
        if let Some(native) = &self.dialogs[index].native {
            native.set_apply_enabled(dirty);
            native.write_values(self.dialogs[index].window.model());
            if let BusinessWindow::Palette(state) = &self.dialogs[index].window {
                native.set_grid_colors(
                    yukines_desktop::ui::palette_dialog::ids::GRID,
                    state.colors(),
                );
            }
        }
        if matches!(self.dialogs[index].window, BusinessWindow::DipSwitches(_)) {
            self.update_dip_summary(dialog_id);
        }
        let _ = self.run_actions(actions);
    }

    /// Pushes the model back into the native controls (after programmatic edits).
    fn sync_native(&mut self, dialog_id: u32) -> Result<(), String> {
        let Some(index) = self.window_index(dialog_id) else {
            return Ok(());
        };
        let dirty = self.dialogs[index].window.is_dirty();
        if let Some(native) = &self.dialogs[index].native {
            native.write_values(self.dialogs[index].window.model());
            native.set_apply_enabled(dirty);
            match &self.dialogs[index].window {
                BusinessWindow::Settings(state) => state.show_timer_swatches(native),
                BusinessWindow::Palette(state) => native.set_grid_colors(
                    yukines_desktop::ui::palette_dialog::ids::GRID,
                    state.colors(),
                ),
                // Cheats/header show a live status line instead of the raw
                // file-system error the first time a `.cht` does not exist.
                BusinessWindow::Cheats(state) => {
                    native.set_list_items(cheat_ids::LIST, &state.list_items(), state.selected().unwrap_or(0));
                    native.set_control_text(cheat_ids::HINT, &state.status_line());
                }
                BusinessWindow::Header(state) => native.set_control_text(
                    yukines_desktop::ui::header_dialog::ids::VALIDATION,
                    &state.status,
                ),
                BusinessWindow::Nsf(state) => {
                    use yukines_desktop::ui::log_dialog::nsf_ids;
                    native.set_list_items(nsf_ids::TRACKS, &state.list_items(),
                        state.model.index_at(nsf_ids::TRACKS, 0));
                    native.set_control_text(nsf_ids::STATUS, &state.status_text());
                }
                BusinessWindow::Movie(state) => {
                    movie_dialog::push_native(native, state);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn close_dialog(&mut self, dialog_id: u32, accepted: bool) -> Result<(), String> {
        let Some(index) = self.window_index(dialog_id) else {
            return Ok(());
        };
        if matches!(self.dialogs[index].window, BusinessWindow::Patch(_)) {
            return self.finish_picker(index, accepted, false);
        }
        if matches!(self.dialogs[index].window, BusinessWindow::ShaderParameters(_)) {
            if accepted && !self.commit_shader_parameters(dialog_id) {
                return Ok(());
            }
            let mut window = self.dialogs.remove(index);
            if let BusinessWindow::ShaderParameters(state) = &mut window.window {
                if !accepted {
                    state.cancel();
                    self.view.preview_shader_parameters(state);
                }
            }
            return Ok(());
        }
        if accepted && matches!(self.dialogs[index].window, BusinessWindow::Movie(_)) {
            match self.submit_movie_dialog(dialog_id) {
                Ok(true) => {}
                Ok(false) => return Ok(()),
                Err(error) => {
                    if let BusinessWindow::Movie(state) = &mut self.dialogs[index].window {
                        state.set_error(error);
                    }
                    self.sync_movie_native(dialog_id);
                    return Ok(());
                }
            }
        }
        if accepted {
            let window = &self.dialogs[index];
            if let BusinessWindow::History(state) = &window.window {
                let position = state.position();
                self.worker.call(move |engine| engine.takeover(position, false))?;
                self.record_race_event(RaceEventKind::Rewind, TimerTriggerSource::Menu, None);
                self.worker.pause.clear_bits(pause_bits::USER);
                self.status.clear();
            } else if let BusinessWindow::Barcode(state) = &window.window {
                let error = if let Some(code) = state.code() {
                    let code = code.to_string();
                    if self.worker.call(move |engine| {
                        engine.interrupt_timeline()?;
                        Ok(engine.app.host.set_barcode(&code))
                    })? {
                        let message = t("barcode.sent");
                        self.status = message.clone();
                        self.tips.show(message);
                        None
                    } else {
                        Some(t("barcode.unavailable"))
                    }
                } else {
                    Some(t("barcode.invalid"))
                };
                if let Some(error) = error {
                    self.tips.error(error.clone());
                    if let Some(native) = &window.native {
                        native.set_control_text(barcode_dialog::STATUS, &error);
                        native.focus_control(barcode_dialog::CODE);
                    }
                    return Ok(());
                }
            } else if let BusinessWindow::DipSwitches(state) = &window.window {
                let value = state.value();
                self.apply_dip_switch(value, false)?;
            }
        }
        // Close nested windows first (they hold the same modal stack level).
        while let Some(child) = self
            .dialogs
            .iter()
            .rev()
            .find(|window| window.parent == Some(dialog_id))
            .map(|window| window.id)
        {
            self.close_dialog(child, false)?;
        }
        let actions = if accepted {
            if let BusinessWindow::ColorTuning(state) = &self.dialogs[index].window {
                let staged = state.stage_config();
                self.commit_dialog_config(staged.clone())?;
                match &mut self.dialogs[index].window {
                    BusinessWindow::ColorTuning(state) => state.commit_staged(staged),
                    _ => Vec::new(),
                }
            } else {
                let actions = self.dialogs[index].window.apply()?;
                if let Some(config) = self.dialogs[index].window.config() {
                    self.commit_dialog_config(config.clone())?;
                }
                actions
            }
        } else {
            self.dialogs[index].window.cancel()
        };
        let window = self.dialogs.remove(index);
        let was_modeless = window.window.is_modeless();
        let is_cheat_edit = matches!(window.window, BusinessWindow::CheatEdit(_));
        let cheat = if accepted && is_cheat_edit {
            match &window.window {
                BusinessWindow::CheatEdit(state) => state.build().ok(),
                _ => None,
            }
        } else {
            None
        };
        let cheat_index = match &window.window {
            BusinessWindow::CheatEdit(state) => state.index,
            _ => None,
        };
        if accepted
            && matches!(
                window.window,
                BusinessWindow::Input(_) | BusinessWindow::ColorTuning(_) | BusinessWindow::Stereo(_)
            )
        {
            self.sync_parent_settings(window.parent)?;
        }
        if let Some(cheat) = cheat {
            if let Some(parent_id) = window.parent {
                if let Some(parent_index) = self.window_index(parent_id) {
                    if let BusinessWindow::Cheats(state) = &mut self.dialogs[parent_index].window {
                        match cheat_index {
                            Some(index) => state.replace(index, cheat),
                            None => state.add(cheat),
                        }
                    }
                }
                self.sync_native(parent_id)?;
            }
        }
        if was_modeless && self.log_window == Some(dialog_id) {
            self.log_window = None;
        }
        if let Some(parent_id) = window.parent {
            if let Some(native) = self.dialog_window(parent_id) {
                native.activate();
            }
        }
        drop(window);
        self.run_actions(actions)?;
        Ok(())
    }

    fn run_actions(&mut self, actions: Vec<SessionAction>) -> Result<(), String> {
        for action in actions {
            match action {
                SessionAction::SetPalette(palette) => {
                    self.worker.call(move |engine| {
                        engine.app.host.set_palette(palette);
                        engine.refresh_frame();
                        Ok(())
                    })?;
                    self.apply_video();
                }
                SessionAction::SetColorSettings(settings) => {
                    self.worker.call(move |engine| {
                        let mut live = engine.app.host.live_config().clone();
                        live.color_settings = settings;
                        engine
                            .app
                            .host
                            .set_live_config(live)
                            .map_err(|e| e.to_string())?;
                        engine.refresh_frame();
                        Ok(())
                    })?;
                    self.apply_video();
                }
                SessionAction::SetCheats(cheats) => {
                    self.worker.call(move |engine| {
                        engine.interrupt_timeline()?;
                        engine.app.host.set_cheats(cheats);
                        Ok(())
                    })?;
                    self.record_race_event(RaceEventKind::CheatChanged, TimerTriggerSource::Menu, None);
                }
                SessionAction::SetLanguage(code) => self.switch_language(&code)?,
                SessionAction::ApplyLive => self.apply_live()?,
                SessionAction::ApplyVideo => self.apply_video(),
                SessionAction::ApplyAudio => {
                    if self.store.values.flag("EnableAudio", true) {
                        if let Err(error) = self.worker.call(Engine::restart_audio) {
                            self.status = error;
                        }
                    }
                }
                SessionAction::ReloadMedia => self.reload_media()?,
                SessionAction::OpenLog => self.open_log()?,
                SessionAction::OpenConfigFolder => self.open_config_folder()?,
                SessionAction::OpenPaletteEditor => self.open_palette(None)?,
                SessionAction::OpenColorTuning => self.open_color_tuning(None)?,
                SessionAction::OpenInputConfig(tab) => self.open_input(tab, None)?,
                SessionAction::OpenSettings(tab) => self.open_settings(tab)?,
                SessionAction::SelectNsfSong(song) => self.select_nsf_song(song)?,
                SessionAction::CopyToClipboard(text) => {
                    yukines_native_ui::system::set_clipboard_text(&text);
                }
                SessionAction::Status(message) => self.log(message),
            }
        }
        Ok(())
    }

    fn open_config_folder(&mut self) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|error| error.to_string())?;
        yukines_native_ui::system::open_folder(&self.dir)
    }

    fn reload_media(&mut self) -> Result<(), String> {
        let Some(path) = self.media().path.clone() else {
            return Ok(());
        };
        self.open(path, false)
    }

    fn log(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.log.push(message.clone());
        if self.log.len() > 200 {
            self.log.remove(0);
        }
        self.status = message.clone();
        // Mirror into the modeless Log window without touching emulation state.
        if let Some(log_id) = self.log_window {
            if let Some(index) = self.window_index(log_id) {
                if let BusinessWindow::Log(state) = &mut self.dialogs[index].window {
                    state.append(message);
                }
                let _ = self.sync_native(log_id);
            }
        }
    }

    fn dispatch_menu(&mut self, id: u16, selection: Option<ShaderSource>) -> Result<(), String> {
        if let Some(source) = selection {
            self.select_shader(source);
            self.show_tip("tip.shader_loaded");
            Ok(())
        } else {
            self.command(id)
        }
    }

    fn select_shader(&mut self, source: ShaderSource) {
        self.cancel_shader_parameter_editor();
        let skin = self.skin_id();
        self.store.values.set_shader_source(skin.as_deref(), &source);
        self.save_preferences();
        self.apply_video();
    }

    fn commit_dialog_config(&mut self, mut config: Config) -> Result<(), String> {
        let global = self.store.values.clone();
        let previous_scale = global.window_scale();
        config.retain_preset_preferences_from(&global);
        self.store.values = self.worker.call(move |engine| {
            engine.app.media.commit_settings(config, &global)
        })?;
        if self.store.values.window_scale() != previous_scale {
            self.window_preset = WindowPreset::Requested;
        }
        self.apply_timer_config();
        self.save_preferences();
        Ok(())
    }

    fn commit_shader_parameters(&mut self, id: u32) -> bool {
        let Some(index) = self.window_index(id) else { return false };
        let BusinessWindow::ShaderParameters(state) = &mut self.dialogs[index].window else {
            return false;
        };
        if !state.is_bound_to(self.view.display().shader_generation()) {
            return false;
        }
        let previous = self.store.values.clone();
        self.store.values.set_preset_parameters(&self.dir, &state.path, &state.overrides());
        if let Err(error) = self.store.save() {
            self.store.values = previous;
            self.log(format!("Could not save shader parameters: {error}"));
            return false;
        }
        state.apply();
        self.view.shader_parameter_config(&self.store.values, &self.dir);
        true
    }

    fn cancel_shader_parameter_editor(&mut self) {
        if let Some(id) = self.window_of_kind("Shader Parameters") {
            let _ = self.close_dialog(id, false);
        }
    }

    fn sync_shader_activation(&mut self, previous: Option<u64>) {
        if self.view.display().shader_generation() != previous {
            self.cancel_shader_parameter_editor();
            self.menu_dirty = true;
        }
    }

    fn handle_shader_notice(&mut self) {
        match self.view.take_shader_notice() {
            Some(SlangNotice::Activated(path)) => {
                if !matches!(self.view.display().active_shader(), ShaderSource::BuiltIn(_)) {
                    self.store.values.record_preset_activation(&self.dir, &path);
                    self.save_preferences();
                }
                self.menu_dirty = true;
                let display = path.display().to_string();
                self.log(tf("status.preset_active", &[("path", &display)]));
            }
            Some(SlangNotice::Failed(error)) => {
                self.menu_dirty = true;
                self.log(tf("status.preset_failed", &[("error", &error)]));
            }
            None => {}
        }
    }

    fn switch_language(&mut self, code: &str) -> Result<(), String> {
        let resolved = i18n::set_language(code)?;
        self.store.values.set("Language", &resolved);
        self.save_preferences();
        let snapshot = self.build_snapshot(false);
        if let Ok(mut guard) = self.snapshot.lock() {
            *guard = snapshot.clone();
        }
        // The new labels may change the number of menu rows in a narrow window.
        if !self.fullscreen && self.skin.is_none() {
            self.remember_window_preset();
        }
        self.menu.replace(
            self.main_window,
            &menus::build_menu(&snapshot, false),
            !self.fullscreen && self.skin.is_none(),
        )?;
        self.resize_normal_client()?;
        self.menu_dirty = false;
        self.last_snapshot_refresh = Instant::now();
        // Refresh open modeless Log window and open Settings window (when triggered via Apply).
        if let Some(log_id) = self.log_window {
            let _ = self.close_dialog(log_id, false);
            let _ = self.open_log();
        }
        if let Some(settings_id) = self.window_of_kind("Settings") {
            let active_tab = self
                .window_index(settings_id)
                .and_then(|idx| self.dialogs[idx].native.as_ref())
                .map_or(0, Dialog::current_tab);
            let _ = self.close_dialog(settings_id, false);
            let _ = self.open_settings(active_tab);
        }
        self.update_status();
        Ok(())
    }

    fn command(&mut self, id: u16) -> Result<(), String> {
        if matches!(id, ids::YUXING_OPEN..=ids::YUXING_PROTECT | ids::SB_OPEN..=ids::SB_PROTECT)
            && !menus::floppy_command_enabled(id, self.media().floppy)
        {
            return Ok(());
        }
        match id {
            ids::OPEN => {
                if let Some(path) = self.pick(
                    &t("dialog.file.open_media_title"),
                    &t("dialog.file.open_media_label"),
                    MEDIA_FILTER,
                    false,
                )? {
                    self.open(path, false)?;
                }
            }
            ids::RECENT_ITEM..=ids::RECENT_ITEM_END => {
                let mut recent = self.store.values.recent();
                let index = (id - ids::RECENT_ITEM) as usize;
                if let Some(path) = recent.get(index).map(PathBuf::from) {
                    if path.try_exists().map_err(|e| e.to_string())? {
                        self.open(path, false)?;
                    } else {
                        let display = path.display().to_string();
                        if self.ask(
                            &t("dialog.confirm.recent_missing_title"),
                            &tf("dialog.confirm.recent_missing_msg", &[("path", &display)]),
                        ) {
                            recent.remove(index);
                            self.store.values.set("RecentRoms", recent);
                            self.save_preferences();
                        }
                    }
                }
            }
            ids::RECENT_CLEAR => {
                self.store.values.set("RecentRoms", Vec::<String>::new());
                self.save_preferences();
            }
            ids::APPLY_PATCH => {
                if let Some(path) = self.pick(
                    &t("dialog.file.apply_patch_title"),
                    &t("dialog.file.apply_patch_label"),
                    "*.ips;*.ups;*.bps;*.xdelta;*.xdelta3;*.vcdiff",
                    false,
                )? {
                    if !self.can_discard_floppy()? {
                        return Ok(());
                    }
                    self.stop_recordings()?;
                    self.worker.call(move |engine| {
                        engine.app.patch(&path)?;
                        engine.after_media_change()
                    })?;
                }
            }
            ids::CONFIG_FOLDER => self.open_config_folder()?,
            ids::PAUSE => {
                self.toggle_pause();
                let paused = self.worker.pause.load() & pause_bits::USER != 0;
                self.show_tip(if paused { "tip.paused" } else { "tip.resumed" });
            }
            ids::FRAME_ADVANCE => {
                self.worker.pause.set_bits(pause_bits::USER);
                self.worker.call(|engine| {
                    engine.frame_advance = true;
                    Ok(())
                })?;
            }
            ids::FAST_FORWARD => self.router.toggle_fast(),
            ids::SLOW_MOTION => self.router.toggle_slow(),
            ids::SOFT_RESET | ids::HARD_RESET => {
                let soft = id == ids::SOFT_RESET;
                let result = self.worker.call(move |engine| engine.reset_from_menu(soft));
                let success = if soft { "tip.soft_reset" } else { "tip.hard_reset" };
                self.tip_result(result, success, "tip.reset_failed")?;
                let kind = if soft { RaceEventKind::SoftReset } else { RaceEventKind::HardReset };
                self.record_race_event(kind, TimerTriggerSource::Menu, None);
            }
            ids::TURN_OFF => {
                if !self.can_discard_floppy()? || !self.stop_data_recorder()? {
                    return Ok(());
                }
                self.stop_recordings()?;
                self.clear_input();
                self.worker.call(|engine| {
                    engine.app.unload()?;
                    engine.after_media_change()
                })?;
                self.router.reset_speed_toggles();
                self.tips.clear();
                self.apply_video();
                self.overlay_key = None;
            }
            ids::YUXING_OPEN | ids::YUXING_SAVE | ids::SB_OPEN | ids::SB_SAVE => {
                let save = matches!(id, ids::YUXING_SAVE | ids::SB_SAVE);
                let title = t(if save {
                    "menu.emu.sb_save"
                } else {
                    "menu.emu.sb_open"
                });
                let Some(path) =
                    self.pick(&title, &t("dialog.file.sb_disk"), "*.img;*.ima;*.dsk", save)?
                else {
                    return Ok(());
                };
                if save {
                    let bytes = self.worker.call(|engine| {
                        Ok(engine
                            .app
                            .host
                            .floppy()
                            .map(|d| d.image().to_vec())
                            .unwrap_or_default())
                    })?;
                    if !bytes.is_empty() {
                        yukines_desktop::config::atomic_write(&path, &bytes)
                            .map_err(|e| e.to_string())?;
                        self.worker.call(move |engine| {
                            engine.app.host.mark_floppy_exported(&bytes);
                            Ok(())
                        })?;
                    }
                } else {
                    if !self.can_discard_floppy()? {
                        return Ok(());
                    }
                    let invalid = t("dialog.sb_invalid");
                    let metadata = std::fs::metadata(&path).map_err(|e| e.to_string())?;
                    if metadata.len() > 2880 * 1024 {
                        return Err(invalid);
                    }
                    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
                    self.worker.call(move |engine| {
                        engine.interrupt_timeline()?;
                        engine
                            .app
                            .host
                            .mount_floppy(&bytes, metadata.permissions().readonly())
                            .map_err(|_| invalid)?;
                        engine.app.refresh();
                        Ok(())
                    })?;
                }
            }
            ids::YUXING_PROTECT | ids::SB_PROTECT => self.worker.call(|engine| {
                engine.interrupt_timeline()?;
                let protected = engine.app.host.floppy().is_some_and(|d| d.write_protected());
                engine
                    .app
                    .host
                    .set_floppy_write_protected(!protected)
                    .map_err(|e| e.to_string())?;
                engine.app.refresh();
                Ok(())
            })?,
            ids::YUXING_TOGGLE | ids::SB_TOGGLE => self.worker.call(|engine| {
                engine.interrupt_timeline()?;
                let inserted = engine.app.host.floppy().is_some_and(|d| d.inserted());
                engine
                    .app
                    .host
                    .insert_floppy(!inserted)
                    .map_err(|e| e.to_string())?;
                engine.app.refresh();
                Ok(())
            })?,
            ids::FDS_EJECT => {
                let err_msg = t("status.err_open_fds");
                self.worker.call(move |engine| {
                    if engine.app.host.fds_status().is_none() {
                        return Err(err_msg);
                    }
                    engine.interrupt_timeline()?;
                    engine.app.host.fds_eject_disk().map_err(|e| e.to_string())
                })?;
                self.tips.show(t("tip.fds_ejected"));
            }
            ids::FDS_NEXT_SIDE => {
                let err_msg = t("status.err_open_fds");
                let side = self.worker.call(move |engine| {
                    if engine.app.host.fds_status().is_none() {
                        return Err(err_msg);
                    }
                    engine.interrupt_timeline()?;
                    engine
                        .app
                        .host
                        .fds_switch_next_side()
                        .map_err(|e| e.to_string())
                })?;
                self.fds_switched(side);
            }
            ids::VS_COIN1 => {
                self.worker.call(|engine| {
                    engine.interrupt_timeline()?;
                    engine.app.host.insert_vs_coin(0);
                    Ok(())
                })?;
                let message = t("status.vs_coin1");
                self.status = message.clone();
                self.tips.show(message);
            }
            ids::VS_COIN2 => {
                self.worker.call(|engine| {
                    engine.interrupt_timeline()?;
                    engine.app.host.insert_vs_coin(1);
                    Ok(())
                })?;
                let message = t("status.vs_coin2");
                self.status = message.clone();
                self.tips.show(message);
            }
            ids::VS_SERVICE => {
                self.worker.call(|engine| {
                    engine.interrupt_timeline()?;
                    engine.app.host.press_vs_service_button();
                    Ok(())
                })?;
                let message = t("status.vs_service");
                self.status = message.clone();
                self.tips.show(message);
            }
            ids::DIP_SWITCHES => {
                let media = self.media();
                if media.path.is_some()
                    && media.song.is_none()
                    && !media.study_box
                    && media.fds.is_none()
                    && self.window_of_kind("DipSwitches").is_none()
                {
                    let state = DipState::new(media.dip_switch, media.is_vs_system);
                    self.open_window(BusinessWindow::DipSwitches(state), None, false)?;
                }
            }
            ids::FDS_SIDE..=ids::FDS_SIDE_END => {
                let side = i32::from(id - ids::FDS_SIDE);
                let err_msg = t("status.err_open_fds");
                self.worker.call(move |engine| {
                    if engine.app.host.fds_status().is_none() {
                        return Err(err_msg);
                    }
                    engine.interrupt_timeline()?;
                    engine
                        .app
                        .host
                        .fds_change_disk(side)
                        .map_err(|e| e.to_string())
                })?;
                self.fds_switched(side);
            }
            ids::TAPE_INSERT => {
                if let Some(path) = self.pick(
                    &t("dialog.file.studybox_title"),
                    &t("dialog.file.studybox_label"),
                    "*.studybox",
                    false,
                )? {
                    if self.media().study_box {
                        self.insert_tape(path)?;
                    } else {
                        self.open(path, false)?;
                    }
                }
            }
            ids::TAPE_EJECT => {
                self.stop_recordings()?;
                self.worker.call(|engine| {
                    engine
                        .app
                        .host
                        .study_box_eject_tape()
                        .map_err(|e| e.to_string())?;
                    engine.after_media_change()
                })?;
                self.tips.show(t("tip.tape_ejected"));
            }
            ids::SAVE_STATE | ids::LOAD_STATE => {
                self.state(None, id == ids::SAVE_STATE)?;
            }
            ids::SAVE_STATE_AS | ids::LOAD_STATE_FROM => {
                let save = id == ids::SAVE_STATE_AS;
                if let Some(path) = self.pick(
                    &if save {
                        t("dialog.file.save_state_title")
                    } else {
                        t("dialog.file.load_state_title")
                    },
                    &t("dialog.file.state_label"),
                    "*.state",
                    save,
                )? {
                    self.state(Some(path), save)?;
                }
            }
            ids::SLOT_ITEM..=ids::SLOT_ITEM_END => {
                self.select_slot((id - ids::SLOT_ITEM) as u8);
            }
            ids::SLOT_NEXT | ids::SLOT_PREV => {
                let slot = if id == ids::SLOT_NEXT {
                    (self.slot() + 1) % 10
                } else {
                    (self.slot() + 9) % 10
                };
                self.select_slot(slot);
            }
            ids::SCREENSHOT => {
                if let Some(path) = self.pick(
                    &t("dialog.file.screenshot_title"),
                    &t("dialog.file.screenshot_label"),
                    "*.png",
                    true,
                )? {
                    self.capture_screenshot(&path, false)?;
                }
            }
            ids::SCREENSHOT_1X => {
                if let Some(path) = self.pick(
                    &t("dialog.file.screenshot_1x_title"),
                    &t("dialog.file.screenshot_label"),
                    "*.png",
                    true,
                )? {
                    self.capture_screenshot(&path, true)?;
                }
            }
            ids::RECORD_AVI => {
                if self.recorder.is_some() {
                    let saved = self.stop_avi().inspect_err(|_| self.error_tip("tip.avi_failed"))?;
                    self.show_tip(if saved { "tip.avi_saved" } else { "tip.avi_empty" });
                } else {
                    if self.media().path.is_none() {
                        return Err(t("status.err_open_media_avi"));
                    }
                    if let Some(path) = self.pick(
                        &t("dialog.file.record_avi_title"),
                        &t("dialog.file.record_avi_label"),
                        "*.avi",
                        true,
                    )? {
                        let result = self.start_avi(path);
                        // Cancelling the codec picker leaves the recorder idle.
                        if result.is_err() || self.recorder.is_some() {
                            self.tip_result(result, "tip.avi_started", "tip.avi_failed")?;
                        }
                    }
                }
            }
            ids::RECORD_WAV => {
                if self.wav {
                    let result = self.worker.call(Engine::stop_wav);
                    self.wav = false;
                    let settings = self.apply_live();
                    self.tip_result(result, "tip.wav_saved", "tip.wav_failed")?;
                    settings?;
                } else {
                    if self.media().path.is_none() {
                        return Err(t("status.err_open_media_wav"));
                    }
                    if let Some(path) = self.pick(
                        &t("dialog.file.record_wav_title"),
                        &t("dialog.file.record_wav_label"),
                        "*.wav",
                        true,
                    )? {
                        let result = self.worker.call(move |engine| engine.start_wav(&path));
                        self.tip_result(result, "tip.wav_started", "tip.wav_failed")?;
                        self.wav = true;
                    }
                }
            }
            ids::HISTORY => self.open_history()?,
            ids::MOVIE_RECORD | ids::MOVIE_FM2 | ids::MOVIE_FM2_ZIP | ids::MOVIE_PLAY
            | ids::MOVIE_STOP => self.movie_command(id)?,
            ids::MOVIE_TOGGLE_READ_ONLY => self.toggle_movie_read_only()?,
            ids::INPUT_HUD_PLAYERS_ITEM..=ids::INPUT_HUD_PLAYERS_ITEM_END => {
                self.store
                    .values
                    .set("InputHudPlayers", i32::from(id - ids::INPUT_HUD_PLAYERS_ITEM) + 1);
                self.overlay_key = None;
                self.save_preferences();
                self.menu_dirty = true;
            }
            ids::CHEATS => self.open_cheats()?,
            ids::NSF_LIST => self.open_nsf_list()?,
            ids::HEADER_EDITOR => self.open_header()?,
            ids::BARCODE => {
                if self.media().has_barcode_reader {
                    self.open_window(BusinessWindow::Barcode(BarcodeState::default()), None, false)?;
                }
            }
            ids::KEYBOARD_MODE => self.router.toggle_keyboard_mode(),
            ids::PLAY_TAPE | ids::RECORD_TAPE => {
                if self.media().has_data_recorder {
                    let record = id == ids::RECORD_TAPE;
                    let tape = if record {
                        self.pick_tape_destination()?
                    } else {
                        self.pick(&t("menu.emu.play_tape"), &t("dialog.file.tape_label"), "*.tap;*.wav", false)?
                            .map(tape_file).transpose()?
                    };
                    if let Some((path, format)) = tape {
                        if self.stop_data_recorder()? {
                            self.worker.call(move |engine| {
                                engine.interrupt_timeline()?;
                                if record {
                                    engine.app.record_tape(path, format)
                                } else {
                                    engine.app.play_tape(&path, format)
                                }
                            })?;
                            self.status.clear();
                            self.tips.show(t(if record {
                                "status.tape_recording"
                            } else {
                                "status.tape_playing"
                            }));
                        }
                    }
                }
            }
            ids::STOP_TAPE => {
                if self.stop_data_recorder()? {
                    let message = t("status.tape_stopped");
                    self.log(message.clone());
                    self.tips.show(message);
                }
            }
            ids::PER_GAME_SAVE => self.update_per_game(true)?,
            ids::PER_GAME_CLEAR => self.update_per_game(false)?,
            ids::SCALE_ITEM..=ids::SCALE_ITEM_END => {
                let scale = i32::from(id - ids::SCALE_ITEM) + 1;
                self.store.values.set("Scale", scale);
                self.save_preferences();
                // Re-selecting the checked item also undoes a manual resize.
                self.window_preset = WindowPreset::Requested;
                self.resize_normal_client()?;
            }
            ids::FULLSCREEN => {
                self.toggle_fullscreen()?;
                self.show_tip(if self.fullscreen {
                    "tip.fullscreen_on"
                } else {
                    "tip.fullscreen_off"
                });
            }
            ids::ALWAYS_ON_TOP => {
                let enabled = !self.store.values.always_on_top();
                if let Err(error) = self.set_always_on_top(enabled) {
                    let _ = self.set_always_on_top(!enabled);
                    return Err(error);
                }
                self.store.values.set("AlwaysOnTop", enabled);
                self.save_preferences();
            }
            ids::COMPOSITE_ITEM..=ids::COMPOSITE_ITEM_END => {
                let mode = ids::COMPOSITE_MODES[(id - ids::COMPOSITE_ITEM) as usize];
                self.store.values.set("CompositeVideo", mode);
                self.apply_live()?;
                self.apply_video();
                self.save_preferences();
            }
            ids::COMPOSITE_MERGE => {
                let merge = !self.store.values.flag("CompositeMergeFields", false);
                self.store.values.set("CompositeMergeFields", merge);
                self.apply_live()?;
                self.save_preferences();
            }
            ids::ASPECT_ITEM..=ids::ASPECT_ITEM_END => {
                if self.aspect_locked() {
                    self.log(t("status.aspect_locked"));
                    return Ok(());
                }
                self.store
                    .values
                    .set("AspectRatio", i32::from(id - ids::ASPECT_ITEM));
                self.save_preferences();
                self.apply_video();
            }
            ids::PALETTE_ITEM..=ids::PALETTE_ITEM_END => {
                let index = (id - ids::PALETTE_ITEM) as usize;
                let name = yukines_bridge::tools::PALETTE_PRESETS[index].name;
                let mut cfg = self.media().effective(&self.store.values, None);
                cfg.set("PaletteName", name);
                cfg.set("PaletteFile", "");
                self.commit_dialog_config(cfg)?;
                self.apply_live()?;
                self.apply_video();
            }
            ids::PALETTE_FROM_FILE => {
                if let Some(path) = self.pick(
                    &t("dialog.file.palette_title"),
                    &t("dialog.file.palette_label"),
                    "*.pal",
                    false,
                )? {
                    let mut cfg = self.media().effective(&self.store.values, None);
                    cfg.set("PaletteName", "From File");
                    cfg.set("PaletteFile", path);
                    self.commit_dialog_config(cfg)?;
                    self.apply_live()?;
                    self.apply_video();
                }
            }
            ids::PALETTE_EDITOR => self.open_palette(None)?,
            ids::COLOR_TUNING => self.open_color_tuning(None)?,
            ids::LOAD_SLANG => {
                if let Some(path) = self.pick(
                    &t("dialog.file.load_slang_title"),
                    &t("dialog.file.slang_label"),
                    "*.slangp",
                    false,
                )? {
                    self.select_shader(ShaderSource::RetroArch(manager::config_path(&self.dir, &path)));
                    self.show_tip("tip.shader_loaded");
                }
            }
            ids::CLEAR_PRESETS => {
                self.store.values.clear_recent_presets();
                self.save_preferences();
                self.show_tip("tip.shader_cleared");
            }
            ids::SHADER_PARAMETERS => {
                if self.window_of_kind("Shader Parameters").is_none() {
                    if let Some(state) = self.view.display().shader_parameter_editor() {
                        self.open_window(BusinessWindow::ShaderParameters(state), None, false)?;
                    }
                }
            }
            ids::RELOAD_SLANG => {
                self.cancel_shader_parameter_editor();
                self.view.reload_shader()?;
                self.show_tip("tip.shader_reloaded");
            }
            ids::SHOW_FPS => {
                let value = !self.store.values.flag("ShowFpsOsd", false);
                self.store.values.set("ShowFpsOsd", value);
                self.overlay_key = None;
                self.save_preferences();
            }
            ids::SHOW_INPUT => {
                let value = !self.store.values.flag("ShowInputOsd", false);
                self.store.values.set("ShowInputOsd", value);
                self.overlay_key = None;
                self.save_preferences();
            }
            ids::SHOW_FRAME_COUNTER => {
                let value = !self.store.values.flag("ShowFrameCounterOsd", false);
                self.store.values.set("ShowFrameCounterOsd", value);
                self.overlay_key = None;
                self.save_preferences();
            }
            ids::SHOW_LAG_COUNTER => {
                let value = !self.store.values.flag("ShowLagCounterOsd", false);
                self.store.values.set("ShowLagCounterOsd", value);
                self.overlay_key = None;
                self.save_preferences();
            }
            ids::SHOW_MOVIE_STATUS => {
                let value = !self.store.values.flag("ShowMovieStatusOsd", false);
                self.store.values.set("ShowMovieStatusOsd", value);
                self.overlay_key = None;
                self.save_preferences();
            }
            ids::RTA_MODE => {
                let enabled = !self.store.values.flag("RtaMode", false);
                self.store.values.set("RtaMode", enabled);
                self.overlay_key = None;
                self.save_preferences();
            }
            ids::RTA_TIMER => {
                let enabled = !self.store.values.flag("RtaTimerEnabled", false);
                self.store.values.set("RtaTimerEnabled", enabled);
                self.apply_timer_config();
                self.overlay_key = None;
                self.save_preferences();
            }
            ids::RESET_LAG_COUNTER => {
                let media = self.media();
                if media.path.is_some() && media.song.is_none() {
                    self.worker.call(Engine::reset_lag_count)?;
                    self.overlay_key = None;
                    self.tips.show(t("tip.lag_reset"));
                }
            }
            ids::VSYNC => {
                let vsync = !self.store.values.flag("VideoVSync", false);
                self.store.values.set("VideoVSync", vsync);
                let (w, h) = (self.view.layout.target_w, self.view.layout.target_h);
                self.view.resize(w, h, vsync)?;
                self.apply_live()?;
                self.apply_video();
                self.save_preferences();
            }
            ids::LANGUAGE_ITEM..=ids::LANGUAGE_ITEM_END => {
                let index = usize::from(id - ids::LANGUAGE_ITEM);
                let languages = i18n::available_languages();
                if let Some(lang) = languages.get(index) {
                    self.switch_language(&lang.code)?;
                    let label = if self.view.display().overlay_mode() == OverlayMode::Nsf {
                        &lang.code
                    } else {
                        &lang.name
                    };
                    self.tips.show(self.tip_text("tip.language_changed", &[("lang", label)]));
                }
            }
            ids::SETTINGS_GENERAL => self.open_settings(settings::TAB_GENERAL)?,
            ids::SETTINGS_VIDEO => self.open_settings(settings::TAB_VIDEO)?,
            ids::SETTINGS_AUDIO => self.open_settings(settings::TAB_AUDIO)?,
            ids::SETTINGS_INPUT => self.open_settings(settings::TAB_INPUT)?,
            ids::SETTINGS_SHORTCUTS => self.open_settings(settings::TAB_SHORTCUTS)?,
            ids::SETTINGS_RTA => self.open_settings(settings::TAB_RTA)?,
            ids::SETTINGS_TIMER => self.open_settings(settings::TAB_TIMER)?,
            ids::SHOW_LOG => self.open_log()?,
            ids::PERIPHERAL_GUIDE => self.open_peripheral_guide(None)?,
            ids::ABOUT => self.open_settings(settings::TAB_ABOUT)?,
            ids::SKIN_NONE | ids::SKIN_RETURN_NORMAL => {
                self.show_normal()?;
                self.store.values.set("SkinPath", "");
                self.save_preferences();
            }
            ids::SKIN_ITEM..=ids::SKIN_ITEM_END => {
                let index = (id - ids::SKIN_ITEM) as usize;
                let skins = manager::available_skins();
                if let Some(entry) = skins.get(index) {
                    self.show_skin(Path::new(&entry.path))?;
                }
            }
            ids::SKIN_CUSTOM => {
                if let Some(path) = self.pick(
                    &t("dialog.file.open_skin_title"),
                    &t("dialog.file.open_skin_label"),
                    "*.json",
                    false,
                )? {
                    self.show_skin(&path)?;
                }
            }
            ids::SKIN_OPACITY_ITEM..=ids::SKIN_OPACITY_ITEM_END => {
                let value = ids::OPACITIES[(id - ids::SKIN_OPACITY_ITEM) as usize];
                if let Some(skin) = self.skin_id() {
                    manager::set_skin_override(
                        &mut self.store.values,
                        &skin,
                        "SkinOpacity",
                        value,
                    );
                }
                self.save_preferences();
                self.apply_skin_visuals()?;
            }
            ids::VIEWPORT_OPACITY_ITEM..=ids::VIEWPORT_OPACITY_ITEM_END => {
                let value = ids::OPACITIES[(id - ids::VIEWPORT_OPACITY_ITEM) as usize];
                if let Some(skin) = self.skin_id() {
                    manager::set_skin_override(&mut self.store.values, &skin, "Opacity", value);
                }
                self.save_preferences();
                self.apply_skin_visuals()?;
            }
            ids::SKIN_SIZE_ITEM..=ids::SKIN_SIZE_ITEM_END => {
                let value = ids::SCALES[(id - ids::SKIN_SIZE_ITEM) as usize];
                if let Some(skin) = self.skin_id() {
                    manager::set_skin_override(&mut self.store.values, &skin, "Scale", value);
                }
                self.save_preferences();
                self.apply_skin_visuals()?;
            }
            ids::SKIN_DEFAULTS => {
                if let Some(skin) = self.skin_id() {
                    manager::clear_skin_overrides(&mut self.store.values, &skin);
                }
                self.save_preferences();
                self.apply_skin_visuals()?;
            }
            _ => {}
        }
        Ok(())
    }

    fn shortcut(&mut self, action: &str) -> Result<(), String> {
        if let Some(index) = menus::WINDOW_SCALE_ACTIONS.iter().position(|&name| name == action) {
            if self.skin.is_none() && !self.fullscreen {
                self.menu_dirty = true;
                self.command(ids::SCALE_ITEM + index as u16)?;
            }
            return Ok(());
        }
        if let Some((slot, save)) = slot_shortcut_target(action) {
            return self.state_in_slot(None, slot, save);
        }
        if let Some(command) = command_from_action(action) {
            return self.timer_command(command, TimerTriggerSource::Keyboard);
        }
        let id = match action {
            "Open" => ids::OPEN,
            "Settings" => ids::SETTINGS_GENERAL,
            "Fullscreen" => ids::FULLSCREEN,
            "ExitFullscreen" if self.fullscreen => ids::FULLSCREEN,
            "Pause" => ids::PAUSE,
            "SoftReset" => ids::SOFT_RESET,
            "HardReset" => ids::HARD_RESET,
            "SaveState" => ids::SAVE_STATE,
            "LoadState" => ids::LOAD_STATE,
            "Screenshot" => ids::SCREENSHOT,
            "ToggleAviRecording" => ids::RECORD_AVI,
            "ToggleMovieRecording" => {
                let media = self.media();
                if media.movie_recording || media.movie_playing {
                    ids::MOVIE_STOP
                } else if media.path.is_some() && media.song.is_none() && media.tape_status == TapeStatus::Stopped {
                    ids::MOVIE_RECORD
                } else {
                    return Ok(());
                }
            }
            "SlotNext" => ids::SLOT_NEXT,
            "SlotPrev" => ids::SLOT_PREV,
            "FrameAdvance" => ids::FRAME_ADVANCE,
            "FdsNextSide" => ids::FDS_NEXT_SIDE,
            "VsInsertCoin1" => ids::VS_COIN1,
            "VsInsertCoin2" => ids::VS_COIN2,
            "VsServiceButton" => ids::VS_SERVICE,
            "ToggleFrameCounter" => ids::SHOW_FRAME_COUNTER,
            "ToggleLagCounter" => ids::SHOW_LAG_COUNTER,
            "ResetLagCounter" => ids::RESET_LAG_COUNTER,
            "ToggleMovieReadOnly" => ids::MOVIE_TOGGLE_READ_ONLY,
            "StopMovie" => ids::MOVIE_STOP,
            _ => return Ok(()),
        };
        self.menu_dirty = true;
        self.command(id)
    }

    fn media(&self) -> MediaStatus {
        self.worker
            .published
            .lock()
            .expect("published frame poisoned")
            .media
            .clone()
    }

    fn skin_id(&self) -> Option<String> {
        self.skin.as_ref().map(|skin| skin.definition.id.clone())
    }

    fn aspect_locked(&self) -> bool {
        self.skin
            .as_ref()
            .is_some_and(|skin| skin.definition.aspect_ratio.is_some())
    }

    fn owner(&self) -> WindowId {
        self.view
            .skin
            .as_ref()
            .filter(|skin| skin.is_visible())
            .map_or(self.main_window, |skin| skin.window())
    }

    fn set_log_owner(&self, owner: WindowId) {
        if let Some(log) = self.log_window.and_then(|id| self.dialog_window(id)) {
            log.set_owner(owner);
        }
    }

    fn slot(&self) -> u8 {
        self.store.values.int("StateSlot", 0).clamp(0, 9) as u8
    }

    fn select_slot(&mut self, slot: u8) {
        self.store.values.set("StateSlot", slot);
        self.save_preferences();
        self.tips.show(self.tip_text("status.slot", &[("slot", &(slot + 1).to_string())]));
    }

    fn fds_switched(&mut self, side: i32) {
        let disk = (side / 2 + 1).to_string();
        let letter = if side % 2 == 0 { "A" } else { "B" };
        let label = tf("menu.emu.fds_disk_side", &[("disk", &disk), ("side", letter)]);
        self.status = tf("status.fds_switched", &[("side", &label)]);
        self.tips.show(self.status.clone());
    }

    // Resolve the viewport language once per action. Native status text and
    // dialogs always use the selected interface language.
    fn tip_text(&self, key: &str, args: &[(&str, &str)]) -> String {
        if self.view.display().overlay_mode() == OverlayMode::Nsf {
            i18n::english_format(key, args)
        } else {
            tf(key, args)
        }
    }

    fn show_tip(&mut self, key: &str) {
        self.tips.show(self.tip_text(key, &[]));
    }

    fn error_tip(&mut self, key: &str) {
        self.tips.error(self.tip_text(key, &[]));
    }

    // Keep diagnostic details in the status bar and show a short localized
    // result in the viewport only after the operation actually completes.
    fn tip_result(&mut self, result: Result<(), String>, success: &str, failure: &str) -> Result<(), String> {
        if result.is_ok() {
            self.show_tip(success);
        } else {
            self.error_tip(failure);
        }
        result
    }

    fn toggle_pause(&self) {
        if self.worker.pause.load() & pause_bits::USER != 0 {
            self.worker.pause.clear_bits(pause_bits::USER);
        } else {
            self.worker.pause.set_bits(pause_bits::USER);
        }
    }

    fn pick(
        &mut self,
        title: &str,
        label: &str,
        patterns: &str,
        save: bool,
    ) -> Result<Option<PathBuf>, String> {
        let kind = match patterns {
            "*.state" => Some(DataDirectory::States),
            "*.png" if save => Some(DataDirectory::Screenshots),
            "*.avi" if save => Some(DataDirectory::Avi),
            "*.wav" if save => Some(DataDirectory::Wav),
            "*.cht" | "*.cht;*.xml;*.json" => Some(DataDirectory::Cheats),
            _ => None,
        };
        let directory = kind.map_or(Ok(None), |kind| {
            kind.for_dialog(&self.store.values, &self.dir, save)
        });
        directory.and_then(|directory| {
            self.with_modal_pause(|app| {
                choose_file_in(
                    app.owner(),
                    title,
                    label,
                    patterns,
                    &t("common.all_files"),
                    save,
                    directory.as_deref(),
                )
            })
        }).inspect_err(|_| {
            let key = match kind {
                Some(DataDirectory::States) if save => "tip.file_save_failed",
                Some(DataDirectory::States) => "tip.file_load_failed",
                Some(DataDirectory::Screenshots) => "tip.screenshot_failed",
                Some(DataDirectory::Avi) => "tip.avi_failed",
                Some(DataDirectory::Wav) => "tip.wav_failed",
                _ => return,
            };
            self.error_tip(key);
        })
    }

    fn with_modal_pause<T>(&mut self, action: impl FnOnce(&Self) -> T) -> T {
        self.clear_input();
        let already_modal = self.worker.pause.load() & pause_bits::MODAL != 0;
        self.worker.pause.set_bits(pause_bits::MODAL);
        let result = action(self);
        if !already_modal {
            self.worker.pause.clear_bits(pause_bits::MODAL);
        }
        result
    }

    fn ask(&mut self, title: &str, message: &str) -> bool {
        self.clear_input();
        self.worker.pause.set_bits(pause_bits::MODAL);
        let answer = confirm(self.owner(), title, message);
        self.worker.pause.clear_bits(pause_bits::MODAL);
        answer
    }

    fn pick_tape_destination(&mut self) -> Result<Option<(PathBuf, TapeFormat)>, String> {
        self.pick(&t("menu.emu.record_tape"), &t("dialog.file.tape_label"), "*.tap;*.wav", true)?
            .map(tape_file).transpose()
    }

    fn stop_data_recorder(&mut self) -> Result<bool, String> {
        let media = self.media();
        if media.tape_status == TapeStatus::Stopped {
            return Ok(true);
        }
        let destination = if media.tape_status == TapeStatus::Recording && !media.tape_has_destination {
            let Some(path) = self.pick_tape_destination()? else { return Ok(false) };
            Some(path)
        } else {
            None
        };
        self.worker.call(move |engine| engine.app.stop_tape(destination))?;
        Ok(true)
    }

    fn can_discard_floppy(&mut self) -> Result<bool, String> {
        let Some(floppy) = self.media().floppy else {
            return Ok(true);
        };
        let dirty = self
            .worker
            .call(|engine| Ok(engine.app.host.floppy().is_some_and(|d| d.dirty())))?;
        let title = strip_menu_mnemonic(&menus::floppy_title(floppy.unit));
        Ok(!dirty || self.ask(&title, &t("dialog.sb_replace")))
    }

    fn open(&mut self, path: PathBuf, study_bios: bool) -> Result<(), String> {
        self.begin_open(path, study_bios, None)
    }

    fn begin_open(&mut self, path: PathBuf, study_bios: bool, tape: Option<PathBuf>) -> Result<(), String> {
        let path = std::path::absolute(path).map_err(|e| e.to_string())?;
        let mut boot = self.store.values.effective(Some(&path), None).boot(&self.bios_dir);
        if let Some(bios) = &self.study_bios_override {
            boot.bios.study_box_bios_path = bios.to_string_lossy().into_owned();
        }
        let prepared = self.worker.call(move |_| PreparedMedia::read(path, &boot, study_bios))?;
        if prepared.patches().len() > 1 {
            self.open_window(BusinessWindow::Patch(PatchPicker::new(prepared, tape)), None, false)?;
            return Ok(());
        }
        self.finish_open(prepared, tape)
    }

    fn finish_picker(&mut self, index: usize, accepted: bool, skip: bool) -> Result<(), String> {
        let window = self.dialogs.remove(index);
        let BusinessWindow::Patch(mut picker) = window.window else { unreachable!() };
        drop(window.native);
        let tape = picker.tape.take();
        if let Some(media) = picker.finish(accepted, skip)? {
            self.finish_open(media, tape)?;
        }
        Ok(())
    }

    fn finish_open(&mut self, prepared: PreparedMedia, tape: Option<PathBuf>) -> Result<(), String> {
        if !self.can_discard_floppy()? {
            return Ok(());
        }
        self.stop_recordings()?;
        self.clear_input();
        let media = prepared.path().to_owned();
        let config = self.store.values.clone();
        let warning = self.worker.call(move |engine| {
            let warning = engine
                .app
                .open_prepared(prepared, &config)?;
            let mut live = engine.app.host.live_config().clone();
            let effective = engine.app.media.effective(&config, None);
            engine.configure_audio(&mut live, &effective);
            engine.history.configure(&effective, engine.app.host.target_fps());
            engine.after_media_change()?;
            Ok(warning)
        })?;
        if let Some(message) = warning {
            self.log(message);
        }
        self.router.reset_speed_toggles();
        self.router.set_keyboard_connected(false);
        self.tips.clear();
        self.worker.pause.clear_bits(pause_bits::USER);
        self.apply_video();
        self.clear_overlay()?;
        let mut recent = self.store.values.recent();
        let media = media.to_string_lossy().into_owned();
        recent.retain(|entry| !entry.eq_ignore_ascii_case(&media));
        recent.insert(0, media);
        recent.truncate(10);
        self.store.values.set("RecentRoms", recent);
        self.save_preferences();
        self.cached_slots_used = self.media().slots_used();
        self.menu_dirty = true;
        if let Some(path) = tape {
            self.insert_tape(path)?;
        }
        Ok(())
    }

    fn state(&mut self, path: Option<PathBuf>, save: bool) -> Result<(), String> {
        let slot = self.slot();
        self.state_in_slot(path, slot, save)
    }

    fn state_in_slot(
        &mut self,
        path: Option<PathBuf>,
        slot: u8,
        save: bool,
    ) -> Result<(), String> {
        let quick = path.is_none();
        let slot_number = (slot + 1).to_string();
        let args = [("slot", slot_number.as_str())];
        if quick && !save && self.media().slot_is_empty(slot) {
            self.tips.error(self.tip_text("tip.slot_empty", &args));
            return Err(tf("tip.slot_empty", &args));
        }
        if !save && !self.can_discard_floppy()? {
            return Ok(());
        }
        let result = self.worker.call(move |engine| {
            if !save {
                engine.stop_movie()?;
            }
            engine.state(path, slot, save)
        });
        let (success, failure) = match (quick, save) {
            (true, true) => ("tip.slot_saved", "tip.slot_save_failed"),
            (true, false) => ("tip.slot_loaded", "tip.slot_load_failed"),
            (false, true) => ("tip.file_saved", "tip.file_save_failed"),
            (false, false) => ("tip.file_loaded", "tip.file_load_failed"),
        };
        if let Err(error) = result {
            self.tips.error(self.tip_text(failure, &args));
            return Err(error);
        }
        self.record_race_event(
            if save { RaceEventKind::SaveState } else { RaceEventKind::LoadState },
            TimerTriggerSource::Menu,
            Some(format!("slot {}", slot + 1)),
        );
        if quick && self.slot() != slot {
            self.store.values.set("StateSlot", i32::from(slot));
            self.save_preferences();
        }
        self.cached_slots_used = self.media().slots_used();
        self.menu_dirty = true;
        self.tips.show(self.tip_text(success, &args));
        Ok(())
    }

    fn insert_tape(&mut self, path: PathBuf) -> Result<(), String> {
        self.stop_recordings()?;
        self.worker.call(move |engine| {
            engine
                .app
                .host
                .study_box_load_tape(&path.to_string_lossy())
                .map_err(|e| e.to_string())?;
            engine.after_media_change()
        })
    }

    fn effective(&self, media: &MediaStatus) -> Config {
        let Some(skin) = &self.skin else {
            return media.effective(&self.store.values, None);
        };
        let def = &skin.definition;
        let mut result = media.effective(
            &self.store.values,
            Some((&def.id, def.aspect_ratio)),
        );
        let source = self.store.values.effective_shader(Some((
            &def.id, manager::default_shader(def.default_shader.as_deref()),
        )));
        result.set_shader_source(None, &source);
        result
    }

    fn apply_video(&mut self) {
        let config = self.effective(&self.media());
        let stretch = self
            .skin
            .as_ref()
            .is_some_and(|s| s.definition.viewport.fit == "stretch");
        let previous = self.view.display().shader_generation();
        let settings = self.view.settings_at(&config, stretch, &self.dir);
        self.sync_shader_activation(previous);
        let resize = self.resize_normal_client();
        if let Err(error) = settings.and(resize) {
            self.status = error;
        }
    }

    fn apply_live(&self) -> Result<(), String> {
        let cfg = self.effective(&self.media());
        let devices = cfg.boot(&self.bios_dir);
        self.worker.call(move |engine| {
            let mut boot = engine.app.host.boot_config().clone();
            let reconnect = boot.expansion_device != devices.expansion_device
                || boot.port1_device != devices.port1_device || boot.port2_device != devices.port2_device;
            engine.history.configure(&cfg, engine.app.host.target_fps());
            let dip_changed = boot.dip_switch != devices.dip_switch;
            let mut live = cfg.live();
            if reconnect || dip_changed || live.controller_mode != engine.app.host.live_config().controller_mode {
                engine.interrupt_timeline()?;
            }
            if reconnect || dip_changed || boot.region_mode != devices.region_mode
                || boot.bios.epsm_adpcm_rom_path != devices.bios.epsm_adpcm_rom_path
            {
                if boot.expansion_device != devices.expansion_device {
                    engine.app.stop_tape(None)?;
                    engine.app.host.save_peripheral_storage_disk().map_err(|e| e.to_string())?;
                }
                boot.region_mode = devices.region_mode;
                boot.dip_switch = devices.dip_switch;
                boot.expansion_device = devices.expansion_device;
                boot.port1_device = devices.port1_device;
                boot.port2_device = devices.port2_device;
                boot.bios.epsm_adpcm_rom_path = devices.bios.epsm_adpcm_rom_path;
                if dip_changed && engine.app.host.is_loaded() {
                    engine.app.host.set_dip_switch(devices.dip_switch.unwrap_or(0));
                }
                engine.app.host.set_boot_config(boot);
            }
            if reconnect {
                engine.app.host.reconnect_devices();
            }
            engine.configure_audio(&mut live, &cfg);
            engine.app.host.set_palette(palette(&cfg)?);
            engine
                .app
                .host
                .set_live_config(live)
                .map_err(|e| e.to_string())?;
            engine.refresh_frame();
            Ok(())
        })
    }

    fn update_dip_summary(&self, dialog_id: u32) {
        if let Some(window) = self.window_of(dialog_id) {
            if let (BusinessWindow::DipSwitches(state), Some(native)) =
                (&window.window, window.native.as_ref())
            {
                let val = state.value();
                let summary = tf(
                    "dip.value_summary",
                    &[("hex", &format!("0x{val:02X}")), ("bin", &format!("{val:08b}"))],
                );
                native.set_control_text(dip_dialog::SUMMARY_LABEL, &summary);
            }
        }
    }

    fn apply_dip_switch(&mut self, value: u8, hard_reset: bool) -> Result<(), String> {
        self.worker.call(move |engine| {
            engine.app.media.save_game_dip(value)?;
            engine.interrupt_timeline()?;
            engine.app.host.set_dip_switch(value);
            if hard_reset {
                engine.app.host.reset().map_err(|e| e.to_string())?;
                engine.after_reset()?;
            }
            Ok(())
        })?;
        self.status = tf("status.dip_applied", &[("hex", &format!("0x{value:02X}"))]);
        self.tips.show(self.status.clone());
        Ok(())
    }

    fn show_skin(&mut self, saved: &Path) -> Result<(), String> {
        let resources = yukines_desktop::installation::Installation::current()?.resources;
        let path = manager::resolve_path(&resources, saved);
        let skin = LoadedSkin::load(&path)?;
        if self.fullscreen {
            self.toggle_fullscreen()?;
        }
        let cfg = self.media().effective(
            &self.store.values,
            Some((&skin.definition.id, skin.definition.aspect_ratio)),
        );
        let pos = self
            .view
            .skin
            .as_ref()
            .map(|host| host.artwork_position())
            .unwrap_or((140, 90));
        // Replacing a skin destroys its window and any popup it still owns.
        if self.view.skin.is_some() {
            self.set_log_owner(self.main_window);
        }
        match self
            .view
            .install_skin(&skin, &cfg, self.tx.clone(), pos)
        {
            Ok(()) => {}
            Err(error) => {
                // §4.2: report clearly and fall back to the normal window without crashing.
                self.show_normal()?;
                self.skin = None;
                self.store.values.set("SkinPath", "");
                self.save_preferences();
                return Err(error);
            }
        }
        self.skin = Some(skin);
        let saved = manager::config_path(&resources, &path);
        let saved = saved.to_string_lossy();
        if self.store.values.text("SkinPath", "") != saved {
            self.store.values.set("SkinPath", &saved);
            self.save_preferences();
        }
        self.set_log_owner(self.owner());
        self.sdl_window.hide();
        self.fullscreen = false;
        self.apply_video();
        Ok(())
    }

    fn show_normal(&mut self) -> Result<(), String> {
        self.set_log_owner(self.main_window);
        self.set_host_fullscreen(false)?;
        let (rect, _) = self.normal.sync_layout();
        self.view.normal(
            self.normal.render_target(),
            rect.w as u32,
            rect.h as u32,
            self.store.values.flag("VideoVSync", false),
        )?;
        self.skin = None;
        self.fullscreen = false;
        self.apply_video();
        self.sdl_window.show();
        Ok(())
    }

    fn apply_skin_visuals(&mut self) -> Result<(), String> {
        let Some(skin) = self.skin.clone() else {
            return Ok(());
        };
        let cfg = self.media().effective(
            &self.store.values,
            Some((&skin.definition.id, skin.definition.aspect_ratio)),
        );
        let scale = cfg
            .number("Scale", skin.definition.scale.default)
            .clamp(skin.definition.scale.min, skin.definition.scale.max);
        let opacity = cfg
            .number("Opacity", skin.definition.viewport.opacity)
            .clamp(0.0, 1.0);
        let skin_opacity = cfg.number("SkinOpacity", 1.0).clamp(0.0, 1.0);
        if let Err(error) = self
            .view
            .set_skin_visuals(scale, opacity, skin_opacity)
        {
            self.show_normal()?;
            self.skin = None;
            self.store.values.set("SkinPath", "");
            self.save_preferences();
            return Err(error);
        }
        self.apply_video();
        Ok(())
    }

    fn remember_window_preset(&mut self) {
        if self.window_preset == WindowPreset::Applied(self.view.target_size()) {
            self.window_preset = WindowPreset::Restore;
        }
    }

    fn resize_normal_client(&mut self) -> Result<(), String> {
        let (frame_w, frame_h) = self.view.display_size();
        let aspect = frame_w / frame_h;
        let windowed = self.skin.is_none() && !self.fullscreen;
        self.window_events
            .set_game_aspect(windowed.then_some(aspect), &self.normal);
        if !windowed {
            return Ok(());
        }
        // Round each dimension once, including fractional pixel aspects after rotation.
        let scale = f64::from(self.store.values.window_scale());
        let preset = ((frame_w * scale).round() as u32, (frame_h * scale).round() as u32);
        let current = self.view.target_size();
        let apply_preset = match self.window_preset {
            WindowPreset::Requested => true,
            _ if self.sdl_window.is_maximized() => return Ok(()),
            WindowPreset::Restore => true,
            WindowPreset::Applied(previous) => current == previous && current != preset,
        };
        let (width, height) = if apply_preset {
            preset
        } else {
            // Keep the height from a manual drag when updating the aspect ratio.
            let width = (f64::from(current.1) * aspect).round().max(1.0) as u32;
            if current == preset || current.0 == width {
                return Ok(());
            }
            (width, current.1)
        };
        if let Some(rect) = self.normal.resize_game_area(width as i32, height as i32, apply_preset) {
            self.view.resize(
                rect.w as u32,
                rect.h as u32,
                self.store.values.flag("VideoVSync", false),
            )?;
            self.window_preset = WindowPreset::Applied(preset);
        }
        Ok(())
    }

    fn set_always_on_top(&self, enabled: bool) -> Result<(), String> {
        // Keep the hidden host ready for fullscreen switches, then stack dialogs last.
        self.sdl_window.set_always_on_top(enabled)?;
        if let Some(skin) = &self.view.skin {
            skin.set_always_on_top(enabled)?;
        }
        if let Some(log) = self.log_window.and_then(|id| self.dialog_window(id)) {
            log.set_topmost(enabled)?;
        }
        Ok(())
    }

    fn set_host_fullscreen(&mut self, fullscreen: bool) -> Result<(), String> {
        self.normal.set_window_fullscreen(&self.sdl_window, fullscreen, &self.menu)
    }

    // Show the incoming window before hiding the focused one, so activation
    // stays in the application throughout the handoff.
    fn show_skin_host(&mut self, visible: bool) {
        if visible {
            self.view.set_skin_visible(true);
            self.sdl_window.hide();
        } else {
            self.sdl_window.show();
            self.view.set_skin_visible(false);
        }
    }

    fn toggle_fullscreen(&mut self) -> Result<(), String> {
        self.clear_input();
        let vsync = self.store.values.flag("VideoVSync", false);
        if self.skin.is_some() {
            let skin_cfg = self.media().effective(
                &self.store.values,
                self.skin
                    .as_ref()
                    .map(|skin| (skin.definition.id.as_str(), skin.definition.aspect_ratio)),
            );
            if !self.fullscreen {
                // Skin -> Fullscreen: keep skin state, show the ordinary fullscreen host.
                self.show_skin_host(false);
                let res = self.set_host_fullscreen(true).and_then(|()| {
                    let (rect, _) = self.normal.sync_layout();
                    self.view.attach_normal_surface(
                        self.normal.render_target(),
                        rect.w as u32,
                        rect.h as u32,
                        vsync,
                    )
                });
                if let Err(err) = res {
                    let _ = self.set_host_fullscreen(false);
                    self.show_skin_host(true);
                    let rollback = self.view.restore_skin_surface(&skin_cfg);
                    self.apply_video();
                    return match rollback {
                        Ok(()) => Err(err),
                        Err(rb) => Err(format!("{err}; skin surface rollback also failed: {rb}")),
                    };
                }
                self.fullscreen = true;
                self.apply_video();
            } else {
                // Fullscreen -> Skin: restore the skin host and its own swapchain.
                let res = self.set_host_fullscreen(false).and_then(|()| {
                    self.show_skin_host(true);
                    self.view.restore_skin_surface(&skin_cfg)
                });
                if let Err(err) = res {
                    self.show_skin_host(false);
                    let _ = self.set_host_fullscreen(true);
                    let (rect, _) = self.normal.sync_layout();
                    let rollback = self.view.attach_normal_surface(
                        self.normal.render_target(),
                        rect.w as u32,
                        rect.h as u32,
                        vsync,
                    );
                    self.apply_video();
                    return match rollback {
                        Ok(()) => Err(err),
                        Err(rb) => {
                            Err(format!("{err}; fullscreen surface rollback also failed: {rb}"))
                        }
                    };
                }
                self.fullscreen = false;
                self.apply_video();
            }
            self.set_log_owner(self.owner());
            return Ok(());
        }
        let target = !self.fullscreen;
        if target {
            self.remember_window_preset();
        }
        let res = self.set_host_fullscreen(target).and_then(|()| {
            let (rect, _) = self.normal.sync_layout();
            self.view.resize(rect.w as u32, rect.h as u32, vsync)
        });
        if let Err(err) = res {
            let _ = self.set_host_fullscreen(self.fullscreen);
            let (rect, _) = self.normal.sync_layout();
            let rollback = self.view.resize(rect.w as u32, rect.h as u32, vsync).or_else(|_| {
                self.view.attach_normal_surface(
                    self.normal.render_target(),
                    rect.w as u32,
                    rect.h as u32,
                    vsync,
                )
            });
            self.apply_video();
            return match rollback {
                Ok(()) => Err(err),
                Err(rb) => Err(format!("{err}; surface rollback also failed: {rb}")),
            };
        }
        self.fullscreen = target;
        self.set_log_owner(self.owner());
        self.apply_video();
        Ok(())
    }

    fn handle_nsf_click(&mut self, mapped: Option<(u16, u16)>) -> Result<bool, String> {
        use yukines_desktop::nsf_screen::{hit_test, NsfAction};

        let Some((x, y)) = mapped else {
            return Ok(false);
        };
        let total = self.media().song.map_or(0, |(_, total)| total);
        match hit_test(i32::from(x), i32::from(y), total) {
            NsfAction::None => return Ok(false),
            NsfAction::Previous => self.step_nsf_song(-1)?,
            NsfAction::Next => self.step_nsf_song(1)?,
            NsfAction::PlayPause => self.toggle_pause(),
            NsfAction::TrackList => self.open_nsf_list()?,
            NsfAction::SelectTrack(song) => self.select_nsf_song(song)?,
            action @ (NsfAction::Shuffle | NsfAction::Repeat) => {
                let (key, enabled) = self.worker.call(move |engine| {
                    let host = &mut engine.app.host;
                    let mut live = host.live_config().clone();
                    let (key, flag) = if action == NsfAction::Shuffle {
                        ("NsfShuffle", &mut live.nsf_playback.shuffle)
                    } else {
                        ("NsfRepeat", &mut live.nsf_playback.repeat)
                    };
                    *flag = !*flag;
                    let enabled = *flag;
                    host.set_live_config(live).map_err(|e| e.to_string())?;
                    Ok((key, enabled))
                })?;
                self.store.values.set(key, enabled);
                self.save_preferences();
                self.router.pointer = mapped;
            }
        }
        Ok(true)
    }

    fn step_nsf_song(&mut self, delta: i32) -> Result<(), String> {
        let err_msg = t("status.err_open_nsf");
        self.worker.call(move |engine| {
            let nsf = engine.app.host.nsf_info().ok_or(err_msg)?;
            let total = nsf.total_songs.max(1);
            // Previous restarts after two seconds. Selecting the current song
            // resets its clock, so a second press goes back one track.
            let next = if delta < 0 && nsf.elapsed_ms >= 2_000 {
                nsf.current_song
            } else {
                (nsf.current_song + delta - 1).rem_euclid(total) + 1
            };
            engine
                .app
                .host
                .nsf_select_song(next)
                .map_err(|e| e.to_string())?;
            engine.app.refresh();
            engine.after_media_change()
        })?;
        self.overlay_key = None;
        Ok(())
    }

    fn select_nsf_song(&mut self, song: i32) -> Result<(), String> {
        let err_msg = t("status.err_open_nsf");
        self.worker.call(move |engine| {
            let nsf = engine.app.host.nsf_info().ok_or(err_msg)?;
            let total = nsf.total_songs.max(1);
            let next = song.clamp(1, total);
            engine
                .app
                .host
                .nsf_select_song(next)
                .map_err(|e| e.to_string())?;
            engine.app.refresh();
            engine.after_media_change()
        })?;
        self.overlay_key = None;
        Ok(())
    }

    fn update_per_game(&mut self, save: bool) -> Result<(), String> {
        let Some(stem) = self
            .media()
            .path
            .as_deref()
            .and_then(Path::file_stem)
            .and_then(|s| s.to_str())
            .map(str::to_owned)
        else {
            return Err(t("status.err_open_rom"));
        };
        let config = self.store.values.clone();
        self.worker.call(move |engine| engine.app.media.update_game_profile(&config, save))?;
        if !save {
            self.apply_live()?;
            self.apply_video();
        }
        self.menu_dirty = true;
        let key = if save { "status.per_game_saved" } else { "status.per_game_cleared" };
        let args = [("stem", stem.as_str())];
        self.log(tf(key, &args));
        self.tips.show(self.tip_text(key, &args));
        Ok(())
    }

    fn build_snapshot(&mut self, refresh_disk: bool) -> MenuSnapshot {
        let media = self.media();
        if refresh_disk {
            self.cached_skins = manager::available_skins();
            self.cached_shaders =
                crate::video::shader_lib::discover_display_presets(&shader_dir_or_default());
            self.cached_slots_used = media.slots_used();
        }
        let cfg = &media.effective(&self.store.values, None);
        let mut snapshot = MenuSnapshot::default();
        fill_config_snapshot(
            &mut snapshot,
            cfg,
            &self.cached_skins,
            &self.cached_shaders,
            if refresh_disk {
                i18n::available_languages()
            } else {
                i18n::cached_languages()
            },
        );
        let source = self.view.display().active_shader();
        snapshot.shader = source.builtin_name().unwrap_or_default().to_owned();
        snapshot.active_preset = match source {
            ShaderSource::RetroArch(path) => Some(manager::config_path(&self.dir, &path)),
            _ => None,
        };
        snapshot.can_reload_preset = self.view.display().reload_path().is_some();
        snapshot.can_edit_shader_parameters = self.view.display().has_shader_parameters();
        snapshot.recent = cfg.recent();
        snapshot.movie_active = media.movie_playing || media.movie_recording;
        snapshot.has_media = media.path.is_some();
        snapshot.patched = media.patched;
        snapshot.is_fds = media.fds.is_some();
        snapshot.floppy = media.floppy;
        snapshot.is_vs_system = media.is_vs_system;
        snapshot.is_playchoice = media.playchoice_seconds.is_some();
        if let Some(fds) = media.fds {
            snapshot.fds_sides = fds.side_count as i32;
            snapshot.fds_current = fds.current_side;
            snapshot.fds_pending = fds.pending_side;
        }
        snapshot.is_studybox = media.study_box;
        snapshot.has_tape = media.tape;
        snapshot.has_barcode_reader = media.has_barcode_reader;
        snapshot.keyboard_mode = self.router.keyboard_mode();
        snapshot.has_data_recorder = media.has_data_recorder;
        snapshot.tape_status = media.tape_status;
        snapshot.is_nsf = media.song.is_some();
        snapshot.paused = self.worker.pause.is_paused();
        snapshot.fast = self.router.fast_toggle;
        snapshot.slow = self.router.slow_toggle;
        snapshot.recording_avi = self.recorder.is_some();
        snapshot.recording_wav = self.wav;
        snapshot.fullscreen = self.fullscreen;
        let fixed = self
            .skin
            .as_ref()
            .and_then(|skin| skin.definition.aspect_ratio);
        snapshot.aspect = manager::effective_aspect(cfg, fixed);
        snapshot.aspect_locked = !manager::aspect_editable(fixed);
        snapshot.active_skin = self.skin.as_ref().map(|skin| skin.definition.id.clone());
        snapshot.active_skin_scale = self
            .skin
            .as_ref()
            .and_then(|skin| self.view.skin.as_ref().map(|host| (skin, host)))
            .map_or(1.0, |(_, host)| host.scale());
        snapshot.active_skin_viewport_opacity = self
            .view
            .skin
            .as_ref()
            .map_or(1.0, |host| host.viewport_opacity());
        snapshot.active_skin_opacity = self
            .view
            .skin
            .as_ref()
            .map_or(1.0, |host| host.skin_opacity());
        snapshot.skin_scale_min = self
            .skin
            .as_ref()
            .map_or(0.35, |skin| skin.definition.scale.min);
        snapshot.skin_scale_max = self
            .skin
            .as_ref()
            .map_or(1.5, |skin| skin.definition.scale.max);
        snapshot.config_blocked = self.store.issue().is_some_and(|issue| {
            issue.contains("Could not") || issue.contains("Retry")
        });
        snapshot.config_notice = self.store.issue().map(str::to_owned);
        snapshot.slots_used = self.cached_slots_used;
        snapshot
    }

    fn refresh_menu_snapshot(&mut self, refresh_disk: bool) {
        let snapshot = self.build_snapshot(refresh_disk);
        if let Ok(mut guard) = self.snapshot.lock() {
            *guard = snapshot;
        }
        self.menu_dirty = false;
        self.last_snapshot_refresh = Instant::now();
    }

    fn update_overlay_from(
        &mut self,
        snapshot: &crate::desktop_view::PresentSnapshot,
    ) -> Result<(), String> {
        let media = &snapshot.media;
        let revision = snapshot.revision;
        let frame_count = snapshot.frame_count;
        let lag_count = snapshot.lag_count;
        let last_frame_lagged = snapshot.last_frame_lagged;
        let movie_status = snapshot.movie_osd;
        let active_pads = snapshot.active_pads;
        let active_turbo = snapshot.active_turbo;
        let active_regular = snapshot.active_regular;
        let now = Instant::now();
        if snapshot.media_epoch != self.last_media_epoch {
            self.last_media_epoch = snapshot.media_epoch;
            self.rta_banner_until = Some(now + Duration::from_secs(4));
        }
        self.last_revision = revision;
        if let Some(mut nsf) = media.nsf_frame(&snapshot.spectrum) {
            let song = nsf.panel.state.song;
            if let Some(id) = self.window_of_kind("NsfTrackList") {
                if let Some(BusinessWindow::Nsf(state)) =
                    self.window_mut(id).map(|window| &mut window.window)
                {
                    if state.current != song {
                        state.follow(song);
                        self.sync_native(id)?;
                    }
                }
            }
            nsf.panel.state.paused = self.worker.pause.is_paused();
            nsf.panel.tip = self.tips.current(now)
                .map(|(message, error)| (message.to_owned(), error))
                .or_else(|| {
                    let (x, y) = self.router.pointer?;
                    nsf.panel.state.mode_hint(x, y).map(|hint| (hint, false))
                });
            self.overlay_key = None;
            self.osd_renderer = Default::default();
            return self.view.set_overlay(Some(Overlay::Nsf(nsf)));
        }

        // HUD preferences are global. Rebuilding a game and skin profile
        // here would copy the entire settings tree on every presentation.
        let cfg = &self.store.values;
        let input_players = cfg.int("InputHudPlayers", 1).clamp(1, 4) as u8;
        let rta = cfg.flag("RtaMode", false);
        let (show_fps, show_input, show_frame_counter, show_lag_counter, show_movie_status) = if rta {
            (
                cfg.flag("RtaShowSpeed", true),
                cfg.flag("RtaShowInput", true),
                cfg.flag("RtaShowFrame", true),
                cfg.flag("RtaShowLag", true),
                cfg.flag("RtaShowMovie", true),
            )
        } else {
            (
                cfg.flag("ShowFpsOsd", false),
                cfg.flag("ShowInputOsd", false),
                cfg.flag("ShowFrameCounterOsd", false),
                cfg.flag("ShowLagCounterOsd", false),
                cfg.flag("ShowMovieStatusOsd", false),
            )
        };
        let rta_info = if rta {
            yukines_desktop::rta::build_info(cfg, media.rta.as_ref())
        } else {
            osd::RtaInfo::default()
        };
        let rta_banner = if rta && self.rta_banner_until.is_some_and(|until| now < until) {
            media
                .rta
                .as_ref()
                .map(|info| osd::RtaBanner {
                    lines: yukines_desktop::rta::build_banner(info).lines,
                })
                .filter(|banner| !banner.lines.is_empty())
        } else {
            self.rta_banner_until = None;
            None
        };
        let has_banner = rta_banner
            .as_ref()
            .is_some_and(|banner| !banner.lines.is_empty());
        let timer_cfg = self.rta_timer.config();
        let timer_hud = if timer_cfg.enabled && media.path.is_some() && media.song.is_none() {
            let rows = timer_rows(&self.rta_timer.snapshot(), timer_cfg);
            (!rows.is_empty()).then_some(osd::TimerHud {
                rows,
                position: timer_cfg.position.index() as u8,
                offset_x: timer_cfg.offset_x,
                offset_y: timer_cfg.offset_y,
                scale_percent: timer_cfg.scale_percent,
                background_opacity: timer_cfg.background_opacity,
                show_background: timer_cfg.show_background,
                show_border: timer_cfg.show_border,
                show_shadow: timer_cfg.show_shadow,
            })
        } else {
            None
        };
        let tip = self.tips.current(now);
        if tip.is_none()
            && !show_fps
            && !show_input
            && !show_frame_counter
            && !show_lag_counter
            && !show_movie_status
            && !has_banner
            && rta_info.tag.is_none()
            && rta_info.lines.is_empty()
            && timer_hud.is_none()
        {
            if self.overlay_key.is_some() || self.view.display().overlay_present() {
                self.clear_overlay()?;
            }
            return Ok(());
        }
        let pads = active_pads.map(u16::from);
        let turbo = active_turbo;
        let osd_state = OsdState {
            show_fps,
            fps: self.fps,
            show_frame_counter,
            frame_count,
            show_lag_counter,
            lag_count,
            last_frame_lagged,
            show_movie_status,
            movie_status,
            movie_read_only: media.movie_read_only,
            show_input,
            input_players,
            pads,
            turbo,
            regular: active_regular,
            enabled: media.path.is_some(),
            rta,
            rta_position: cfg.int("RtaHudPosition", 0).clamp(0, 3) as u8,
            rta_opacity: cfg.int("RtaOpacity", 100).clamp(20, 100) as u8,
            rta_turbo_color: cfg.flag("RtaTurboColor", true),
            rta_info,
            rta_banner,
            timer: timer_hud,
        };
        // Compose in viewport coordinates after filters, rotation and flipping.
        let (layer_w, layer_h) = osd::raster_size(self.view.target_size());
        let layout = osd::layout_with_tip(&osd_state, layer_w as i32, layer_h as i32, tip);
        if layout.is_empty() {
            if self.overlay_key.is_some() || self.view.display().overlay_present() {
                self.clear_overlay()?;
            }
            return Ok(());
        }
        let key = hash_osd(layer_w, layer_h, &layout);
        if self.overlay_key != Some(key) {
            let rgba = crate::video::overlay::osd(
                &mut self.osd_renderer,
                &layout,
                layer_w as i32,
                layer_h as i32,
            )?;
            self.view.set_overlay(Some(Overlay::Osd(rgba)))?;
            self.overlay_key = Some(key);
        }
        Ok(())
    }

    fn capture_screenshot(&mut self, path: &Path, raw: bool) -> Result<(), String> {
        let result = self.save_screenshot(path, raw);
        self.tip_result(result, "tip.screenshot_saved", "tip.screenshot_failed")
    }

    fn save_screenshot(&self, path: &Path, raw: bool) -> Result<(), String> {
        if !raw {
            if let Ok((w, h, rgba)) = self.view.capture() {
                return crate::probe::save_rgba_png(path, w, h, &rgba);
            }
        }
        self.worker.frame().save_png(path)
    }

    fn start_avi(&mut self, path: PathBuf) -> Result<(), String> {
        use yukines_desktop::avi_recorder::AviCodec;
        let cfg = self.effective(&self.media());
        let factor = cfg.int("RecordResolution", 1).clamp(1, 2) as u32;
        let mut codec = AviCodec::from_config(&cfg);
        if let AviCodec::Vfw(None) = codec {
            let selected = self.with_modal_pause(|app| {
                let (width, height) = app.worker.published.lock()
                    .expect("published frame poisoned").frame.size;
                yukines_native_ui::vfw::Config::choose(app.owner(), width * factor, height * factor)
            })?;
            let Some(config) = selected else {
                return Ok(());
            };
            codec = if config.is_uncompressed() {
                AviCodec::Rgb24
            } else {
                AviCodec::Vfw(Some(config))
            };
        }
        self.recorder = Some(recording::start(
            &self.worker,
            path,
            factor,
            codec,
            Duration::ZERO,
        )?);
        Ok(())
    }

    // The writer discards empty volumes when recording is stopped while paused.
    fn stop_avi(&mut self) -> Result<bool, String> {
        if let Some(recorder) = self.recorder.take() {
            let result = recording::finish(&self.worker, recorder);
            // Apply deferred audio format changes even if the disk writer failed.
            let settings = self.apply_live();
            let (_, summary) = result?;
            if let Some(reason) = summary.failure_reason {
                return Err(reason);
            }
            if !summary.bad_seq_errors.is_empty() {
                return Err(summary.bad_seq_errors.join("; "));
            }
            settings?;
            return Ok(summary.total_frames > 0);
        }
        Ok(false)
    }

    fn stop_recordings(&mut self) -> Result<(), String> {
        self.worker.call(Engine::stop_movie)?;
        let avi = self.stop_avi();
        let wav = if self.wav {
            self.wav = false;
            let result = self.worker.call(Engine::stop_wav);
            result.and(self.apply_live())
        } else {
            Ok(())
        };
        avi.and(wav)
    }

    fn save_preferences(&mut self) {
        self.menu_dirty = true;
        if let Err(error) = self.store.save() {
            self.status = error.to_string();
        }
    }

    fn update_status(&mut self) {
        let (media, fast, slow, wav_failed, worker_tip) = {
            let mut frame = self
                .worker
                .published
                .lock()
                .expect("published frame poisoned");
            if let Some(error) = frame.error.take() {
                self.status = error;
                // Worker notifications include automatic movie completion and pause.
                self.menu_dirty = true;
            }
            (
                frame.media.clone(),
                frame.fast,
                frame.slow_speed_permille,
                frame.wav_failed,
                frame.tip.take(),
            )
        };
        if let Some((message, error)) = worker_tip {
            if error {
                self.tips.error(message);
            } else {
                self.tips.show(message);
            }
        }
        if self.wav && wav_failed {
            self.wav = false;
            self.menu_dirty = true;
            self.error_tip("tip.wav_failed");
            if let Err(error) = self.apply_live() {
                self.status = error;
            }
        }
        let now = Instant::now();
        let elapsed = now.duration_since(self.fps_last).as_secs_f64();
        if elapsed >= 0.5 {
            let delta = self.last_revision as f64 - self.fps_frames as f64;
            if delta > 0.0 {
                let measured = delta / elapsed;
                self.fps = if self.fps <= 0.0 {
                    measured as f32
                } else {
                    self.fps * 0.5 + measured as f32 * 0.5
                };
            }
            self.fps_frames = self.last_revision;
            self.fps_last = now;
        }
        let label = media
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| t("status.no_rom"));
        let label = if media.patched {
            format!("*{label}")
        } else {
            label
        };
        let info = self
            .store
            .issue()
            .map(str::to_owned)
            .or_else(|| (!self.status.is_empty()).then(|| self.status.clone()))
            .unwrap_or(label);
        let info = match media.playchoice_seconds {
            Some(0) => t("status.pc10_coin"),
            Some(time) => format!("PC10 {:02}:{:02} | {info}", time / 60, time % 60),
            None => info,
        };
        let info = if media.movie_recording {
            let mode = t(if media.movie_read_only {
                "movie.mode.read_only_short"
            } else {
                "movie.mode.read_write_short"
            });
            format!("{} [{}] | {info}", t("movie.recording"), mode)
        } else if media.movie_playing {
            let mode = t(if media.movie_read_only {
                "movie.mode.read_only_short"
            } else {
                "movie.mode.read_write_short"
            });
            format!("{} [{}] | {info}", t("movie.playing"), mode)
        } else {
            info
        };
        let info = match media.tape_status {
            TapeStatus::Stopped => info,
            TapeStatus::Playing => format!("{} | {info}", t("status.tape_playing")),
            TapeStatus::Recording => format!("{} | {info}", t("status.tape_recording")),
        };
        let state = if media.path.is_none() {
            String::new()
        } else if self.worker.pause.is_paused() {
            t("status.paused")
        } else if fast {
            t("status.fast")
        } else if let Some(permille) = slow {
            tf("status.slow", &[("speed", &settings::speed_percent(permille))])
        } else {
            t("status.running")
        };
        let region = match media.region.as_str() {
            "Pal" => "PAL",
            "Dendy" => "Dendy",
            "Ntsc" => "NTSC",
            "" => "",
            other => other,
        };
        let kind = if media.song.is_some() {
            "NSF"
        } else if media.study_box {
            "Study Box"
        } else if media.fds.is_some() {
            "FDS"
        } else if media.path.is_some() {
            "iNES"
        } else {
            ""
        };
        let region = if region.is_empty() {
            String::new()
        } else if kind.is_empty() {
            region.to_string()
        } else {
            format!("{region} ({kind})")
        };
        let slot_num = (self.slot() + 1).to_string();
        let slot = tf("status.slot", &[("slot", &slot_num)]);
        let recording = if self.recorder.is_some() || self.wav {
            t("status.rec")
        } else {
            String::new()
        };
        let fps = if media.path.is_some() && self.fps > 0.0 {
            let rate = format!("{:.1}", self.fps);
            tf("status.fps", &[("fps", &rate)])
        } else {
            String::new()
        };
        if self.skin.is_some() && !self.fullscreen {
            return;
        }
        self.normal.set_status_segments(&[
            &info, &state, &region, &slot, &recording, &fps,
        ]);
    }
}

fn tape_file(path: PathBuf) -> Result<(PathBuf, TapeFormat), String> {
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or_default();
    let format = if ext.eq_ignore_ascii_case("tap") {
        TapeFormat::Tap
    } else if ext.eq_ignore_ascii_case("wav") {
        TapeFormat::Wav
    } else {
        return Err(t("status.tape_bad_extension"));
    };
    Ok((path, format))
}

fn hash_osd(layer_w: u32, layer_h: u32, layout: &osd::OsdLayout) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    layer_w.hash(&mut hasher);
    layer_h.hash(&mut hasher);
    layout.fills.hash(&mut hasher);
    layout.text.hash(&mut hasher);
    hasher.finish()
}

fn strip_menu_mnemonic(label: &str) -> String {
    let trimmed = label
        .rsplit_once("(&")
        .and_then(|(prefix, suffix)| {
            let mut chars = suffix.chars();
            let key = chars.next()?;
            let close = chars.next()?;
            (key.is_ascii_alphanumeric() && close == ')' && chars.next().is_none())
                .then_some(prefix.trim_end())
        })
        .unwrap_or(label);
    trimmed.replace('&', "")
}
