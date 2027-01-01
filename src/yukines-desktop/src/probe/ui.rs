//! `--probe-ui`: M4 business behaviour + DPI layout + keyboard acceptance.
//!
//! Every assertion is real: the business checks exercise the very same
//! view-models the desktop uses, the DPI checks measure every control with the
//! platform-independent layout engine *and* the real native text extents, and the
//! window checks drive live pseudo-modal windows through the single message pump.

use super::host::{require, Host};
use crate::probe::save_rgba_png;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use yukines_bridge::tools::{palette_preset, Cheat, GameGenie, ProActionRocky};
use yukines_desktop::config::Config;
use yukines_desktop::input::{claim_gamepads, InputRouter};
use yukines_desktop::native_ui::sdl_input::GamepadState;
use yukines_desktop::native_ui::{DialogValue, UiEvent};
use yukines_desktop::probe_report::Cases;
use yukines_desktop::ui::cheats_dialog::{
    self, edit_ids, load_cheat_file, save_cheat_file, CheatEditState, CheatsState,
};
use yukines_desktop::ui::dialogs::SessionAction;
use yukines_desktop::ui::header_dialog::{self, HeaderState};
use yukines_desktop::ui::input_dialog::{self, InputState, PAD_BUTTONS};
use yukines_desktop::ui::layout_check::{validate_footer, validate_spec};
use yukines_desktop::ui::log_dialog::{log_ids, nsf_ids, LogState, NsfState};
use yukines_desktop::ui::menus::{self, ids as menu_ids, MenuSnapshot};
use yukines_desktop::ui::palette_dialog::{self, render_probe_frame, PaletteState};
use yukines_desktop::ui::preview::{self, synthetic_ines};
use yukines_desktop::ui::settings::{self, SettingsState};
use yukines_desktop::ui::shader_parameters::ShaderParameterState;
use yukines_desktop::ui::stereo_dialog::{self, StereoState, CHANNEL_BASE, CHANNEL_NAMES};
use yukines_desktop::{
    i18n,
    ui::{color_dialog, dialogs::PatchPicker, dip_dialog, layout_check},
};
use yukines_native_ui::{
    dialog_ids,
    host::{Dialog, DialogOptions, MenuBar, WindowEvents, WindowId},
    pause_bits,
    probe::{self, check_background, BindingKey, ControlInspector, Image, Navigation, Shortcut},
    system::measure_text_width,
    DialogSpec, PauseWakeHandle,
};

const DPIS: [u32; 3] = [96, 144, 192];

#[derive(Default)]
struct Report {
    lines: Vec<String>,
    failures: usize,
}

impl Report {
    fn section(&mut self, title: &str) {
        self.lines.push(String::new());
        self.lines.push(format!("== {title} =="));
    }

    fn check(&mut self, name: &str, ok: bool, detail: impl Into<String>) {
        if ok {
            self.lines.push(format!("PASS  {name}"));
        } else {
            self.failures += 1;
            self.lines.push(format!("FAIL  {name}: {}", detail.into()));
        }
    }

    fn write(&mut self, path: &Path) -> Result<(), String> {
        let summary = format!(
            "YukiNES M4 UI PROBE\nfailures: {}\nresult: {}\n",
            self.failures,
            if self.failures == 0 { "PASS" } else { "FAIL" }
        );
        let mut text = summary;
        text.push_str(&self.lines.join("\n"));
        text.push('\n');
        std::fs::write(path, text).map_err(|error| format!("{path:?}: {error}"))
    }
}

fn temp_root(out_dir: &Path) -> PathBuf {
    let dir = out_dir.join("ui-work");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("ui work dir");
    dir
}

pub fn run(out_dir: &Path, hidden: bool, cases: &mut Cases) -> Result<(), String> {
    std::fs::create_dir_all(out_dir).map_err(|error| format!("{out_dir:?}: {error}"))?;
    let mut host = Host::new(out_dir, hidden)?;
    let work = temp_root(out_dir);
    let mut report = Report::default();

    business_checks(&mut report, &work);
    floppy_menu_checks(&mut report);
    cases.check(
        "ui.business",
        report.failures == 0,
        "Commands, forms, input mappings and floppy menus",
    );
    let before = report.failures;
    layout_checks(&mut report, out_dir, &work);
    cases.check(
        "ui.layout",
        report.failures == before,
        "English, Chinese, Japanese at 96/144/192 DPI",
    );
    let before = report.failures;
    if let (false, Some(inspector)) = (hidden, probe::control_inspector()) {
        window_checks(
            &mut report,
            out_dir,
            &work,
            host.window.window()?,
            inspector,
        );
        cases.check(
            "native.controls",
            report.failures == before,
            "Native child windows, focus, scrolling and forced DPI",
        );
    } else {
        cases.skip(
            "native.controls",
            "Native child windows and forced DPI unavailable",
        );
        report
            .lines
            .push("SKIP  native child-window and forced-DPI inspection unavailable".into());
    }
    let before = report.failures;
    if let Err(e) = live_checks(&mut host, out_dir, hidden, &mut report, cases) {
        report.check("dialogs.live", false, e);
    }

    cases.check(
        "ui.live",
        report.failures == before,
        "Menu commands, dialog actions, key bindings and screenshots",
    );
    report.write(&out_dir.join("ui_report.txt"))?;
    if hidden {
        drop(host);
        check_background()?;
        cases.pass("ui.background", "No focus or visible window");
    }
    if report.failures == 0 {
        println!(
            "M4 UI PROBE PASSED: {} checks, report at {}",
            report
                .lines
                .iter()
                .filter(|line| line.starts_with("PASS"))
                .count(),
            out_dir.join("ui_report.txt").display()
        );
        Ok(())
    } else {
        Err(format!(
            "{} check(s) failed; see {}",
            report.failures,
            out_dir.join("ui_report.txt").display()
        ))
    }
}

fn floppy_menu_checks(report: &mut Report) {
    use yukines_bridge::DriveUnit::{A, B};
    use yukines_desktop::app_session::FloppyStatus;

    report.section("Emulation: native floppy submenus across media changes");
    for skin in [false, true] {
        let menu = match MenuBar::build(&menus::build_menu(&MenuSnapshot::default(), skin)) {
            Ok(menu) => menu,
            Err(error) => {
                report.check("floppy.menu.build", false, error);
                continue;
            }
        };
        let handle = menu.handle();
        let Some(root) = menu.submenu_handle(menu_ids::EMU_ROOT) else {
            report.check("floppy.menu.root", false, "Missing Emulation menu");
            continue;
        };
        // Keep the same native popup handles for the entire sequence.
        for (step, active) in [None, Some(A), Some(B), None].into_iter().enumerate() {
            let snapshot = MenuSnapshot {
                has_media: active.is_some(),
                floppy: active.map(|unit| FloppyStatus {
                    unit,
                    inserted: unit == A,
                    has_disk: unit == A,
                    write_protected: unit == A,
                }),
                ..MenuSnapshot::default()
            };
            let refreshed = menus::apply_snapshot(&snapshot, &handle, root).is_ok();
            for (unit, id, open, save) in [
                (
                    A,
                    menu_ids::YUXING_DRIVE,
                    menu_ids::YUXING_OPEN,
                    menu_ids::YUXING_SAVE,
                ),
                (B, menu_ids::SB_DRIVE, menu_ids::SB_OPEN, menu_ids::SB_SAVE),
            ] {
                let enabled = active == Some(unit);
                let ok = refreshed
                    && handle.owner_of_item(id) == Some(root)
                    && handle.submenu_enabled(id) == Some(enabled)
                    && menu.submenu_handle(id).is_some_and(|popup| {
                        menus::apply_snapshot(&snapshot, &handle, popup).is_ok()
                            && handle.owner_of_item(open) == Some(popup)
                            && handle.item_enabled(open) == Some(enabled)
                            && handle.item_enabled(save) == Some(enabled && unit == A)
                    });
                report.check(
                    &format!("floppy.skin={skin}.step={step}.active={active:?}.drive={unit:?}"),
                    ok,
                    "Incorrect native submenu or command state",
                );
            }
        }
    }
}

fn shader_parameter_checks(
    report: &mut Report,
    host: WindowId,
    out_dir: &Path,
    tools: &dyn ControlInspector,
) {
    report.section("Shader Parameters: native menus and long-list scrolling");
    for enabled in [false, true] {
        let snapshot = MenuSnapshot {
            can_edit_shader_parameters: enabled,
            ..MenuSnapshot::default()
        };
        for skin in [false, true] {
            let name = format!("shaderparams.menu.skin={skin}.enabled={enabled}");
            match MenuBar::build(&menus::build_menu(&snapshot, skin)) {
                Ok(menu) => {
                    let handle = menu.handle();
                    let owner = handle.owner_of_item(menu_ids::SHADER_PARAMETERS);
                    report.check(
                        &name,
                        owner.and_then(|popup| handle.popup_id(popup)) == Some(menu_ids::SHADER)
                            && handle.item_enabled(menu_ids::SHADER_PARAMETERS) == Some(enabled),
                        "Options > Shader does not expose the expected native command state",
                    );
                }
                Err(error) => report.check(&name, false, error),
            }
        }
    }

    const ROWS: usize = 156;
    const EXPECTED_PAGE_CONTROLS: usize = ROWS * 3 + 4;
    let editor = preview::shader_parameter_demo(ROWS);
    let spec = editor.spec();
    let last = ShaderParameterState::value_id(ROWS - 1);
    for dpi in [96, 192] {
        let name = format!("shaderparams@{dpi}");
        let (tx, _rx) = mpsc::channel();
        let dialog = match Dialog::show(
            31,
            host,
            &[],
            &spec,
            None,
            DialogOptions {
                forced_dpi: Some(dpi),
                ..DialogOptions::default()
            },
            tx,
        ) {
            Ok(dialog) => dialog,
            Err(error) => {
                report.check(&name, false, error);
                continue;
            }
        };
        let measured = validate_spec(&spec, dpi);
        report.check(
            &format!("{name}.measured"),
            measured
                .iter()
                .all(|page| page.ok() && page.controls == EXPECTED_PAGE_CONTROLS),
            format!("{measured:?}"),
        );
        let clipped = tools.clipping(&dialog);
        report.check(
            &format!("{name}.native_layout"),
            clipped
                .as_ref()
                .is_ok_and(|&count| count == EXPECTED_PAGE_CONTROLS + spec.footer_buttons.len())
                && tools.check_pane(&dialog, last, dpi)
                && tools.fits(&dialog),
            format!(
                "layout = {clipped:?}, viewport = {:?}",
                tools.viewport(&dialog, 0)
            ),
        );
        tools.activate(dialog.window());
        tools.pump(dialog.window());
        let stem = if dpi == 96 {
            "ui_shaderparams"
        } else {
            "ui_shaderparams_192"
        };
        capture_and_check(report, &dialog, &out_dir.join(format!("{stem}.png")), &name);

        tools.scroll_to(&dialog, last, i32::MAX);
        tools.pump(dialog.window());
        let visible = dialog.control_visible(last);
        report.check(
            &format!("{name}.scroll_to_last"),
            visible && tools.offset(&dialog, last).is_some_and(|offset| offset > 0),
            "the final parameter spin box was clipped or did not scroll into view",
        );
        capture_and_check(
            report,
            &dialog,
            &out_dir.join(format!("{stem}_end.png")),
            &format!("{name}.end"),
        );
    }
}

// ---------------------------------------------------------------------------
// Business behaviour
// ---------------------------------------------------------------------------

fn business_checks(report: &mut Report, work: &Path) {
    report.section("Settings: 8 tabs, dirty tracking, Apply -> edit -> Cancel, fixed PAR");
    let state = SettingsState::new(&Config::default(), false, Some("probe".into()), work);
    let spec = state.spec();
    report.check(
        "settings.tabs",
        spec.tabs.len() == 8,
        format!("expected 8 tabs, found {}", spec.tabs.len()),
    );
    let titles: Vec<&str> = spec.tabs.iter().map(|tab| tab.title.as_str()).collect();
    report.check(
        "settings.tab_titles",
        titles == vec!["General", "Video", "Audio", "Input", "Shortcuts", "RTA", "Timer", "About"],
        format!("{titles:?}"),
    );
    let total: usize = yukines_desktop::native_ui::dialog_layout::measure_spec(&spec, 96)
        .iter()
        .map(|tab| tab.controls.len())
        .sum();
    report.check(
        "settings.item_count(~82)",
        total >= 82,
        format!("only {total} controls"),
    );
    report.check(
        "settings.bound_values",
        state.setting_count() >= 60,
        format!("only {} bound values", state.setting_count()),
    );

    let mut state = SettingsState::new(&Config::default(), false, None, work);
    report.check(
        "settings.clean_apply_disabled",
        !state.model.is_dirty(),
        "fresh dialog reports dirty",
    );
    state.apply_value(settings::ids::COMPOSITE_VIDEO, DialogValue::Index(2));
    report.check(
        "settings.dirty_apply_enabled",
        state.model.is_dirty()
            && state.model.dirty_controls() == vec![settings::ids::COMPOSITE_VIDEO],
        format!("{:?}", state.model.dirty_controls()),
    );
    let applied = state.apply();
    report.check(
        "settings.apply_commits",
        applied.is_ok()
            && state.config.text("CompositeVideo", "Off") == "NtscComposite"
            && !state.model.is_dirty(),
        format!(
            "{applied:?} / composite={}",
            state.config.text("CompositeVideo", "Off")
        ),
    );
    state.apply_value(settings::ids::COMPOSITE_VIDEO, DialogValue::Index(1));
    state.apply_value(settings::ids::PAUSE_BACKGROUND, DialogValue::Bool(true));
    state.cancel();
    report.check(
        "settings.apply_edit_cancel",
        !state.model.is_dirty()
            && state.model.index_at(settings::ids::COMPOSITE_VIDEO, 0) == 2
            && !state.model.bool_at(settings::ids::PAUSE_BACKGROUND, false)
            && state.config.text("CompositeVideo", "Off") == "NtscComposite",
        format!(
            "composite={} panes={}",
            state.model.index_at(settings::ids::COMPOSITE_VIDEO, 0),
            state.model.bool_at(settings::ids::PAUSE_BACKGROUND, false)
        ),
    );

    let mut locked = SettingsState::new(&Config::default(), true, None, work);
    locked.apply_value(settings::ids::ASPECT, DialogValue::Index(2));
    let _ = locked.apply();
    report.check(
        "settings.fixed_par_locked",
        locked.config.int("AspectRatio", 0) == 0,
        format!("aspect={}", locked.config.int("AspectRatio", 0)),
    );

    report.section("InputConfig: 3 tabs, key capture, conflict detection, rollback");
    let mut input = InputState::new(&Config::default(), "probe.nes");
    report.check(
        "input.tabs",
        input.spec().tabs.len() == 3,
        format!("{} tabs", input.spec().tabs.len()),
    );
    let first = input_dialog::ids::PAD1_KEY_BASE;
    input.apply_value(first, DialogValue::Text("K".into()));
    let _ = input.apply();
    report.check(
        "input.capture_writes_config",
        input.config.value("Pad1")["A"] == "K",
        format!("{}", input.config.value("Pad1")["A"]),
    );
    input.apply_value(first, DialogValue::Text("J".into()));
    input.cancel();
    report.check(
        "input.apply_edit_cancel",
        input.model.text_at(first) == "K",
        input.model.text_at(first).to_string(),
    );
    input.apply_value(
        input_dialog::ids::PAD2_KEY_BASE,
        DialogValue::Text("K".into()),
    );
    report.check(
        "input.conflict_detection",
        input.conflicts().len() == 1,
        format!("{:?}", input.conflicts()),
    );
    report.check(
        "input.four_score_bindings",
        input.model.len() == 8 * PAD_BUTTONS.len() + 5,
        format!("{} values", input.model.len()),
    );

    report.section("Cheats: Game Genie 6/8, PAR, RAM, .cht round-trip");
    let rom = work.join("cheat.nes");
    std::fs::write(&rom, synthetic_ines()).expect("write rom");
    let mut cheats = CheatsState::new(Some(&rom));
    let gg6 = GameGenie::decode("GOSSIP").expect("6-letter code");
    let gg8_code = GameGenie::encode(&Cheat {
        enabled: true,
        description: String::new(),
        address: 0x8456,
        value: 0x42,
        has_compare: true,
        compare: 0x12,
    });
    let par_source = Cheat {
        enabled: true,
        description: String::new(),
        address: 0x8123,
        value: 0x45,
        has_compare: true,
        compare: 0x12,
    };
    let par_code = ProActionRocky::encode(&par_source);

    let mut edit = CheatEditState::new(None);
    edit.apply_value(edit_ids::FORMAT, DialogValue::Index(0));
    edit.apply_value(edit_ids::CODE, DialogValue::Text("GOSSIP".into()));
    let decoded6 = edit.build();
    report.check(
        "cheats.gg6_decode",
        decoded6.as_ref().map(|cheat| (cheat.address, cheat.value)) == Ok((gg6.address, gg6.value)),
        format!("{decoded6:?}"),
    );

    let mut edit = CheatEditState::new(None);
    edit.apply_value(edit_ids::FORMAT, DialogValue::Index(1));
    edit.apply_value(edit_ids::CODE, DialogValue::Text(gg8_code.clone()));
    let decoded8 = edit.build();
    report.check(
        "cheats.gg8_decode",
        decoded8
            .as_ref()
            .is_ok_and(|cheat| cheat.has_compare && cheat.compare == 0x12),
        format!("{decoded8:?} ({gg8_code})"),
    );

    let mut edit = CheatEditState::new(None);
    edit.apply_value(edit_ids::FORMAT, DialogValue::Index(2));
    edit.apply_value(edit_ids::CODE, DialogValue::Text(par_code.clone()));
    let decoded_par = edit.build();
    report.check(
        "cheats.par_decode",
        decoded_par
            .as_ref()
            .is_ok_and(|cheat| cheat.address == 0x8123),
        format!("{decoded_par:?} ({par_code})"),
    );

    let mut edit = CheatEditState::new(None);
    edit.apply_value(edit_ids::FORMAT, DialogValue::Index(3));
    edit.apply_value(edit_ids::ADDRESS, DialogValue::Int(0x10));
    edit.apply_value(edit_ids::VALUE, DialogValue::Int(0x99));
    let decoded_ram = edit.build();
    report.check(
        "cheats.ram_decode",
        decoded_ram
            .as_ref()
            .is_ok_and(|cheat| cheat.address == 0x10 && cheat.value == 0x99),
        format!("{decoded_ram:?}"),
    );

    if let Ok(cheat) = decoded6.clone() {
        cheats.add(cheat);
    }
    if let Ok(cheat) = decoded_ram.clone() {
        cheats.add(cheat);
    }
    cheats.toggle(1);
    let toggled = !cheats.cheats[1].enabled;
    let mut editor = CheatEditState::new(cheats.cheats.first().map(|cheat| (0, cheat)));
    editor.apply_value(edit_ids::DESCRIPTION, DialogValue::Text("edited".into()));
    if let Ok(cheat) = editor.build() {
        cheats.replace(0, cheat);
    }
    let edited = cheats.cheats[0].description == "edited";
    cheats.delete(1);
    report.check(
        "cheats.add_edit_toggle_delete",
        cheats.cheats.len() == 1 && toggled && edited,
        format!(
            "len={} toggled={toggled} edited={edited}",
            cheats.cheats.len()
        ),
    );
    let cht_path = cheats_dialog::cheat_path_for(Some(&rom)).expect("cht path");
    save_cheat_file(&cht_path, &cheats.cheats).expect("write cht");
    let reloaded = load_cheat_file(&cht_path).expect("read cht");
    report.check(
        "cheats.cht_roundtrip",
        reloaded == cheats.cheats,
        format!("{reloaded:?} != {:?}", cheats.cheats),
    );
    let actions = cheats.save();
    report.check(
        "cheats.save_emits_session_action",
        actions.as_ref().is_ok_and(|actions| {
            actions
                .iter()
                .any(|action| matches!(action, SessionAction::SetCheats(_)))
        }),
        format!("{actions:?}"),
    );
    let nested = CheatEditState::new(cheats.cheats.first().map(|cheat| (0, cheat)));
    report.check(
        "cheats.nested_edit_dialog",
        nested.spec().footer_buttons.len() == 3 && nested.index == Some(0),
        "nested editor must reuse the pseudo-modal owner stack",
    );

    report.section("PaletteEditor: live preview, apply, rollback pixels, .pal, transforms");
    let mut palette = PaletteState::new(palette_preset(0).unwrap_or_default());
    let initial_hex = palette.model.text_at(palette_dialog::ids::HEX).to_string();
    report.check(
        "palette.initial_hex",
        initial_hex.starts_with('#') && initial_hex.len() == 7,
        format!("initial hex {initial_hex:?}"),
    );
    let baseline = render_probe_frame(&palette.working, 64, 64);
    let actions = palette.apply_value(palette_dialog::ids::RED, DialogValue::Int(255));
    let preview = render_probe_frame(&palette.working, 64, 64);
    report.check(
        "palette.hex_follows_edit",
        palette.model.text_at(palette_dialog::ids::HEX) != initial_hex,
        format!("hex stayed at {initial_hex:?}"),
    );
    report.check(
        "palette.live_preview",
        preview != baseline
            && actions
                .iter()
                .any(|action| matches!(action, SessionAction::SetPalette(_))),
        "editing a colour must change the rendered frame immediately",
    );
    let _ = palette.apply();
    let applied_frame = render_probe_frame(&palette.working, 64, 64);
    palette.apply_value(palette_dialog::ids::GREEN, DialogValue::Int(7));
    let edited_frame = render_probe_frame(&palette.working, 64, 64);
    palette.cancel();
    let restored = render_probe_frame(&palette.working, 64, 64);
    report.check(
        "palette.apply_edit_cancel_pixels",
        applied_frame != edited_frame && restored == applied_frame,
        "Cancel must restore the applied palette and its rendered pixels",
    );
    let exported = work.join("probe.pal");
    palette.export(&exported).expect("export pal");
    let mut imported = PaletteState::new(palette_preset(3).unwrap_or_default());
    imported.import(&exported).expect("import pal");
    report.check(
        "palette.pal_roundtrip",
        imported.colors() == palette.colors()
            && std::fs::metadata(&exported).map(|meta| meta.len()).ok() == Some(192),
        "exported .pal must be 192 bytes and re-import identically",
    );
    let mono = palette.working.monochrome().colors().to_vec();
    let green = palette.working.green().colors().to_vec();
    report.check(
        "palette.transforms",
        mono.iter().all(|color| {
            ((color >> 16) & 0xFF) == ((color >> 8) & 0xFF)
                && ((color >> 8) & 0xFF) == (color & 0xFF)
        }) && green
            .iter()
            .all(|color| (color & 0xFF_0000) == 0 && (color & 0xFF) == 0),
        "monochrome must be grey, green must use the green channel only",
    );

    report.section("StereoSetup: 12 channels, apply and rollback");
    let mut stereo = StereoState::new(&Config::default());
    report.check(
        "stereo.channel_count",
        stereo.channel_count() == 12 && CHANNEL_NAMES.len() == 12,
        format!("{} channels", stereo.channel_count()),
    );
    for channel in 0..12 {
        let base = CHANNEL_BASE + channel as u16 * stereo_dialog::CHANNEL_STRIDE;
        stereo.apply_value(base, DialogValue::Bool(false));
        stereo.apply_value(base + 1, DialogValue::Int(140));
        stereo.apply_value(base + 2, DialogValue::Int(30));
    }
    stereo.apply_value(stereo_dialog::ids::DELAY, DialogValue::Int(15));
    let applied = stereo.apply();
    let volumes: [i32; 12] = stereo.config.decode("ChannelVolumes");
    let enabled: [bool; 12] = stereo.config.decode("ChannelEnabled");
    report.check(
        "stereo.apply",
        applied.is_ok() && volumes == [140; 12] && enabled == [false; 12],
        format!("{applied:?} volumes={volumes:?}"),
    );
    stereo.apply_value(CHANNEL_BASE + 1, DialogValue::Int(10));
    stereo.cancel();
    let volumes: [i32; 12] = stereo.config.decode("ChannelVolumes");
    report.check(
        "stereo.apply_edit_cancel",
        stereo.channel_volume(0) == 140 && volumes == [140; 12],
        format!("volume={} config={volumes:?}", stereo.channel_volume(0)),
    );

    report.section("HeaderEditor: ZIP read-only, first .bak, write-back, reload");
    let zip_path = work.join("archive.zip");
    std::fs::write(&zip_path, synthetic_ines()).expect("write zip");
    let mut zipped = HeaderState::open(&zip_path, synthetic_ines(), true).expect("zip header");
    report.check(
        "header.zip_read_only",
        zipped.read_only && zipped.write_back().is_err() && !zipped.backup().exists(),
        "ZIP media must refuse write-back",
    );

    let rom_path = work.join("header.nes");
    let original = synthetic_ines();
    std::fs::write(&rom_path, &original).expect("write rom");
    let mut header = HeaderState::open(&rom_path, original.clone(), false).expect("header");
    header.apply_value(header_dialog::ids::MAPPER, DialogValue::Int(4));
    let actions = header.write_back();
    let backup = header.backup();
    let written = std::fs::read(&rom_path).unwrap_or_default();
    report.check(
        "header.first_bak",
        backup.exists() && std::fs::read(&backup).ok() == Some(original.clone()),
        format!("{backup:?} exists={}", backup.exists()),
    );
    report.check(
        "header.write_back",
        actions.as_ref().is_ok_and(|actions| {
            actions
                .iter()
                .any(|a| matches!(a, SessionAction::ReloadMedia))
        }) && written.len() == original.len()
            && written[6] >> 4 == 4
            && written[16..] == original[16..],
        format!("{actions:?} len={}", written.len()),
    );
    header.apply_value(header_dialog::ids::MAPPER, DialogValue::Int(9));
    let _ = header.write_back();
    let written = std::fs::read(&rom_path).unwrap_or_default();
    report.check(
        "header.bak_not_overwritten",
        std::fs::read(&backup).ok() == Some(original.clone()) && written[6] >> 4 == 9,
        "the second save must keep the original .bak",
    );
    let reopened = HeaderState::open(&rom_path, written, false);
    report.check(
        "header.reload_parses",
        reopened
            .as_ref()
            .is_ok_and(|state| state.model.int_at(header_dialog::ids::MAPPER, 0) == 9),
        format!("{:?}", reopened.as_ref().err()),
    );

    report.section("Log and NSF track list");
    let mut log = LogState::new(64);
    log.append("probe line");
    let log_ok = log.text() == "probe line";
    log.clear();
    report.check(
        "log.append_and_clear",
        log_ok && log.text().is_empty(),
        "log append/clear",
    );
    let mut nsf = NsfState::new("Probe NSF", 5, 2);
    nsf.apply_value(nsf_ids::TRACKS, DialogValue::Index(3));
    let selected = nsf.selected_song() == 4;
    let actions = nsf.select();
    report.check(
        "nsf.track_list",
        nsf.tracks.len() == 5
            && selected
            && actions.as_ref().is_ok_and(|actions| {
                actions
                    .iter()
                    .any(|action| matches!(action, SessionAction::SelectNsfSong(4)))
            }),
        format!(
            "tracks={} selected={selected} {actions:?}",
            nsf.tracks.len()
        ),
    );
    let _ = (log_ids::TEXT, nsf_ids::STATUS);
}

// ---------------------------------------------------------------------------
// Layout at 100% / 150% / 200%
// ---------------------------------------------------------------------------

fn layout_checks(report: &mut Report, out_dir: &Path, work: &Path) {
    report.section("DPI layout: zero clipping at 96 / 144 / 192 DPI");
    write_layout_preview(out_dir, work);
    for (name, spec) in preview::all_specs(work) {
        for dpi in DPIS {
            let tabs = validate_spec(&spec, dpi);
            let problems: Vec<String> = tabs
                .iter()
                .flat_map(|tab| {
                    tab.problems
                        .iter()
                        .map(move |problem| format!("[{}] {problem}", tab.tab))
                })
                .collect();
            report.check(
                &format!("layout.{name}@{dpi}"),
                problems.is_empty() && !tabs.is_empty(),
                problems.join(" | "),
            );
            let footer = validate_footer(&spec, dpi);
            report.check(
                &format!("layout.{name}.footer@{dpi}"),
                footer.is_empty(),
                footer.join(" | "),
            );
            let controls: usize =
                tabs.iter().map(|tab| tab.controls).sum::<usize>() + spec.footer_buttons.len();
            report.check(
                &format!("layout.{name}.controls@{dpi}"),
                controls > 0,
                format!("{controls} controls"),
            );
        }
    }
    report.section("Settings audio mixer, video effects and shortcut bindings");
    let settings_state =
        SettingsState::new_with_devices(&Config::default(), false, None, work, Vec::new());
    let settings_spec = settings_state.spec();
    let defaults_ok = settings::SHORTCUT_DEFAULTS.iter().enumerate().all(|(index, &(_, key))| {
        settings_state.model.text_at(settings::ids::SHORTCUT_KEY_BASE + index as u16) == key
    });
    report.check(
        "settings.shortcuts_show_default_keys",
        defaults_ok,
        "Keyboard bindings should match the input router defaults".to_owned(),
    );
    for dpi in DPIS {
        let tabs = yukines_desktop::native_ui::dialog_layout::measure_spec(&settings_spec, dpi);
        let audio = tabs.get(settings::TAB_AUDIO).cloned().unwrap_or_else(|| {
            yukines_desktop::native_ui::dialog_layout::MeasuredTab {
                title: String::new(),
                controls: Vec::new(),
                content_w: 0,
                content_h: 0,
                page_w: 0,
                page_h: 0,
            }
        });
        let mut missing = Vec::new();
        for channel in 0..=settings::EPSM_CHANNEL as u16 {
            for (id, kind) in [
                (settings::ids::CH_ENABLE_BASE + channel, "check"),
                (settings::ids::CH_VOLUME_BASE + channel, "trackbar"),
            ] {
                match audio.controls.iter().find(|control| control.id == id) {
                    Some(control) if control.kind == kind => {}
                    Some(control) => missing.push(format!("{id} is {}", control.kind)),
                    None => missing.push(format!("{id} missing")),
                }
            }
        }
        for (id, label) in [
            (settings::ids::AUDIO_ENABLE_ALL, "Enable all"),
            (settings::ids::AUDIO_DISABLE_ALL, "Disable all"),
            (settings::ids::AUDIO_RESET_VOLUMES, "Reset volumes"),
        ] {
            if audio.controls.iter().all(|control| control.id != id) {
                missing.push(format!("{label} button missing"));
            }
        }
        report.check(
            &format!("settings.audio_mixer@{dpi}"),
            missing.is_empty(),
            missing.join(" | "),
        );

        let video = &tabs[settings::TAB_VIDEO];
        report.check(
            &format!("settings.screen_effect_combo@{dpi}"),
            video.controls.iter().any(|control| {
                control.id == settings::ids::PRESENTATION_SHADER && control.kind == "combo"
            }),
            "Screen effect (PresentationShader) combo missing",
        );
        report.check(
            &format!("settings.video_no_scroll@{dpi}"),
            video.content_h <= video.page_h,
            format!(
                "video content {}px exceeds page {}px (vertical scrollbar)",
                video.content_h, video.page_h
            ),
        );

        let shortcuts = &tabs[settings::TAB_SHORTCUTS];
        let paired = (0..settings::SHORTCUT_DEFAULTS.len() as u16).all(|index| {
            let cell = |base: u16| shortcuts.controls.iter()
                .find(|c| c.id == base + index && c.kind == "keycapture");
            matches!(
                (cell(settings::ids::SHORTCUT_KEY_BASE), cell(settings::ids::SHORTCUT_JOY_BASE)),
                (Some(key), Some(joy)) if key.rect.y == joy.rect.y && key.rect.x + key.rect.w < joy.rect.x
            )
        });
        report.check(
            &format!("settings.shortcuts_paired@{dpi}"),
            paired,
            "Each action needs adjacent keyboard and gamepad fields".to_owned(),
        );
    }

    let locked = preview::settings_spec_locked(work);
    for dpi in DPIS {
        let problems: Vec<String> = validate_spec(&locked, dpi)
            .into_iter()
            .flat_map(|tab| tab.problems)
            .collect();
        report.check(
            &format!("layout.settings_locked@{dpi}"),
            problems.is_empty(),
            problems.join(" | "),
        );
    }
    // Text metrics sanity: the estimate used to size controls must never be
    // smaller than the real native extent (otherwise labels would be clipped).
    let sample = "Smooth filtering (bilinear)";
    let real = measure_text_width(sample, 96);
    let estimate = yukines_desktop::native_ui::layout::estimate_text_width_dip(sample);
    report.check(
        "layout.text_estimate_is_conservative",
        real > 0 && estimate >= real,
        format!("estimate={estimate}px real={real}px"),
    );
}

/// Writes a layout summary for manual review.
fn write_layout_preview(out_dir: &Path, work: &Path) {
    let mut text = String::from("name\ttab\tdpi\tcontrols\tcontent\tpage\n");
    for (name, spec) in preview::all_specs(work) {
        for dpi in DPIS {
            for tab in validate_spec(&spec, dpi) {
                text.push_str(&format!(
                    "{name}\t{}\t{dpi}\t{}\t{}x{}\t{}x{}\n",
                    tab.tab, tab.controls, tab.content.0, tab.content.1, tab.page.0, tab.page.1
                ));
            }
        }
    }
    let _ = std::fs::write(out_dir.join("ui_layout.txt"), text);
}

// ---------------------------------------------------------------------------
// Live windows: screenshots, keyboard, focus-scroll, modeless owner
// ---------------------------------------------------------------------------

pub(super) fn write_capture(
    dialog: &Dialog,
    path: &Path,
    hidden: bool,
    switched: bool,
) -> Result<(), String> {
    match probe::capture_dialog(dialog, hidden, switched)? {
        Image::Rgba((width, height, rgba)) => save_rgba_png(path, width, height, &rgba),
        Image::Png(bytes) => {
            require(bytes.len() > 1024, "Empty window capture")?;
            std::fs::write(path, bytes).map_err(|error| error.to_string())
        }
    }
}

fn capture_and_check(report: &mut Report, dialog: &Dialog, path: &Path, label: &str) {
    let result = write_capture(
        dialog,
        path,
        false,
        label.starts_with("window.settings.tab"),
    );
    report.check(
        &format!("{label}.screenshot"),
        result.is_ok(),
        result.err().unwrap_or_default(),
    );
    report.check(
        &format!("{label}.png_written"),
        path.exists(),
        format!("{path:?} missing"),
    );
}

fn window_checks(
    report: &mut Report,
    out_dir: &Path,
    work: &Path,
    host: WindowId,
    tools: &dyn ControlInspector,
) {
    report.section("Native control readback, focus and keyboard traversal");
    tools.activate(host);

    let specs = preview::all_specs(work);
    for (name, spec) in &specs {
        let (tx, _rx) = mpsc::channel::<UiEvent>();
        let dialog = match Dialog::modal(1, host, &[], spec, None, false, tx) {
            Ok(dialog) => dialog,
            Err(error) => {
                report.check(&format!("window.{name}.open"), false, error);
                continue;
            }
        };
        tools.activate(dialog.window());
        tools.pump(dialog.window());
        let clipped = tools.clipping(&dialog);
        report.check(
            &format!("window.{name}.no_clipping"),
            clipped.is_ok(),
            clipped.err().unwrap_or_default(),
        );
        if *name == "History" {
            use yukines_desktop::ui::history_dialog::{POSITION, PREVIEW};
            let pixels: Vec<_> = (0..256 * 240)
                .flat_map(|n| {
                    let x = n % 256;
                    let y = n / 256;
                    if (x / 16 + y / 16) % 2 == 0 {
                        [38, 98, 168, 255]
                    } else {
                        [48, 147, 193, 255]
                    }
                })
                .collect();
            dialog.set_frame_preview(PREVIEW, (256, 240), &pixels);
            let long_range = tools
                .values(&dialog)
                .iter()
                .any(|(id, v)| *id == POSITION && v.as_int() == 108178);
            report.check("history.32_bit_timeline", long_range, "30 minute trackbar");
            let controls = tools.rects(&dialog);
            let width = |id| controls.iter().find(|c| c.0 == id).map_or(0, |c| c.1.w);
            report.check(
                "history.full_width",
                width(POSITION) > 0 && width(POSITION) == width(PREVIEW),
                "the timeline should fill the width of the preview",
            );
            tools.pump(dialog.window());
        }
        let shot = out_dir.join(format!("ui_{}.png", name.to_ascii_lowercase()));
        capture_and_check(report, &dialog, &shot, &format!("window.{name}"));
        if *name == "Cheats" {
            use yukines_desktop::ui::cheat_finder::{CheatFinder, Filter, RESULTS, STATUS, WRAM};
            let mut finder = CheatFinder::default();
            finder.scan(
                |a| if a == 0x42 || a == 0x6123 { 3 } else { 0 },
                true,
                Filter::Equal(3),
            );
            finder.scan(|a| if a == 0x42 { 2 } else { 1 }, true, Filter::Decreased);
            let show_results = |window: &Dialog| {
                window.select_tab(1);
                window.set_list_items(RESULTS, &finder.items(), 1);
                window.set_control_text(STATUS, &finder.status());
                window.click_control(WRAM);
                tools.pump(window.window());
            };
            show_results(&dialog);
            report.check(
                "cheats.finder_selection",
                dialog.current_tab() == 1
                    && tools
                        .values(&dialog)
                        .contains(&(RESULTS, DialogValue::Index(1))),
                "second result",
            );
            capture_and_check(
                report,
                &dialog,
                &out_dir.join("ui_cheat_finder.png"),
                "window.cheat_finder",
            );
            let (tx, _rx) = mpsc::channel();
            match Dialog::show(
                32,
                dialog.window(),
                &[],
                spec,
                None,
                DialogOptions {
                    forced_dpi: Some(192),
                    ..DialogOptions::default()
                },
                tx,
            ) {
                Ok(large) => {
                    show_results(&large);
                    let height = tools
                        .rects(&large)
                        .into_iter()
                        .find(|c| c.0 == RESULTS)
                        .map_or(0, |c| c.1.h);
                    let minimum = 2 * cheats_dialog::MIN_LIST_HEIGHT_DIP;
                    report.check(
                        "cheats.finder_fit@192",
                        tools.fits(&large)
                            && tools.clipping(&large).is_ok()
                            && height >= minimum
                            && (!large.page_has_scrollbar(1) || height == minimum),
                        format!(
                            "list height {height}, viewport {:?}",
                            tools.viewport(&large, 1)
                        ),
                    );
                    capture_and_check(
                        report,
                        &large,
                        &out_dir.join("ui_cheat_finder_192.png"),
                        "window.cheat_finder@192",
                    );
                }
                Err(error) => report.check("cheats.finder_fit@192", false, error),
            }
            dialog.select_tab(0);
        }

        // Read back native state as well as checking the rendered pixels.
        if *name == "PaletteEditor" {
            let colors = tools
                .colors(&dialog, palette_dialog::ids::GRID)
                .unwrap_or([0u32; 64]);
            let populated = colors
                .iter()
                .filter(|color| **color & 0x00FF_FFFF != 0)
                .count();
            report.check(
                "window.paletteeditor.grid_populated",
                populated >= 32,
                format!("{populated}/64 swatches are black"),
            );
            let hex = tools
                .values(&dialog)
                .into_iter()
                .find(|(id, _)| *id == palette_dialog::ids::HEX)
                .map(|(_, value)| value.as_text().to_string())
                .unwrap_or_default();
            report.check(
                "window.paletteeditor.hex_populated",
                hex.starts_with('#') && hex.len() == 7,
                format!("hex read back as {hex:?}"),
            );
        }
        if *name == "InputConfig" {
            let values = tools.values(&dialog);
            let binding = values
                .iter()
                .find(|(id, _)| *id == input_dialog::ids::PAD1_KEY_BASE)
                .map(|(_, value)| value.as_text().to_string())
                .unwrap_or_default();
            report.check(
                "window.inputconfig.keycapture_populated",
                !binding.is_empty(),
                format!(
                    "Pad 1 A binding read back as {binding:?} ({} values)",
                    values.len()
                ),
            );
            report.check(
                "window.inputconfig.read_values",
                values.len() >= 8 * PAD_BUTTONS.len(),
                format!("only {} values read back", values.len()),
            );
            let control = input_dialog::gamepad_binding_id(0, 0);
            dialog.click_control(control);
            let active = dialog.active_gamepad_capture();
            report.check(
                "window.inputconfig.gamepad_capture_armed",
                active == Some(control),
                format!(
                    "active capture {active:?}, focused control {:?}",
                    tools.focus(&dialog)
                ),
            );
            let mut input = InputState::new(&Config::default(), "probe.nes");
            let devices = [GamepadState {
                id: 7,
                guid: "probe-gamepad".into(),
                path: "probe-device".into(),
                nes_buttons: 1 << 4,
                sdl_buttons: 0,
                binding_inputs: 1 << 32,
                pressed_bindings: 1 << 32,
            }];
            if let Some(active) = active {
                input.bind_gamepad(active, &devices[0], &devices);
                dialog.write_values(&input.model);
                let _ = input.apply();
            }
            let (pads, _) = claim_gamepads(&mut input.config, &devices, false);
            let (live, _) = InputRouter::default().update(&input.config, pads, true);
            let native_binding = tools
                .values(&dialog)
                .into_iter()
                .find(|(id, _)| *id == control);
            report.check(
                "window.inputconfig.gamepad_capture_routes_input",
                native_binding == Some((control, DialogValue::Int(32)))
                    && dialog.active_gamepad_capture().is_none()
                    && live.pad[0] == 0x11,
                format!("binding={native_binding:?}, pad={:#x}", live.pad[0]),
            );
        }
        if name == &"Settings" {
            SettingsState::new(&Config::default(), false, None, work).show_timer_swatches(&dialog);
            // Live audio mixer: every channel must be bound in the native tab.
            dialog.select_tab(settings::TAB_AUDIO);
            tools.pump(dialog.window());
            let values = tools.values(&dialog);
            report.check(
                "window.settings.slow_motion_defaults",
                values.contains(&(settings::ids::SLOW_SPEED, DialogValue::Index(2)))
                    && values.contains(&(settings::ids::SLOW_VOLUME, DialogValue::Index(4))),
                "50% speed, 100% volume",
            );
            let missing: Vec<u16> = (0..=settings::EPSM_CHANNEL as u16)
                .flat_map(|channel| {
                    [
                        settings::ids::CH_ENABLE_BASE + channel,
                        settings::ids::CH_VOLUME_BASE + channel,
                    ]
                })
                .filter(|id| values.iter().all(|(control, _)| control != id))
                .collect();
            report.check(
                "window.settings.audio_mixer_bound",
                missing.is_empty(),
                format!("missing controls {missing:?}"),
            );
            dialog.select_tab(0);
            for tab in 0..dialog.tab_count() {
                dialog.select_tab(tab);
                tools.pump(dialog.window());
                let clipped = tools.clipping(&dialog);
                report.check(
                    &format!("window.settings.tab{tab}.no_clipping"),
                    clipped.is_ok(),
                    clipped.err().unwrap_or_default(),
                );
                let shot = out_dir.join(format!("ui_settings_tab{tab}.png"));
                capture_and_check(report, &dialog, &shot, &format!("window.settings.tab{tab}"));
            }
            dialog.select_tab(0);
        }
    }

    keyboard_checks(report, out_dir, host, work, tools);
    modeless_checks(report, host, work, tools);
    focus_scroll_checks(report, host, work, tools);
    nested_button_checks(report, host, work, tools);
    shader_parameter_checks(report, host, out_dir, tools);
}

fn keyboard_checks(
    report: &mut Report,
    out_dir: &Path,
    host: WindowId,
    work: &Path,
    tools: &dyn ControlInspector,
) {
    let settings = SettingsState::new(&Config::default(), false, None, work).spec();
    let (tx, rx) = mpsc::channel::<UiEvent>();
    let dialog = match Dialog::modal(9, host, &[], &settings, None, false, tx) {
        Ok(dialog) => dialog,
        Err(error) => {
            report.check("keyboard.open", false, error);
            return;
        }
    };
    tools.activate(dialog.window());
    tools.pump(dialog.window());
    // Focus a concrete control so the traversal starts from a known tab stop.
    dialog.focus_control(settings::ids::PAUSE_BACKGROUND);
    tools.pump(dialog.window());
    report.check(
        "keyboard.focus_inside_dialog",
        tools.focus(&dialog).is_some(),
        format!(
            "focus {:?} is not inside dialog {:?}",
            tools.focus(&dialog),
            dialog.window()
        ),
    );

    let mut visited = Vec::new();
    visited.push(tools.focus(&dialog));
    report.check(
        "keyboard.initial_focus",
        visited[0].is_some(),
        format!("focus={:?}", visited[0]),
    );
    for step in 0..4 {
        tools.navigate(&dialog, Navigation::Next);
        tools.pump(dialog.window());
        let focus = tools.focus(&dialog);
        let moved = visited.last() != Some(&focus);
        report.check(
            &format!("keyboard.tab{step}"),
            moved && focus.is_some(),
            format!("focus stayed on {focus:?}"),
        );
        visited.push(focus);
    }

    let before = tools.focus(&dialog);
    tools.navigate(&dialog, Navigation::Previous);
    let after = tools.focus(&dialog);
    report.check(
        "keyboard.shift_tab",
        after != before && visited.contains(&after),
        format!("shift+tab moved {before:?} -> {after:?}"),
    );

    // Enter activates the default OK button, Esc cancels.
    tools.navigate(&dialog, Navigation::Accept);
    let mut accepted = false;
    for _ in 0..24 {
        tools.pump(dialog.window());
        while let Ok(event) = rx.try_recv() {
            if matches!(
                event,
                UiEvent::DialogClosed {
                    dialog_id: 9,
                    accepted: true
                }
            ) {
                accepted = true;
            }
        }
        if accepted {
            break;
        }
    }
    report.check(
        "keyboard.enter_accepts",
        accepted,
        "Enter did not accept the dialog",
    );

    tools.navigate(&dialog, Navigation::Cancel);
    let mut cancelled = false;
    for _ in 0..24 {
        tools.pump(dialog.window());
        while let Ok(event) = rx.try_recv() {
            if matches!(
                event,
                UiEvent::DialogClosed {
                    dialog_id: 9,
                    accepted: false
                }
            ) {
                cancelled = true;
            }
        }
        if cancelled {
            break;
        }
    }
    report.check(
        "keyboard.esc_cancels",
        cancelled,
        "Esc did not cancel the dialog",
    );
    // Drop the 96 DPI dialog before the 200% DPI one so they never overlap.
    drop(dialog);

    // 200% DPI capture of the settings window for visual inspection.
    let (tx, _rx) = mpsc::channel::<UiEvent>();
    match Dialog::show(
        10,
        host,
        &[],
        &settings,
        None,
        DialogOptions {
            forced_dpi: Some(192),
            ..DialogOptions::default()
        },
        tx,
    ) {
        Ok(high) => {
            tools.activate(high.window());
            tools.pump(high.window());
            let clipped = tools.clipping(&high);
            report.check(
                "window.settings@192.no_clipping",
                clipped.is_ok(),
                clipped.err().unwrap_or_default(),
            );
            capture_and_check(
                report,
                &high,
                &out_dir.join("ui_settings_192dpi.png"),
                "window.settings@192",
            );
        }
        Err(error) => report.check("window.settings@192.open", false, error),
    }
}

fn modeless_checks(
    report: &mut Report,
    host: WindowId,
    _work: &Path,
    tools: &dyn ControlInspector,
) {
    let mut state = LogState::new(200);
    state.append("first line");
    let (tx, _rx) = mpsc::channel::<UiEvent>();
    let dialog = match Dialog::modeless(11, host, &state.spec(), tx) {
        Ok(dialog) => dialog,
        Err(error) => {
            report.check("log.open_modeless", false, error);
            return;
        }
    };
    tools.pump(dialog.window());
    report.check(
        "log.owner_stays_enabled",
        tools.enabled(host) && tools.enabled(dialog.window()),
        "the modeless Log window must not disable the owner",
    );

    let appended = tools
        .text(&dialog, log_ids::TEXT)
        .map(|text| text.contains("first line"))
        .unwrap_or(false);
    report.check(
        "log.initial_content",
        appended,
        "the log buffer must be mirrored into the read-only view",
    );

    // Live append through the same path the desktop uses.
    state.append("live append line");
    dialog.write_values(&state.model);
    tools.pump(dialog.window());
    let live = tools
        .text(&dialog, log_ids::TEXT)
        .map(|text| text.contains("live append line"))
        .unwrap_or(false);
    report.check(
        "log.live_append",
        live,
        "appended line missing from the view",
    );

    state.clear();
    dialog.write_values(&state.model);
    tools.pump(dialog.window());
    let cleared = tools
        .text(&dialog, log_ids::TEXT)
        .map(|text| text.is_empty())
        .unwrap_or(false);
    report.check("log.clear", cleared, "Clear did not empty the view");
    drop(dialog);
    report.check(
        "log.owner_reenabled",
        tools.enabled(host),
        "closing the Log window left the owner disabled",
    );
}

fn focus_scroll_checks(
    report: &mut Report,
    host: WindowId,
    _work: &Path,
    tools: &dyn ControlInspector,
) {
    // `AutoSize` means the real StereoSetup no longer scrolls, so squeeze this
    // instance (compact height) to exercise focus-reveal + wheel scrolling
    // end-to-end through a genuinely overflowed page viewport.
    let mut spec = StereoState::new(&Config::default()).spec();
    spec.height_dip = 280;
    let (tx, _rx) = mpsc::channel::<UiEvent>();
    let dialog = match Dialog::modal(12, host, &[], &spec, None, false, tx) {
        Ok(dialog) => dialog,
        Err(error) => {
            report.check("focus_scroll.open", false, error);
            return;
        }
    };
    tools.activate(dialog.window());
    tools.pump(dialog.window());

    let last_pan = CHANNEL_BASE + 11 * stereo_dialog::CHANNEL_STRIDE + 2;
    let before = tools.offset(&dialog, last_pan).unwrap_or(0);
    let focused = dialog.focus_control(last_pan);
    for _ in 0..8 {
        tools.pump(dialog.window());
    }
    let after = tools.offset(&dialog, last_pan).unwrap_or(0);
    report.check(
        "focus_scroll.below_the_fold_reveals",
        focused && after > before && after > 0,
        format!("offset {before:?} -> {after:?}"),
    );

    // Mouse-wheel scrolling moves the same pane.
    tools.scroll_to(&dialog, last_pan, 0);
    tools.pump(dialog.window());
    let wheel_before = tools.offset(&dialog, last_pan).unwrap_or(0);
    let wheel_after = tools.wheel(&dialog, last_pan, -120).unwrap_or(wheel_before);
    report.check(
        "focus_scroll.mouse_wheel",
        wheel_before == 0 && wheel_after > 0,
        format!("wheel offset {wheel_before} -> {wheel_after}"),
    );
    drop(dialog);
}

/// Verifies that clicking buttons and checkboxes inside tabbed ScrollPanes bubbles
/// control actions to the dialog and that nested secondary dialogs disable/re-enable
/// their parent dialog cleanly.
fn nested_button_checks(
    report: &mut Report,
    host: WindowId,
    work: &Path,
    tools: &dyn ControlInspector,
) {
    let settings = SettingsState::new(&Config::default(), false, None, work);
    let (tx, rx) = mpsc::channel::<UiEvent>();
    let dialog = match Dialog::modal(13, host, &[], &settings.spec(), None, false, tx) {
        Ok(dialog) => dialog,
        Err(error) => {
            report.check("nested.settings_open", false, error);
            return;
        }
    };
    dialog.write_values(&settings.model);
    tools.activate(dialog.window());
    tools.pump(dialog.window());
    // Drain any stray events (there should be none thanks to suppress_events).
    let spurious: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    report.check(
        "nested.write_values_no_spurious_events",
        spurious.is_empty(),
        format!("spurious events on open: {spurious:?}"),
    );

    // Click "Palette editor..." on the Video tab.
    dialog.select_tab(settings::TAB_VIDEO);
    tools.pump(dialog.window());
    let clicked_pal = dialog.click_control(settings::ids::PALETTE_EDITOR);
    tools.pump(dialog.window());
    let mut got_palette = false;
    while let Ok(ev) = rx.try_recv() {
        if matches!(
            ev,
            UiEvent::DialogButtonClicked {
                dialog_id: 13,
                control_id: settings::ids::PALETTE_EDITOR
            }
        ) {
            got_palette = true;
        }
    }
    report.check(
        "nested.palette_button_bubbles",
        clicked_pal && got_palette,
        "Palette editor button inside Video tab did not deliver DialogButtonClicked",
    );

    // Click "Stereo Setup..." and "Enable audio" checkbox on the Audio tab.
    dialog.select_tab(settings::TAB_AUDIO);
    tools.pump(dialog.window());
    let clicked_stereo = dialog.click_control(settings::ids::STEREO_SETUP);
    let clicked_check = dialog.click_control(settings::ids::ENABLE_AUDIO);
    tools.pump(dialog.window());
    let mut got_stereo = false;
    let mut got_audio_check = false;
    while let Ok(ev) = rx.try_recv() {
        match ev {
            UiEvent::DialogButtonClicked {
                dialog_id: 13,
                control_id: settings::ids::STEREO_SETUP,
            } => got_stereo = true,
            UiEvent::DialogValueChanged {
                dialog_id: 13,
                control_id: settings::ids::ENABLE_AUDIO,
                ..
            } => got_audio_check = true,
            _ => {}
        }
    }
    report.check(
        "nested.stereo_button_bubbles",
        clicked_stereo && got_stereo,
        "Stereo Setup button inside Audio tab did not deliver DialogButtonClicked",
    );
    report.check(
        "nested.checkbox_inside_tab_bubbles",
        clicked_check && got_audio_check,
        "Enable audio checkbox inside Audio tab did not deliver DialogValueChanged",
    );

    // Open a real nested secondary dialog (PaletteEditor) owned by Settings.
    let (ntx, _nrx) = mpsc::channel::<UiEvent>();
    let palette_spec = PaletteState::new(palette_preset(0).unwrap_or_default()).spec();
    let nested = Dialog::modal(14, dialog.window(), &[], &palette_spec, None, false, ntx);
    match nested {
        Ok(child) => {
            tools.pump(child.window());
            report.check(
                "nested.child_disables_parent",
                !tools.enabled(dialog.window()) && tools.enabled(child.window()),
                "nested secondary dialog must disable Settings while staying enabled",
            );
            drop(child);
            tools.pump(dialog.window());
            report.check(
                "nested.parent_reenabled_after_close",
                tools.enabled(dialog.window()),
                "closing secondary dialog must re-enable Settings",
            );
        }
        Err(error) => report.check("nested.child_open", false, error),
    }
    drop(dialog);
}

fn patch_spec(out: &Path) -> Result<DialogSpec, String> {
    let rom = out.join("patch-picker.nes");
    for (ext, data) in [
        ("nes", preview::synthetic_ines()),
        ("ips", b"PATCHEOF".to_vec()),
        ("bps", b"BPS1".to_vec()),
    ] {
        std::fs::write(rom.with_extension(ext), data).map_err(|e| e.to_string())?;
    }
    let mut boot = Config::default().boot(out);
    boot.auto_patch = true;
    let prepared = crate::app_session::PreparedMedia::read(rom, &boot, false)?;
    require(prepared.patches().len() == 2, "Sidecar discovery failed")?;
    Ok(PatchPicker::new(prepared, None).spec())
}

fn expect(host: &Host, expected: UiEvent) -> Result<(), String> {
    let events = host.rx.try_iter().collect::<Vec<_>>();
    require(
        events.contains(&expected),
        format!("Expected {expected:?}, got {events:?}"),
    )
}

fn controls(
    host: &Host,
    dialog: &Dialog,
    name: &str,
    pause: &PauseWakeHandle,
    hidden: bool,
) -> Result<(), String> {
    let change = |control_id, value| {
        expect(
            host,
            UiEvent::DialogValueChanged {
                dialog_id: 1,
                control_id,
                value,
            },
        )
    };
    match name {
        "ShaderParameters" => {
            let last = yukines_desktop::ui::shader_parameters::ShaderParameterState::value_id(39);
            require(
                dialog.focus_control(last) && dialog.control_visible(last),
                "Last shader row is inaccessible",
            )?;
        }
        "PatchPicker" => {
            use yukines_desktop::ui::dialogs::PATCH_LIST;
            require(dialog.select_item(PATCH_LIST, 1), "Patch row selection")?;
            change(PATCH_LIST, DialogValue::Index(1))?;
        }
        "DipSwitches" => {
            require(dialog.click_control(dip_dialog::DIP_BIT_BASE), "DIP toggle")?;
            change(dip_dialog::DIP_BIT_BASE, DialogValue::Bool(false))?;
        }
        "ColorTuning" => {
            let id = color_dialog::ids::HUE;
            require(dialog.move_trackbar(id, 42), "Color slider")?;
            change(id, DialogValue::Int(42))?;
        }
        "InputConfig" => {
            use input_dialog::ids::*;
            dialog.select_tab(input_dialog::TAB_PAD1);
            require(dialog.click_control(PAD1_KEY_BASE), "Keyboard capture not started")?;
            probe::binding_key(dialog, PAD1_KEY_BASE, BindingKey::Letter)?;
            change(PAD1_KEY_BASE, DialogValue::Text("A".into()))?;
            require(
                dialog.click_control(GAMEPAD_BINDING_BASE)
                    && dialog.active_gamepad_capture() == Some(GAMEPAD_BINDING_BASE),
                "Gamepad capture not started",
            )?;
            probe::binding_key(dialog, GAMEPAD_BINDING_BASE, BindingKey::Clear)?;
            change(
                GAMEPAD_BINDING_BASE,
                DialogValue::Int(yukines_native_ui::sdl_input::UNBOUND_GAMEPAD_BUTTON),
            )?;
            require(
                dialog.active_gamepad_capture().is_none(),
                "Gamepad capture stuck",
            )?;
            require(
                dialog.enter_control_text(DEAD_ZONE, "62"),
                "Spin editing failed",
            )?;
            change(DEAD_ZONE, DialogValue::Int(62))?;
        }
        "TimerManager" => {
            use yukines_desktop::ui::timer_manager::ids;
            for control_id in [ids::SPLIT_EXAMPLE, ids::SPLIT_APPLY, ids::EXPORT_JSON, ids::EXPORT_CSV] {
                require(dialog.click_control(control_id), "Timer manager button")?;
                expect(host, UiEvent::DialogButtonClicked { dialog_id: 1, control_id })?;
            }
            require(dialog.click_control(dialog_ids::CANCEL), "Timer manager Close button")?;
            return expect(host, UiEvent::DialogClosed { dialog_id: 1, accepted: false });
        }
        "Settings" => {
            use yukines_desktop::ui::settings;
            dialog.select_tab(settings::TAB_TIMER);
            let opacity = settings::ids::TIMER_BG_OPACITY;
            require(dialog.enter_control_text(opacity, "100"), "Timer opacity editing failed")?;
            change(opacity, DialogValue::Int(100))?;
            dialog.select_tab(settings::TAB_SHORTCUTS);
            let key = settings::ids::SHORTCUT_KEY_BASE;
            require(dialog.click_control(key), "Shortcut capture not started")?;
            probe::binding_key(dialog, key, BindingKey::ModifiedLetter)?;
            change(key, DialogValue::Text(probe::modified_letter().to_owned()))?;
            let clear = settings::ids::SHORTCUT_CLEAR_BASE;
            require(dialog.click_control(clear), "Clear keyboard shortcut")?;
            expect(host, UiEvent::DialogButtonClicked { dialog_id: 1, control_id: clear })?;
            let last = settings::ids::SHORTCUT_JOY_BASE + settings::SHORTCUT_DEFAULTS.len() as u16 - 1;
            require(
                dialog.focus_control(last) && dialog.control_visible(last) && dialog.click_control(last)
                    && dialog.active_gamepad_capture() == Some(last),
                "Last shortcut gamepad field is inaccessible",
            )?;
            probe::binding_key(dialog, last, BindingKey::Clear)?;
            change(last, DialogValue::Int(yukines_native_ui::sdl_input::UNBOUND_GAMEPAD_BUTTON))?;
            dialog.select_tab(settings::TAB_GENERAL);
            require(
                dialog.select_item(settings::ids::DATA_KIND, 1),
                "Data folder selection",
            )?;
            change(settings::ids::DATA_KIND, DialogValue::Index(1))?;
            let nested = Dialog::show(
                2,
                dialog.window(),
                &[],
                &dip_dialog::DipState::new(0, false).spec(),
                Some(pause.clone()),
                DialogOptions {
                    hidden,
                    ..Default::default()
                },
                host.tx.clone(),
            )?;
            if hidden {
                check_background()?;
            }
            require(
                nested.click_control(dialog_ids::CANCEL),
                "Cancel nested dialog",
            )?;
            expect(
                host,
                UiEvent::DialogClosed {
                    dialog_id: 2,
                    accepted: false,
                },
            )?;
            drop(nested);
            require(pause.is_paused(), "Nested dialog unpaused owner")?;
            require(
                probe::perform_command(host.window.window()?, &host.menu, menu_ids::OPEN),
                "Menu target not installed",
            )?;
            require(
                host.rx
                    .try_iter()
                    .all(|ev| ev != UiEvent::MenuCommand(menu_ids::OPEN)),
                "Modal menu leaked",
            )?;
        }
        _ => return Ok(()),
    }
    require(
        dialog.click_control(dialog_ids::OK),
        format!("{name} OK button"),
    )?;
    expect(
        host,
        UiEvent::DialogClosed {
            dialog_id: 1,
            accepted: true,
        },
    )
}

fn live_checks(
    host: &mut Host,
    out: &Path,
    hidden: bool,
    report: &mut Report,
    cases: &mut Cases,
) -> Result<(), String> {
    let owner = host.window.window()?;
    let (game, status) = host.normal.sync_layout();
    require(
        game.w > 0 && game.h > 0 && status.is_some(),
        "Missing game viewport or status row",
    )?;
    let pause = PauseWakeHandle::new();
    let handle = host.menu.handle();
    let callback = handle.clone();
    let snapshot = menus::MenuSnapshot {
        has_media: true,
        paused: true,
        rta_mode: true,
        rta_timer_enabled: true,
        slot: 3,
        recent: vec!["A & B.nes".to_owned()],
        ..Default::default()
    };
    let _guard = WindowEvents::install(
        owner,
        pause.clone(),
        host.tx.clone(),
        &host.menu,
        Some(Box::new(move |popup| {
            let _ = menus::apply_snapshot(&snapshot, &callback, popup);
        })),
    )?;
    for language in ["en", "zh", "ja"] {
        i18n::set_language(language)?;
        let spec = menus::build_menu(&menus::MenuSnapshot::default(), false);
        host.menu.replace(owner, &spec, true)?;
        for id in menus::collect_submenus(&spec) {
            require(
                host.menu.submenu_handle(id).is_some(),
                format!("Missing menu {id}"),
            )?;
        }
        for id in [menu_ids::EMU_ROOT, menu_ids::RECENT, menu_ids::SLOT, menu_ids::TOOLS_ROOT] {
            require(probe::refresh_menu(owner, &host.menu, id), "Missing popup")?;
        }
        require(
            probe::checked(&handle, menu_ids::PAUSE) == Some(true),
            "Pause check not refreshed",
        )?;
        require(
            probe::checked(&handle, menu_ids::SLOT_ITEM + 3) == Some(true),
            "State slot not refreshed",
        )?;
        require(
            probe::perform_command(owner, &host.menu, menu_ids::RECENT_ITEM),
            "Dynamic item not enabled",
        )?;
        expect(host, UiEvent::MenuCommand(menu_ids::RECENT_ITEM))?;
        for id in [menu_ids::RTA_MODE, menu_ids::RTA_TIMER] {
            require(
                probe::checked(&handle, id) == Some(true),
                format!("Tools check {id} not refreshed"),
            )?;
        }
        for id in [
            menu_ids::RTA_MODE,
            menu_ids::RTA_TIMER,
            menu_ids::SETTINGS_RTA,
            menu_ids::SETTINGS_TIMER,
        ] {
            require(
                probe::perform_command(owner, &host.menu, id),
                format!("Missing Tools command {id}"),
            )?;
            expect(host, UiEvent::MenuCommand(id))?;
        }
        let extra = format!("native.shortcuts.{language}");
        if let Some(press) = probe::menu_shortcuts() {
            for (shortcut, id) in [
                (Shortcut::Open, menu_ids::OPEN),
                (Shortcut::Preferences, menu_ids::SETTINGS_GENERAL),
                (Shortcut::Fullscreen, menu_ids::FULLSCREEN),
            ] {
                press(owner, shortcut)?;
                expect(host, UiEvent::MenuCommand(id))?;
            }
            cases.pass(&extra, "System menu shortcuts");
        } else {
            cases.skip(&extra, "No additional system menu shortcuts");
            report.lines.push(format!(
                "SKIP  {language} additional system menu shortcuts unavailable"
            ));
        }
        cases.pass(
            &format!("ui.menu.{language}"),
            "Dynamic commands and checked state",
        );
        report.check(&format!("menu.{language}.refresh"), true, "");
        let mut specs = preview::all_specs(out);
        specs.push(("DipSwitches", dip_dialog::DipState::new(0x55, true).spec()));
        specs.push(("PatchPicker", patch_spec(out)?));
        specs.push((
            "ShaderParameters",
            preview::shader_parameter_demo(40).spec(),
        ));
        for (name, spec) in specs {
            for dpi in [96, 144, 192] {
                for tab in layout_check::validate_spec(&spec, dpi) {
                    require(
                        tab.ok(),
                        format!("{language} {name} {dpi} {}: {:?}", tab.tab, tab.problems),
                    )?;
                }
            }
            {
                let dialog = Dialog::show(
                    1,
                    owner,
                    &[],
                    &spec,
                    Some(pause.clone()),
                    DialogOptions {
                        hidden,
                        clear_modal_on_drop: true,
                        ..Default::default()
                    },
                    host.tx.clone(),
                )?;
                require(pause.load() & pause_bits::MODAL != 0, "Modal pause missing")?;
                if name == "Settings" {
                    SettingsState::new(&Config::default(), false, None, out).show_timer_swatches(&dialog);
                }
                for page in 0..dialog.tab_count() {
                    dialog.select_tab(page);
                    host.pump(Some(dialog.window()));
                    require(dialog.current_tab() == page, "Tab selection failed")?;
                    if hidden {
                        check_background()?;
                    }
                    write_capture(
                        &dialog,
                        &out.join(format!("{language}-{name}-{page}.png")),
                        hidden,
                        page > 0,
                    )?;
                    require(dialog.current_tab() == page, "Tab changed during capture")?;
                }
                require(
                    host.rx
                        .try_iter()
                        .all(|e| !matches!(e, UiEvent::DialogValueChanged { .. })),
                    format!("Unsolicited edits in {name}"),
                )?;
                controls(host, &dialog, name, &pause, hidden)?;
                if hidden {
                    check_background()?;
                }
            }
            require(
                pause.load() & pause_bits::MODAL == 0,
                "Modal pause not released",
            )?;
            report.check(&format!("dialog.{language}.{name}"), true, "");
            println!("PASS {language} {name}");
        }
    }
    require(
        host.rx
            .try_iter()
            .all(|e| !matches!(e, UiEvent::DialogValueChanged { .. })),
        "Unsolicited model edits",
    )?;
    Ok(())
}
