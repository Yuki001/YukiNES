//! Localization (i18n) tests:
//! - Resource completeness and placeholder parity across en / zh / ja JSON files
//! - First-launch OS locale matching + persistence vs subsequent config-driven startup
//! - External file loading from a custom `Locales/` directory
//! - Menu / Settings / Dialog live switching
//! - Native font layout validation across all 3 languages at 96 / 144 / 192 DPI

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use yukines_desktop::config::{Config, ConfigStore};
use yukines_desktop::i18n::{
    self, discover_languages_in, load_catalog_file, resolve_language_code,
    resolve_startup_language, LanguageInfo,
};
use yukines_desktop::native_ui::DialogValue;
use yukines_desktop::ui::barcode_dialog::{self, BarcodeState};
use yukines_desktop::ui::dialogs::SessionAction;
use yukines_desktop::ui::layout_check::{validate_footer, validate_spec};
use yukines_desktop::ui::menus::{self, ids as menu_ids, MenuItemSpec, MenuSnapshot};
use yukines_desktop::ui::preview;
use yukines_desktop::ui::settings::{self, SettingsState};

static I18N_TEST_LOCK: Mutex<()> = Mutex::new(());

fn locales_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../yukines-desktop/Locales")
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "yukines-i18n-{tag}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct LanguageGuard;

impl Drop for LanguageGuard {
    fn drop(&mut self) {
        i18n::set_locales_dir(None);
        let _ = i18n::set_language("en");
    }
}

fn extract_placeholders(value: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '{' {
            let mut name = String::new();
            while let Some(&next) = chars.peek() {
                chars.next();
                if next == '}' {
                    if !name.is_empty() {
                        set.insert(name);
                    }
                    break;
                }
                name.push(next);
            }
        }
    }
    set
}

#[test]
fn locale_resource_files_have_identical_keys_and_placeholders() {
    let dir = locales_dir();
    let en = load_catalog_file(&dir.join("en.json")).expect("load en.json");
    let zh = load_catalog_file(&dir.join("zh.json")).expect("load zh.json");
    let ja = load_catalog_file(&dir.join("ja.json")).expect("load ja.json");

    let en_keys: BTreeSet<&String> = en.keys().collect();
    let zh_keys: BTreeSet<&String> = zh.keys().collect();
    let ja_keys: BTreeSet<&String> = ja.keys().collect();

    assert_eq!(en_keys, zh_keys, "zh.json key mismatch against en.json");
    assert_eq!(en_keys, ja_keys, "ja.json key mismatch against en.json");

    for (code, catalog) in [("en", &en), ("zh", &zh), ("ja", &ja)] {
        assert!(
            !catalog.is_empty(),
            "{code}.json should contain translation entries"
        );
        for (key, value) in catalog {
            assert!(
                !value.trim().is_empty(),
                "{code}.json key '{key}' must not be empty"
            );
            let expected = extract_placeholders(&en[key]);
            let actual = extract_placeholders(value);
            assert_eq!(
                actual, expected,
                "{code}.json key '{key}' placeholder mismatch: expected {expected:?}, got {actual:?}"
            );
        }
    }
    assert_eq!(en["meta.name"], "English");
    assert_eq!(zh["meta.name"], "简体中文");
    assert_eq!(ja["meta.name"], "日本語");
    for (catalog, machine, batong) in [
        (&en, "Yuxing", "Batong"),
        (&zh, "裕兴", "八通"),
        (&ja, "裕興", "八通"),
    ] {
        let drive_a = catalog["menu.emu.yuxing_drive"].replace('&', "");
        let drive_b = catalog["menu.emu.sb_drive"].replace('&', "");
        assert!(drive_a.contains(machine) && drive_a.contains("Bung MFC") && drive_a.ends_with(" A"));
        assert!(drive_a.contains(batong));
        let cards = &catalog["peripheral_guide.item.learning_cards"];
        for host in ["[BIOS] Batong BT-686", "Pyramid PEC-9388 (T1037)", "Pyramid PEC-9588"] {
            assert!(cards.contains(host));
        }
        assert!(drive_b.contains("SB-2000") && drive_b.ends_with(" B"));
    }
}

#[test]
fn all_osd_tip_messages_fit_the_overlay_in_en_zh_ja() {
    use yukines_desktop::osd::{self, OsdState};
    let reused = [
        "barcode.sent",
        "movie.finished",
        "movie.no_movie",
        "movie.playing",
        "movie.read_only_on",
        "movie.read_write_on",
        "movie.recording",
        "movie.stopped",
        "status.dip_applied",
        "status.fast",
        "status.fds_switched",
        "status.per_game_cleared",
        "status.per_game_saved",
        "status.slot",
        "status.slow",
        "status.tape_playing",
        "status.tape_recording",
        "status.tape_stopped",
        "status.vs_coin1",
        "status.vs_coin2",
        "status.vs_service",
    ];
    let fill_placeholders = |value: &str| {
        value
            .replace("{slot}", "10")
            .replace("{frame}", "9999999")
            .replace("{hex}", "0xFF")
            .replace("{lang}", "日本語")
            .replace("{speed}", "12.5%")
            .replace("{side}", "Disk 2 Side B")
            .replace("{stem}", "long-game-name.nes")
    };
    let game = OsdState {
        enabled: true,
        ..Default::default()
    };
    for code in ["en", "zh", "ja"] {
        let catalog = load_catalog_file(&locales_dir().join(format!("{code}.json")))
            .unwrap_or_else(|e| panic!("load {code}.json: {e}"));
        for (key, value) in &catalog {
            if !key.starts_with("tip.") && !reused.contains(&key.as_str()) {
                continue;
            }
            let message = fill_placeholders(value);
            for (w, h) in [(256, 240), (512, 448), (769, 720)] {
                let layout = osd::layout_with_tip(&game, w, h, Some((&message, false)));
                assert_eq!(layout.text.len(), 1, "[{code}] {key} at {w}x{h}");
                assert_eq!(layout.fills.len(), 1, "[{code}] {key} at {w}x{h}");
                let bg = layout.fills[0];
                assert!(
                    bg.x >= 0 && bg.x + bg.w <= w && bg.y >= 0 && bg.y + bg.h <= h,
                    "[{code}] {key} panel {bg:?} out of {w}x{h}"
                );
                assert!(
                    !layout.text[0].text.is_empty(),
                    "[{code}] {key} rendered empty text"
                );
            }
        }
    }
}

#[test]
fn datach_dialog_validates_entry_and_generates_ean13() {
    let mut dialog = BarcodeState::default();
    assert_eq!(dialog.code(), None);
    for code in ["01234567", "4006381333931"] {
        dialog.model.set(barcode_dialog::CODE, DialogValue::Text(code.into()));
        assert_eq!(dialog.code(), Some(code));
    }
    for code in ["0123456", "012345678901", "0123x567", "１２３４５６７８"] {
        dialog.model.set(barcode_dialog::CODE, DialogValue::Text(code.into()));
        assert_eq!(dialog.code(), None);
    }
    dialog.generate();
    let ean = dialog.code().expect("generated barcode is valid");
    assert_eq!(ean.len(), 13);
    let checksum: u32 = ean.bytes().enumerate()
        .map(|(index, digit)| u32::from(digit - b'0') * [1, 3][index % 2])
        .sum();
    assert_eq!(checksum % 10, 0);
}

#[test]
fn datach_menu_tracks_reader_capability() {
    for has_barcode_reader in [false, true] {
        let snapshot = MenuSnapshot { has_barcode_reader, ..MenuSnapshot::default() };
        assert!(menus::fixed_states(&snapshot).iter().any(
            |(id, _, _, enabled)| *id == menu_ids::BARCODE && *enabled == has_barcode_reader
        ));
    }
}

#[test]
fn first_startup_defaults_to_english_and_subsequent_startup_reads_config() {
    let dir = locales_dir();
    let available = discover_languages_in(Some(&dir));
    let codes: Vec<&str> = available.iter().map(|lang| lang.code.as_str()).collect();
    assert_eq!(codes, vec!["en", "zh", "ja"]);

    assert_eq!(resolve_language_code("zh", &available), "zh");
    assert_eq!(resolve_language_code("zh-CN", &available), "zh");
    assert_eq!(resolve_language_code("ja-JP", &available), "ja");
    assert_eq!(resolve_language_code("en-US", &available), "en");
    assert_eq!(resolve_language_code("de-DE", &available), "en");

    // Simulate first startup: no config.json yet -> defaults to English and persists it.
    let temp = TempDir::new("startup");
    let mut store = ConfigStore::open(temp.0.clone());
    let (lang, first_run) = resolve_startup_language(&mut store.values, &available);
    assert_eq!(lang, "en");
    assert!(first_run);
    assert_eq!(store.values.text("Language", ""), "en");
    store.save().expect("save config on first startup");

    // Subsequent startup reads configured English directly.
    let mut second = ConfigStore::open(temp.0.clone());
    let (lang2, first_run2) = resolve_startup_language(&mut second.values, &available);
    assert_eq!(lang2, "en");
    assert!(!first_run2);

    // User switches to Chinese and restarts -> reads Chinese directly from config.
    second.values.set("Language", "zh");
    second.save().expect("save switched language zh");
    let mut third = ConfigStore::open(temp.0.clone());
    let (lang3, first_run3) = resolve_startup_language(&mut third.values, &available);
    assert_eq!(lang3, "zh");
    assert!(!first_run3);

    // User switches to Japanese and restarts -> reads Japanese directly from config.
    third.values.set("Language", "ja");
    third.save().expect("save switched language ja");
    let mut fourth = ConfigStore::open(temp.0.clone());
    let (lang4, first_run4) = resolve_startup_language(&mut fourth.values, &available);
    assert_eq!(lang4, "ja");
    assert!(!first_run4);
}

#[test]
fn reads_translations_from_external_locale_resource_file() {
    let _lock = I18N_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _guard = LanguageGuard;

    let temp = TempDir::new("external-file");
    let custom_en = r#"{
        "meta.name": "Custom English",
        "menu.file": "&CustomFile",
        "settings.title": "Custom Settings Title"
    }"#;
    fs::write(temp.0.join("en.json"), custom_en).unwrap();
    fs::write(
        temp.0.join("zh.json"),
        r#"{
            "meta.name": "自定义中文",
            "menu.file": "自定文件(&F)",
            "settings.title": "自定义设置"
        }"#,
    )
    .unwrap();

    i18n::set_locales_dir(Some(temp.0.clone()));
    let langs = i18n::available_languages();
    assert_eq!(
        langs
            .iter()
            .map(|l: &LanguageInfo| (l.code.as_str(), l.name.as_str()))
            .collect::<Vec<_>>(),
        vec![("en", "Custom English"), ("zh", "自定义中文")]
    );

    // Background snapshots reuse the discovered list. Opening the language
    // menu discovers new packs, and changing language sees removals too.
    let extra = temp.0.join("fr.json");
    fs::write(&extra, r#"{"meta.name":"Français"}"#).unwrap();
    assert_eq!(i18n::cached_languages(), langs);
    let expanded = i18n::available_languages();
    assert!(expanded.iter().any(|l| l.code == "fr" && l.name == "Français"));
    fs::remove_file(extra).unwrap();
    assert_eq!(i18n::cached_languages(), expanded);
    i18n::set_language("en").unwrap();
    assert_eq!(i18n::cached_languages(), langs);
    assert_eq!(i18n::t("menu.file"), "&CustomFile");
    assert_eq!(i18n::t("settings.title"), "Custom Settings Title");

    i18n::set_language("zh").unwrap();
    assert_eq!(i18n::t("menu.file"), "自定文件(&F)");
    assert_eq!(i18n::t("settings.title"), "自定义设置");
    // Missing key falls back cleanly to English external file.
    assert_eq!(i18n::t("common.ok"), "common.ok");
}

#[test]
fn menu_and_settings_switch_between_en_zh_ja() {
    let _lock = I18N_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _guard = LanguageGuard;
    i18n::set_locales_dir(Some(locales_dir()));

    let dir = TempDir::new("switch");

    for (code, expected_file_menu, expected_settings_title, expected_tab0) in [
        ("en", "&File", "Settings", "General"),
        ("zh", "文件(&F)", "设置", "常规"),
        ("ja", "ファイル(&F)", "設定", "全般"),
    ] {
        i18n::set_language(code).unwrap();
        let snapshot = MenuSnapshot::default();
        let spec = menus::build_menu(&snapshot, false);
        let root_file = match &spec.items[0] {
            MenuItemSpec::Submenu { text, .. } => text.clone(),
            _ => panic!("first root must be File submenu"),
        };
        assert_eq!(root_file, expected_file_menu);
        let expected_slow = match code {
            "zh" => "慢动作 12.5%",
            "ja" => "スロー 12.5%",
            _ => "Slow 12.5%",
        };
        assert_eq!(
            i18n::tf("status.slow", &[("speed", &settings::speed_percent(125))]),
            expected_slow
        );

        // No duplicate mnemonics (&X) within any top-level menu or direct submenu level.
        fn extract_mnemonic(text: &str) -> Option<char> {
            let main = text.split('\t').next().unwrap_or(text);
            let mut chars = main.chars().peekable();
            while let Some(ch) = chars.next() {
                if ch == '&' {
                    match chars.peek().copied() {
                        Some('&') => {
                            chars.next();
                        }
                        Some(next) if next.is_ascii_alphanumeric() => {
                            return Some(next.to_ascii_uppercase());
                        }
                        _ => {}
                    }
                }
            }
            None
        }
        fn check_unique_mnemonics(scope: &str, items: &[MenuItemSpec], code: &str) {
            let mut seen = std::collections::HashMap::<char, String>::new();
            for item in items {
                let text = match item {
                    MenuItemSpec::Action { text, .. }
                    | MenuItemSpec::Check { text, .. }
                    | MenuItemSpec::Radio { text, .. }
                    | MenuItemSpec::Submenu { text, .. } => text,
                    MenuItemSpec::Separator => continue,
                };
                if let Some(key) = extract_mnemonic(text) {
                    if let Some(prev) = seen.insert(key, text.clone()) {
                        panic!("[{code}] duplicate mnemonic '&{key}' in {scope}: '{prev}' vs '{text}'");
                    }
                }
                if let MenuItemSpec::Submenu { text, items, .. } = item {
                    check_unique_mnemonics(text, items, code);
                }
            }
        }
        check_unique_mnemonics("menu bar", &spec.items, code);

        // Shortcut strings remain intact across all translations.
        let items = menus::collect_items(&spec);
        let shortcut = |id: u16| {
            items
                .iter()
                .find(|(found, ..)| *found == id)
                .map(|(_, text, ..)| text.clone())
                .unwrap_or_default()
        };
        assert!(shortcut(menu_ids::SAVE_STATE).contains("F5"));
        assert!(shortcut(menu_ids::LOAD_STATE).contains("F8"));
        assert!(shortcut(menu_ids::SCREENSHOT).contains("F9"));
        assert!(shortcut(menu_ids::RECORD_AVI).ends_with("\tCtrl+R"));
        assert!(shortcut(menu_ids::MOVIE_RECORD).ends_with("\tCtrl+M"));
        assert!(!shortcut(menu_ids::MOVIE_STOP).contains('\t'));
        for action in ["ToggleAviRecording", "ToggleMovieRecording"] {
            let label = settings::shortcut_action_label(action);
            assert!(!label.is_empty() && !label.starts_with("settings.shortcuts."));
        }
        assert!(shortcut(menu_ids::FULLSCREEN).contains("Alt+Enter"));
        assert!(shortcut(menu_ids::SETTINGS_GENERAL).contains("F12"));
        assert!(items.iter().any(|(id, ..)| *id == menu_ids::LANGUAGE_ITEM));

        let settings = SettingsState::new(&Config::default(), false, None, &dir.0);
        let dlg = settings.spec();
        assert_eq!(dlg.title, expected_settings_title);
        assert_eq!(dlg.tabs[0].title, expected_tab0);
        #[cfg(target_os = "macos")]
        {
            let tabs = yukines_desktop::native_ui::dialog_layout::measure_spec(&dlg, 96);
            let about = &tabs[settings::TAB_ABOUT].controls;
            assert!(about.iter().any(|row| row.text.contains("Metal") && row.text.contains("SDL3")));
            assert!(about.iter().any(|row| row.text.contains("AppKit")));
            assert!(about.iter().all(|row| !row.text.contains("Win32")));
        }
    }

    // Changing Language in Settings emits SessionAction::SetLanguage and writes config.
    i18n::set_language("en").unwrap();
    let mut settings = SettingsState::new(&Config::default(), false, None, &dir.0);
    let ja_index = settings
        .languages
        .iter()
        .position(|lang| lang.code == "ja")
        .expect("ja language entry");
    settings.apply_value(settings::ids::LANGUAGE, DialogValue::Index(ja_index));
    let actions = settings.apply().expect("apply language change");
    assert_eq!(settings.config.text("Language", ""), "ja");
    assert!(actions
        .iter()
        .any(|action| matches!(action, SessionAction::SetLanguage(code) if code == "ja")));
}

#[test]
fn all_dialogs_fit_without_clipping_in_en_zh_ja_across_dpis() {
    let _lock = I18N_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _guard = LanguageGuard;
    i18n::set_locales_dir(Some(locales_dir()));

    let dir = TempDir::new("dpi-layout");
    for code in ["en", "zh", "ja"] {
        i18n::set_language(code).unwrap();
        let mut specs = preview::all_specs(&dir.0);
        specs.push((
            "ShaderParameters",
            preview::shader_parameter_demo(16).spec(),
        ));
        specs.push((
            "DipSwitchesVs",
            yukines_desktop::ui::dip_dialog::DipState::new(0xA5, true).spec(),
        ));
        specs.push((
            "DipSwitchesCart",
            yukines_desktop::ui::dip_dialog::DipState::new(0x00, false).spec(),
        ));
        for (name, spec) in &specs {
            for dpi in [96u32, 144, 192] {
                for tab in validate_spec(spec, dpi) {
                    assert!(
                        tab.ok(),
                        "[{code}] {name} tab '{}' at {dpi} dpi failed layout check: {:?}",
                        tab.tab,
                        tab.problems
                    );
                }
                let footer_problems = validate_footer(spec, dpi);
                assert!(
                    footer_problems.is_empty(),
                    "[{code}] {name} footer at {dpi} dpi failed: {footer_problems:?}"
                );
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn native_menu_bar_rebuilds_in_place_on_language_switch() {
    use yukines_desktop::native_ui::{host::MenuBar, probe};

    let _lock = I18N_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _guard = LanguageGuard;
    i18n::set_locales_dir(Some(locales_dir()));

    i18n::set_language("en").unwrap();
    let mut snapshot = MenuSnapshot::default();
    let mut host = MenuBar::build(&menus::build_menu(&snapshot, false)).expect("build menu");
    let handle = host.handle();
    let before = probe::menu_identity(&host);
    assert_eq!(probe::menu_text(&host, menu_ids::FILE_ROOT, 0).as_deref(), Some("&Open ROM...\tCtrl+O"));

    // Switch to Chinese and rebuild in place: same HMENU handle, shared registry updated.
    i18n::set_language("zh").unwrap();
    snapshot.active_language = "zh".to_string();
    probe::rebuild_detached(&mut host, &menus::build_menu(&snapshot, false))
        .expect("rebuild menu in zh");
    assert_eq!(probe::menu_identity(&host), before);
    assert_eq!(
        probe::menu_text(&host, menu_ids::FILE_ROOT, 0).as_deref(),
        Some("打开 ROM(&O)...\tCtrl+O")
    );
    assert!(handle.owner_of_item(menu_ids::LANGUAGE_ITEM).is_some());

    // Switch to Japanese and rebuild in place.
    i18n::set_language("ja").unwrap();
    snapshot.active_language = "ja".to_string();
    probe::rebuild_detached(&mut host, &menus::build_menu(&snapshot, false))
        .expect("rebuild menu in ja");
    assert_eq!(
        probe::menu_text(&host, menu_ids::FILE_ROOT, 0).as_deref(),
        Some("ROMを開く(&O)...\tCtrl+O")
    );
    assert!(handle.owner_of_item(menu_ids::LANGUAGE_ITEM).is_some());
}
