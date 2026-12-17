//! `--probe-ui`: M4 business behaviour + DPI layout + keyboard acceptance.
//!
//! Every assertion is real: the business checks exercise the very same
//! view-models the desktop uses, the DPI checks measure every control with the
//! platform-independent layout engine *and* the real GDI text extents, and the
//! window checks drive live pseudo-modal windows through the single message pump.

use yukines_desktop::input::{claim_gamepads, InputRouter};
use crate::probe::save_rgba_png;
use yukines_desktop::config::Config;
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
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use yukines_bridge::tools::{palette_preset, Cheat, GameGenie, ProActionRocky};
use yukines_desktop::native_ui::sdl_input::GamepadState;
use yukines_desktop::native_ui::win32::dialog::{DialogOptions, PseudoModalDialog};
use yukines_desktop::native_ui::win32::menu::MenuBarHost;
use yukines_desktop::native_ui::win32::{
    activate_window, bring_to_front, capture_dialog_dwm_rgba, capture_dialog_gdi_rgba,
    client_rect_screen, create_probe_host_window, destroy_window, focus_hwnd, is_descendant,
    is_window_enabled, measure_text_width, post_vk_to_window, pump_messages,
    set_thread_shift_state, window_rect_screen, window_text_of,
};
use yukines_desktop::native_ui::{DialogValue, UiEvent};

const DPIS: [u32; 3] = [96, 144, 192];
const VK_TAB: u16 = 0x09;
const VK_RETURN: u16 = 0x0D;
const VK_ESCAPE: u16 = 0x1B;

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

pub fn run_ui_probe(out_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(out_dir).map_err(|error| format!("{out_dir:?}: {error}"))?;
    let work = temp_root(out_dir);
    let mut report = Report::default();

    business_checks(&mut report, &work);
    floppy_menu_checks(&mut report);
    layout_checks(&mut report, out_dir, &work);
    window_checks(&mut report, out_dir, &work);

    report.write(&out_dir.join("ui_report.txt"))?;
    if report.failures == 0 {
        println!(
            "M4 UI PROBE PASSED: {} checks, report at {}",
            report.lines.iter().filter(|line| line.starts_with("PASS")).count(),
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
        let menu = match MenuBarHost::build(&menus::build_menu(&MenuSnapshot::default(), skin)) {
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
                (A, menu_ids::YUXING_DRIVE, menu_ids::YUXING_OPEN, menu_ids::YUXING_SAVE),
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
                    "Incorrect Win32 submenu or command state",
                );
            }
        }
    }
}

fn shader_parameter_checks(report: &mut Report, host: isize, out_dir: &Path) {
    report.section("Shader Parameters: native menus and long-list scrolling");
    for enabled in [false, true] {
        let snapshot = MenuSnapshot {
            can_edit_shader_parameters: enabled,
            ..MenuSnapshot::default()
        };
        for skin in [false, true] {
            let name = format!("shaderparams.menu.skin={skin}.enabled={enabled}");
            match MenuBarHost::build(&menus::build_menu(&snapshot, skin)) {
                Ok(menu) => {
                    let handle = menu.handle();
                    let owner = handle.owner_of_item(menu_ids::SHADER_PARAMETERS);
                    report.check(&name,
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
        let dialog = match PseudoModalDialog::open_with_options(
            31, host, &[], &spec, None,
            DialogOptions { forced_dpi: Some(dpi), ..DialogOptions::default() },
            tx,
        ) {
            Ok(dialog) => dialog,
            Err(error) => {
                report.check(&name, false, error);
                continue;
            }
        };
        let measured = validate_spec(&spec, dpi);
        report.check(&format!("{name}.measured"),
            measured.iter().all(|page| page.ok() && page.controls == EXPECTED_PAGE_CONTROLS),
            format!("{measured:?}"),
        );
        let clipped = dialog.verify_no_clipping();
        let all_created = dialog.control_rects().iter()
            .all(|(id, ..)| dialog.control_hwnd(*id).is_some_and(|hwnd| hwnd != 0));
        report.check(&format!("{name}.native_layout"),
            clipped.as_ref().is_ok_and(|&count| count == EXPECTED_PAGE_CONTROLS + spec.footer_buttons.len())
                && dialog.dpi() == dpi
                && dialog.control_pane_has_scrollbar(last)
                && dialog.fits_monitor_work_area()
                && all_created,
            format!("layout = {clipped:?}, viewport = {:?}", dialog.page_viewport(0)),
        );
        bring_to_front(dialog.hwnd(), false);
        pump_messages(Some(dialog.hwnd()));
        let stem = if dpi == 96 { "ui_shaderparams" } else { "ui_shaderparams_192" };
        capture_and_check(report, dialog.hwnd(), &out_dir.join(format!("{stem}.png")), &name);

        dialog.set_control_pane_offset(last, i32::MAX);
        pump_messages(Some(dialog.hwnd()));
        let visible = dialog.control_hwnd(last).is_some_and(|spin| {
            let Some((x, y, w, h)) = window_rect_screen(spin) else { return false };
            let pane = yukines_desktop::native_ui::win32::dialog::parent_of(spin);
            let Some((px, py, pw, ph)) = client_rect_screen(pane) else { return false };
            x >= px && y >= py && x + w <= px + pw && y + h <= py + ph
        });
        report.check(&format!("{name}.scroll_to_last"),
            visible && dialog.control_pane_offset(last).is_some_and(|offset| offset > 0),
            "the final parameter spin box was clipped or did not scroll into view",
        );
        capture_and_check(
            report, dialog.hwnd(), &out_dir.join(format!("{stem}_end.png")),
            &format!("{name}.end"),
        );
    }
}

// ---------------------------------------------------------------------------
// Business behaviour
// ---------------------------------------------------------------------------

fn business_checks(report: &mut Report, work: &Path) {
    report.section("Settings: 6 tabs, dirty tracking, Apply -> edit -> Cancel, fixed PAR");
    let state = SettingsState::new(&Config::default(), false, Some("probe".into()), work);
    let spec = state.spec();
    report.check(
        "settings.tabs",
        spec.tabs.len() == 6,
        format!("expected 6 tabs, found {}", spec.tabs.len()),
    );
    let titles: Vec<&str> = spec.tabs.iter().map(|tab| tab.title.as_str()).collect();
    report.check(
        "settings.tab_titles",
        titles
            == vec!["General", "Video", "Audio", "Input", "Shortcuts", "About"],
        format!("{titles:?}"),
    );
    let total: usize = yukines_desktop::native_ui::win32::dialog::measure_spec(&spec, 96)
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
        state.model.is_dirty() && state.model.dirty_controls() == vec![settings::ids::COMPOSITE_VIDEO],
        format!("{:?}", state.model.dirty_controls()),
    );
    let applied = state.apply();
    report.check(
        "settings.apply_commits",
        applied.is_ok()
            && state.config.text("CompositeVideo", "Off") == "NtscComposite"
            && !state.model.is_dirty(),
        format!("{applied:?} / composite={}", state.config.text("CompositeVideo", "Off")),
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

    report.section("InputConfig: 4 tabs, key capture, conflict detection, rollback");
    let mut input = InputState::new(&Config::default(), "probe.nes");
    report.check(
        "input.tabs",
        input.spec().tabs.len() == 4,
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
        input.model.len() == 8 * PAD_BUTTONS.len() + input_dialog::SHORTCUTS.len() + 7,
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
        decoded6.as_ref().map(|cheat| (cheat.address, cheat.value))
            == Ok((gg6.address, gg6.value)),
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
        decoded_par.as_ref().is_ok_and(|cheat| cheat.address == 0x8123),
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
        format!("len={} toggled={toggled} edited={edited}", cheats.cheats.len()),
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
            ((color >> 16) & 0xFF) == ((color >> 8) & 0xFF) && ((color >> 8) & 0xFF) == (color & 0xFF)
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
        actions
            .as_ref()
            .is_ok_and(|actions| actions.iter().any(|a| matches!(a, SessionAction::ReloadMedia)))
            && written.len() == original.len()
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
            && actions
                .as_ref()
                .is_ok_and(|actions| actions
                    .iter()
                    .any(|action| matches!(action, SessionAction::SelectNsfSong(4)))),
        format!("tracks={} selected={selected} {actions:?}", nsf.tracks.len()),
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
            report.check(&format!("layout.{name}.footer@{dpi}"), footer.is_empty(), footer.join(" | "));
            let controls: usize = tabs.iter().map(|tab| tab.controls).sum::<usize>()
                + spec.footer_buttons.len();
            report.check(
                &format!("layout.{name}.controls@{dpi}"),
                controls > 0,
                format!("{controls} controls"),
            );
        }
    }
    // Settings Audio mixer: 12 enable checkboxes + 12 volume sliders and the
    // three bulk actions must exist at every DPI; the Shortcuts list must be
    // tall enough to show ~16 actions without cramped scrolling.
    report.section("Settings audio mixer, video effects and shortcuts list");
    let settings_state =
        SettingsState::new_with_devices(&Config::default(), false, None, work, Vec::new());
    let settings_spec = settings_state.spec();
    let shortcuts = settings_state.shortcut_items();
    let defaults_ok = shortcuts.len() == settings::SHORTCUT_DEFAULTS.len()
        && shortcuts
            .iter()
            .zip(settings::SHORTCUT_DEFAULTS)
            .all(|(line, (_, key))| {
                let expected = if key == "None" {
                    yukines_desktop::i18n::t("common.none_paren")
                } else {
                    settings::pretty_key(key)
                };
                line.split('\t').nth(1) == Some(expected.as_str())
            });
    report.check(
        "settings.shortcuts_show_default_keys",
        defaults_ok,
        format!("{shortcuts:?}"),
    );
    for dpi in DPIS {
        let tabs = yukines_desktop::native_ui::win32::dialog::measure_spec(&settings_spec, dpi);
        let audio = tabs
            .get(settings::TAB_AUDIO)
            .cloned()
            .unwrap_or_else(|| yukines_desktop::native_ui::win32::dialog::MeasuredTab {
                title: String::new(),
                controls: Vec::new(),
                content_w: 0,
                content_h: 0,
                page_w: 0,
                page_h: 0,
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
        let height = shortcuts
            .controls
            .iter()
            .find(|control| control.id == settings::ids::SHORTCUT_LIST)
            .map(|control| control.rect.h)
            .unwrap_or(0);
        let needed = ((260.0 * f64::from(dpi)) / 96.0).round() as i32;
        report.check(
            &format!("settings.shortcuts_list_height@{dpi}"),
            height >= needed,
            format!("{height}px < {needed}px"),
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
    // smaller than the real GDI extent (otherwise labels would be clipped).
    let sample = "Smooth filtering (bilinear)";
    let real = measure_text_width(sample, 96);
    let estimate = yukines_desktop::native_ui::layout::estimate_text_width_dip(sample);
    report.check(
        "layout.text_estimate_is_conservative",
        real > 0 && estimate >= real,
        format!("estimate={estimate}px real={real}px"),
    );
}

/// Writes human-readable layout dumps so the orchestrator can eyeball sizes.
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


/// Captures a GDI dialog, writes the PNG and asserts that the client area was
/// actually painted (no black DWM surface, no clipped/blank quadrant).
///
/// `PrintWindow(..., 0)` walks `WM_PRINT`/`WM_PRINTCLIENT` synchronously, which
/// is the only reliable way to capture a freshly created GDI dialog. If a
/// control still renders blank we fall back to a composed screen capture.
fn capture_and_check(report: &mut Report, hwnd: isize, path: &Path, label: &str) {
    let name = format!("{label}.screenshot");
    let Some((wx, wy, ww, wh)) = window_rect_screen(hwnd) else {
        report.check(&name, false, "GetWindowRect failed");
        return;
    };
    let Some((cx, cy, cw, ch)) = client_rect_screen(hwnd) else {
        report.check(&name, false, "GetClientRect failed");
        return;
    };
    let origin = (cx - wx, cy - wy);

    // A newly selected page can still be partially painted on the DWM
    // surface. Ask the controls to paint synchronously into the bitmap first.
    let switched = label.starts_with("window.settings.tab");
    let (origin, cw, ch) = if switched {
        // Exclude the tab strip and footer from the content check.
        ((origin.0 + cw / 20, origin.1 + ch / 10), cw * 9 / 10, ch * 8 / 10)
    } else {
        (origin, cw, ch)
    };
    let mut problems = Vec::new();
    let mut accepted = None;
    for gdi in [switched, !switched] {
        let (kind, capture) = if gdi {
            ("gdi", capture_dialog_gdi_rgba(hwnd))
        } else {
            ("dwm", capture_dialog_dwm_rgba(hwnd))
        };
        accepted = try_capture(kind, capture, origin, (cw, ch), &mut problems);
        if accepted.is_some() {
            break;
        }
    }
    if accepted.is_none() {
        accepted = try_capture(
            "screen",
            yukines_desktop::native_ui::win32::capture_screen_rect_rgba(wx, wy, ww, wh),
            origin,
            (cw, ch),
            &mut problems,
        );
    }
    match accepted {
        Some((width, height, rgba)) => {
            if let Err(error) = save_rgba_png(path, width, height, &rgba) {
                report.check(&name, false, error);
            } else {
                report.check(&name, true, String::new());
                report.check(
                    &format!("{label}.png_written"),
                    path.exists(),
                    format!("{path:?} missing"),
                );
            }
        }
        None => report.check(&name, false, problems.join(" | ")),
    }
}


/// Accepts a capture only when the client area is actually painted.
fn try_capture(
    kind: &str,
    capture: Result<(u32, u32, Vec<u8>), String>,
    origin: (i32, i32),
    client: (i32, i32),
    problems: &mut Vec<String>,
) -> Option<(u32, u32, Vec<u8>)> {
    match capture {
        Ok((width, height, rgba)) => {
            if width <= 200 || height <= 150 {
                problems.push(format!("{kind}: {width}x{height} is too small"));
                return None;
            }
            match painted_stats(&rgba, width, height, origin, client) {
                Ok(stats) if stats.painted() => Some((width, height, rgba)),
                Ok(stats) => {
                    problems.push(format!("{kind}: {}", stats.describe()));
                    None
                }
                Err(error) => {
                    problems.push(format!("{kind}: {error}"));
                    None
                }
            }
        }
        Err(error) => {
            problems.push(format!("{kind}: {error}"));
            None
        }
    }
}

struct PaintStats {
    mean_luma: f64,
    spread: i32,
    black_fraction: f64,
    sampled: usize,
}

impl PaintStats {
    fn painted(&self) -> bool {
        self.mean_luma >= 40.0 && self.spread >= 30 && self.black_fraction < 0.5
    }

    fn describe(&self) -> String {
        format!(
            "mean luma {:.1}, spread {}, black {:.0}% of {} samples",
            self.mean_luma,
            self.spread,
            self.black_fraction * 100.0,
            self.sampled
        )
    }
}

/// Samples the client area of a captured window and reports how much of it was
/// painted (luminance mean/spread + pure-black fraction).
fn painted_stats(
    rgba: &[u8],
    width: u32,
    height: u32,
    origin: (i32, i32),
    client: (i32, i32),
) -> Result<PaintStats, String> {
    if rgba.len() < (width as usize) * (height as usize) * 4 {
        return Err("captured buffer is smaller than the image".to_string());
    }
    let (ox, oy) = origin;
    let (cw, ch) = client;
    if cw <= 4 || ch <= 4 {
        return Err(format!("client area {cw}x{ch} is empty"));
    }
    let x0 = ox.max(0) as u32 + 2;
    let y0 = oy.max(0) as u32 + 2;
    let x1 = ((ox + cw) as u32).min(width.saturating_sub(2));
    let y1 = ((oy + ch) as u32).min(height.saturating_sub(2));
    if x1 <= x0 || y1 <= y0 {
        return Err(format!(
            "client area {cw}x{ch} at ({ox},{oy}) is outside the capture {width}x{height}"
        ));
    }
    let mut sum = 0.0f64;
    let mut count = 0usize;
    let mut black = 0usize;
    let mut min = 255i32;
    let mut max = 0i32;
    let step = 4u32;
    let mut y = y0;
    while y < y1 {
        let mut x = x0;
        while x < x1 {
            let index = ((y as usize) * (width as usize) + x as usize) * 4;
            let r = i32::from(rgba[index]);
            let g = i32::from(rgba[index + 1]);
            let b = i32::from(rgba[index + 2]);
            let luma = (r * 30 + g * 59 + b * 11) / 100;
            sum += f64::from(luma);
            count += 1;
            if luma < 8 {
                black += 1;
            }
            min = min.min(luma);
            max = max.max(luma);
            x += step;
        }
        y += step;
    }
    if count == 0 {
        return Err("no client-area samples".to_string());
    }
    Ok(PaintStats {
        mean_luma: sum / count as f64,
        spread: max - min,
        black_fraction: black as f64 / count as f64,
        sampled: count,
    })
}

fn window_checks(report: &mut Report, out_dir: &Path, work: &Path) {
    report.section("Live windows: screenshots + IsDialogMessage traversal");
    let host = match create_probe_host_window("YukiNES M4 UI probe", 1000, 700) {
        Ok(host) => host,
        Err(error) => {
            report.check("window.host", false, error);
            return;
        }
    };
    bring_to_front(host, false);
    pump_messages(None);

    let specs = preview::all_specs(work);
    for (name, spec) in &specs {
        let (tx, _rx) = mpsc::channel::<UiEvent>();
        let dialog = match PseudoModalDialog::open(
            1,
            host,
            &[],
            spec,
            None,
            false,
            tx,
        ) {
            Ok(dialog) => dialog,
            Err(error) => {
                report.check(&format!("window.{name}.open"), false, error);
                continue;
            }
        };
        activate_window(dialog.hwnd());
        pump_messages(Some(dialog.hwnd()));
        bring_to_front(dialog.hwnd(), false);
        pump_messages(Some(dialog.hwnd()));
        let clipped = dialog.verify_no_clipping();
        report.check(
            &format!("window.{name}.no_clipping"),
            clipped.is_ok(),
            clipped.err().unwrap_or_default(),
        );
        if *name == "History" {
            use yukines_desktop::ui::history_dialog::{POSITION, PREVIEW};
            let pixels: Vec<_> = (0..256*240).flat_map(|n| {
                let x = n % 256;
                let y = n / 256;
                if (x/16+y/16)%2 == 0 { [38, 98, 168, 255] } else { [48, 147, 193, 255] }
            }).collect();
            dialog.set_frame_preview(PREVIEW, (256,240), &pixels);
            let long_range = dialog.read_values().iter().any(|(id,v)| *id==POSITION && v.as_int()==108178);
            report.check("history.32_bit_timeline", long_range, "30 minute trackbar");
            let controls = dialog.control_rects();
            let width = |id| controls.iter().find(|c| c.0 == id).map_or(0, |c| c.1.w);
            report.check("history.full_width", width(POSITION) > 0 && width(POSITION) == width(PREVIEW),
                "the timeline should fill the width of the preview");
            pump_messages(Some(dialog.hwnd()));
        }
        let shot = out_dir.join(format!("ui_{}.png", name.to_ascii_lowercase()));
        capture_and_check(report, dialog.hwnd(), &shot, &format!("window.{name}"));
        if *name == "Cheats" {
            use yukines_desktop::ui::cheat_finder::{CheatFinder, Filter, RESULTS, STATUS, WRAM};
            let mut finder = CheatFinder::default();
            finder.scan(|a| if a == 0x42 || a == 0x6123 { 3 } else { 0 }, true, Filter::Equal(3));
            finder.scan(|a| if a == 0x42 { 2 } else { 1 }, true, Filter::Decreased);
            let show_results = |window: &PseudoModalDialog| {
                window.select_tab(1);
                window.set_list_items(RESULTS, &finder.items(), 1);
                window.set_control_text(STATUS, &finder.status());
                window.click_control(WRAM);
                pump_messages(Some(window.hwnd()));
            };
            show_results(&dialog);
            report.check("cheats.finder_selection", dialog.current_tab() == 1 &&
                dialog.read_values().contains(&(RESULTS, DialogValue::Index(1))), "second result");
            capture_and_check(report, dialog.hwnd(), &out_dir.join("ui_cheat_finder.png"), "window.cheat_finder");
            let (tx, _rx) = mpsc::channel();
            match PseudoModalDialog::open_with_options(
                32, dialog.hwnd(), &[], spec, None,
                DialogOptions { forced_dpi: Some(192), ..DialogOptions::default() }, tx,
            ) {
                Ok(large) => {
                    show_results(&large);
                    let height = large.control_rects().into_iter()
                        .find(|c| c.0 == RESULTS).map_or(0, |c| c.1.h);
                    let minimum = 2 * cheats_dialog::MIN_LIST_HEIGHT_DIP;
                    report.check("cheats.finder_fit@192",
                        large.fits_monitor_work_area() && large.verify_no_clipping().is_ok()
                            && height >= minimum && (!large.page_has_scrollbar(1) || height == minimum),
                        format!("list height {height}, viewport {:?}", large.page_viewport(1)));
                    capture_and_check(report, large.hwnd(), &out_dir.join("ui_cheat_finder_192.png"),
                        "window.cheat_finder@192");
                }
                Err(error) => report.check("cheats.finder_fit@192", false, error),
            }
            dialog.select_tab(0);
        }

        // Custom controls keep their state in GWLP_USERDATA: a missing
        // WM_CREATE handler would leave them empty without failing anything
        // that only looks at screenshots.
        if *name == "PaletteEditor" {
            let colors = dialog
                .grid_colors(palette_dialog::ids::GRID)
                .unwrap_or([0u32; 64]);
            let populated = colors.iter().filter(|color| **color & 0x00FF_FFFF != 0).count();
            report.check(
                "window.paletteeditor.grid_populated",
                populated >= 32,
                format!("{populated}/64 swatches are black"),
            );
            let hex = dialog
                .read_values()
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
            let values = dialog.read_values();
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
                format!("active capture {active:?}, focused window {}", focus_hwnd()),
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
            let native_binding = dialog
                .read_values()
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
            // Live audio mixer: every channel must be bound in the native tab.
            dialog.select_tab(settings::TAB_AUDIO);
            pump_messages(Some(dialog.hwnd()));
            let values = dialog.read_values();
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
                pump_messages(Some(dialog.hwnd()));
                let clipped = dialog.verify_no_clipping();
                report.check(
                    &format!("window.settings.tab{tab}.no_clipping"),
                    clipped.is_ok(),
                    clipped.err().unwrap_or_default(),
                );
                let shot = out_dir.join(format!("ui_settings_tab{tab}.png"));
                capture_and_check(
                    report,
                    dialog.hwnd(),
                    &shot,
                    &format!("window.settings.tab{tab}"),
                );
            }
            dialog.select_tab(0);
        }
    }

    keyboard_checks(report, out_dir, host, work);
    modeless_checks(report, host, work);
    focus_scroll_checks(report, host, work);
    nested_button_checks(report, host, work);
    shader_parameter_checks(report, host, out_dir);
    destroy_window(host);
    pump_messages(None);
    let _ = out_dir;
}

fn keyboard_checks(report: &mut Report, out_dir: &Path, host: isize, work: &Path) {
    let settings = SettingsState::new(&Config::default(), false, None, work).spec();
    let (tx, rx) = mpsc::channel::<UiEvent>();
    let dialog = match PseudoModalDialog::open(9, host, &[], &settings, None, false, tx) {
        Ok(dialog) => dialog,
        Err(error) => {
            report.check("keyboard.open", false, error);
            return;
        }
    };
    activate_window(dialog.hwnd());
    pump_messages(Some(dialog.hwnd()));
    // Focus a concrete control so the traversal starts from a known tab stop.
    dialog.focus_control(settings::ids::PAUSE_BACKGROUND);
    pump_messages(Some(dialog.hwnd()));
    report.check(
        "keyboard.focus_inside_dialog",
        is_descendant(dialog.hwnd(), focus_hwnd()),
        format!(
            "focus {:?} is not inside dialog {:?}",
            focus_hwnd(),
            dialog.hwnd()
        ),
    );

    // `WM_KEYDOWN` always arrives at the focused control in real dispatch.
    let tab_target = |dialog_hwnd: isize| {
        let focused = focus_hwnd();
        if focused != 0 {
            focused
        } else {
            dialog_hwnd
        }
    };

    let mut visited = Vec::new();
    visited.push(focus_hwnd());
    report.check(
        "keyboard.initial_focus",
        visited[0] != 0 && visited[0] != dialog.hwnd(),
        format!("focus={:?}", visited[0]),
    );
    for step in 0..4 {
        post_vk_to_window(tab_target(dialog.hwnd()), VK_TAB);
        pump_messages(Some(dialog.hwnd()));
        let focus = focus_hwnd();
        let moved = visited.last() != Some(&focus);
        report.check(
            &format!("keyboard.tab{step}"),
            moved && focus != 0,
            format!("focus stayed on {focus}"),
        );
        visited.push(focus);
    }

    // Shift+Tab must walk backwards. `IsDialogMessageW` reads
    // `GetKeyState(VK_SHIFT)` from the current thread, so set that state
    // directly instead of relying on injected hardware input.
    let before = focus_hwnd();
    set_thread_shift_state(true);
    post_vk_to_window(tab_target(dialog.hwnd()), VK_TAB);
    pump_messages(Some(dialog.hwnd()));
    set_thread_shift_state(false);
    pump_messages(Some(dialog.hwnd()));
    let after = focus_hwnd();
    report.check(
        "keyboard.shift_tab",
        after != before && visited.contains(&after),
        format!("shift+tab moved {before} -> {after}"),
    );

    // Enter activates the default OK button, Esc cancels.
    post_vk_to_window(tab_target(dialog.hwnd()), VK_RETURN);
    let mut accepted = false;
    for _ in 0..24 {
        pump_messages(Some(dialog.hwnd()));
        while let Ok(event) = rx.try_recv() {
            if matches!(event, UiEvent::DialogClosed { dialog_id: 9, accepted: true }) {
                accepted = true;
            }
        }
        if accepted {
            break;
        }
    }
    report.check("keyboard.enter_accepts", accepted, "Enter did not raise IDOK");

    post_vk_to_window(tab_target(dialog.hwnd()), VK_ESCAPE);
    let mut cancelled = false;
    for _ in 0..24 {
        pump_messages(Some(dialog.hwnd()));
        while let Ok(event) = rx.try_recv() {
            if matches!(event, UiEvent::DialogClosed { dialog_id: 9, accepted: false }) {
                cancelled = true;
            }
        }
        if cancelled {
            break;
        }
    }
    report.check("keyboard.esc_cancels", cancelled, "Esc did not raise IDCANCEL");
    // Drop the 96 DPI dialog before the 200% DPI one so they never overlap.
    drop(dialog);

    // 200% DPI capture of the settings window for visual inspection.
    let (tx, _rx) = mpsc::channel::<UiEvent>();
    if let Ok(high) = PseudoModalDialog::open_with_options(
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
        activate_window(high.hwnd());
        pump_messages(Some(high.hwnd()));
        bring_to_front(high.hwnd(), false);
        pump_messages(Some(high.hwnd()));
        let clipped = high.verify_no_clipping();
        report.check(
            "window.settings@192.no_clipping",
            clipped.is_ok(),
            clipped.err().unwrap_or_default(),
        );
        capture_and_check(
            report,
            high.hwnd(),
            &out_dir.join("ui_settings_192dpi.png"),
            "window.settings@192",
        );
    }
}

fn modeless_checks(report: &mut Report, host: isize, work: &Path) {
    let mut state = LogState::new(200);
    state.append("first line");
    let (tx, _rx) = mpsc::channel::<UiEvent>();
    let dialog = match PseudoModalDialog::open_modeless(
        11,
        host,
        &state.spec(),
        DialogOptions::default(),
        tx,
    ) {
        Ok(dialog) => dialog,
        Err(error) => {
            report.check("log.open_modeless", false, error);
            return;
        }
    };
    pump_messages(Some(dialog.hwnd()));
    report.check(
        "log.owner_stays_enabled",
        is_window_enabled(host) && is_window_enabled(dialog.hwnd()),
        "the modeless Log window must not disable the owner",
    );

    let appended = dialog
        .control_hwnd(log_ids::TEXT)
        .map(|hwnd| window_text_of(hwnd).contains("first line"))
        .unwrap_or(false);
    report.check(
        "log.initial_content",
        appended,
        "the log buffer must be mirrored into the read-only view",
    );

    // Live append through the same path the desktop uses.
    state.append("live append line");
    dialog.write_values(&state.model);
    pump_messages(Some(dialog.hwnd()));
    let live = dialog
        .control_hwnd(log_ids::TEXT)
        .map(|hwnd| window_text_of(hwnd).contains("live append line"))
        .unwrap_or(false);
    report.check("log.live_append", live, "appended line missing from the view");

    state.clear();
    dialog.write_values(&state.model);
    pump_messages(Some(dialog.hwnd()));
    let cleared = dialog
        .control_hwnd(log_ids::TEXT)
        .map(|hwnd| window_text_of(hwnd).is_empty())
        .unwrap_or(false);
    report.check("log.clear", cleared, "Clear did not empty the view");
    let _ = work;
    drop(dialog);
    report.check(
        "log.owner_reenabled",
        is_window_enabled(host),
        "closing the Log window left the owner disabled",
    );
}

fn focus_scroll_checks(report: &mut Report, host: isize, work: &Path) {
    // `AutoSize` means the real StereoSetup no longer scrolls, so squeeze this
    // instance (compact height) to exercise focus-reveal + wheel scrolling
    // end-to-end through a genuinely overflowed page viewport.
    let mut spec = StereoState::new(&Config::default()).spec();
    spec.height_dip = 280;
    let (tx, _rx) = mpsc::channel::<UiEvent>();
    let dialog = match PseudoModalDialog::open(12, host, &[], &spec, None, false, tx) {
        Ok(dialog) => dialog,
        Err(error) => {
            report.check("focus_scroll.open", false, error);
            return;
        }
    };
    bring_to_front(dialog.hwnd(), false);
    pump_messages(Some(dialog.hwnd()));

    let last_pan = CHANNEL_BASE + 11 * stereo_dialog::CHANNEL_STRIDE + 2;
    let before = dialog.control_pane_offset(last_pan).unwrap_or(0);
    let focused = dialog.focus_control(last_pan);
    for _ in 0..8 {
        pump_messages(Some(dialog.hwnd()));
    }
    let after = dialog.control_pane_offset(last_pan).unwrap_or(0);
    report.check(
        "focus_scroll.below_the_fold_reveals",
        focused && after > before && after > 0,
        format!("offset {before} -> {after}"),
    );

    // Mouse-wheel scrolling moves the same pane.
    dialog.set_control_pane_offset(last_pan, 0);
    pump_messages(Some(dialog.hwnd()));
    let wheel_before = dialog.control_pane_offset(last_pan).unwrap_or(0);
    let wheel_after = dialog
        .wheel_control_pane(last_pan, -120)
        .unwrap_or(wheel_before);
    report.check(
        "focus_scroll.mouse_wheel",
        wheel_before == 0 && wheel_after > 0,
        format!("wheel offset {wheel_before} -> {wheel_after}"),
    );
    drop(dialog);
    let _ = work;
}

/// Verifies that clicking buttons and checkboxes inside tabbed ScrollPanes bubbles
/// `WM_COMMAND` up to the dialog and that nested secondary dialogs disable/re-enable
/// their parent dialog cleanly.
fn nested_button_checks(report: &mut Report, host: isize, work: &Path) {
    let settings = SettingsState::new(&Config::default(), false, None, work);
    let (tx, rx) = mpsc::channel::<UiEvent>();
    let dialog = match PseudoModalDialog::open(13, host, &[], &settings.spec(), None, false, tx) {
        Ok(dialog) => dialog,
        Err(error) => {
            report.check("nested.settings_open", false, error);
            return;
        }
    };
    dialog.write_values(&settings.model);
    activate_window(dialog.hwnd());
    pump_messages(Some(dialog.hwnd()));
    // Drain any stray events (there should be none thanks to suppress_events).
    let spurious: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    report.check(
        "nested.write_values_no_spurious_events",
        spurious.is_empty(),
        format!("spurious events on open: {spurious:?}"),
    );

    // Click "Palette editor..." on the Video tab.
    dialog.select_tab(settings::TAB_VIDEO);
    pump_messages(Some(dialog.hwnd()));
    let clicked_pal = dialog.click_control(settings::ids::PALETTE_EDITOR);
    pump_messages(Some(dialog.hwnd()));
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
    pump_messages(Some(dialog.hwnd()));
    let clicked_stereo = dialog.click_control(settings::ids::STEREO_SETUP);
    let clicked_check = dialog.click_control(settings::ids::ENABLE_AUDIO);
    pump_messages(Some(dialog.hwnd()));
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
    let nested = PseudoModalDialog::open(14, dialog.hwnd(), &[], &palette_spec, None, false, ntx);
    match nested {
        Ok(child) => {
            pump_messages(Some(child.hwnd()));
            report.check(
                "nested.child_disables_parent",
                !is_window_enabled(dialog.hwnd()) && is_window_enabled(child.hwnd()),
                "nested secondary dialog must disable Settings while staying enabled",
            );
            drop(child);
            pump_messages(Some(dialog.hwnd()));
            report.check(
                "nested.parent_reenabled_after_close",
                is_window_enabled(dialog.hwnd()),
                "closing secondary dialog must re-enable Settings",
            );
        }
        Err(error) => report.check("nested.child_open", false, error),
    }
    drop(dialog);
}
