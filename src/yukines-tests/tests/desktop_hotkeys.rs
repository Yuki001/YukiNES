//! Shortcut capture, old settings and input routing across device changes.
use std::collections::BTreeMap;
use std::path::Path;
use yukines_desktop::config::Config;
use yukines_desktop::input::{claim_gamepads, InputRouter, InputState};
use yukines_desktop::native_ui::sdl_input::{winforms_key, GamepadState};
use yukines_desktop::native_ui::DialogValue;
use yukines_desktop::ui::settings::{ids, SettingsState, SHORTCUT_ACTIONS};

const BACK: u64 = 1 << 4;
const SOUTH: u64 = 1;
const RB: u64 = 1 << 10;
const LT: u64 = 1 << 40;
const RT: u64 = 1 << 41;

fn pad(id: u32, inputs: u64) -> GamepadState {
    let mut state = GamepadState {
        id,
        path: "usb-pad".into(),
        guid: "guid".into(),
        nes_buttons: 0,
        sdl_buttons: inputs as u32,
        binding_inputs: inputs,
        pressed_bindings: inputs,
    };
    state.nes_buttons = yukines_desktop::native_ui::sdl_input::standard_buttons(inputs);
    state
}

fn poll(router: &mut InputRouter, cfg: &Config, inputs: u64) -> (InputState, Vec<&'static str>) {
    router.update(cfg, [Some(&pad(1, inputs)), None, None, None], true)
}

fn config() -> Config {
    let mut cfg = Config::default();
    cfg.set("SdlHotkeyEnable", 4);
    cfg.set(
        "SdlShortcutButtons",
        BTreeMap::from([
            ("SaveState", 10),
            ("LoadState", 0),
            ("RewindHold", 40),
            ("FastForwardHold", 41),
        ]),
    );
    cfg
}

#[test]
fn escape_exits_only_fullscreen_and_does_not_leak_to_the_guest() {
    let cfg = Config::default();
    let esc = winforms_key("Escape").unwrap();
    let mut router = InputRouter::default();
    router.window_key(esc, 0, true, true);
    router.window_key(esc, 0, false, true);
    assert_eq!(poll(&mut router, &cfg, 0).1, ["ExitFullscreen"]);
    assert!(poll(&mut router, &cfg, 0).1.is_empty());

    router.window_key(esc, 0, true, true);
    assert!(router.update(&cfg, [None; 4], false).1.is_empty());
    assert!(poll(&mut router, &cfg, 0).1.is_empty());

    router.set_keyboard_connected(true);
    for (fullscreen, modifiers, exits) in [(false, 0, false), (true, 1, false), (true, 0, true)] {
        router.window_key(esc, modifiers, true, fullscreen);
        let (input, actions) = poll(&mut router, &cfg, 0);
        assert_eq!(input.keyboard.contains(yukines_bridge::Key::Esc), !exits);
        assert_eq!(actions == ["ExitFullscreen"], exits);
        router.window_key(esc, 0, false, fullscreen);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
    }
}

#[test]
fn alt_enter_toggles_once_without_pressing_start() {
    let cfg = Config::default();
    let mut router = InputRouter::default();
    let enter = winforms_key("Enter").unwrap();
    let alt = winforms_key("LMenu").unwrap();
    router.key(alt, 0x0100, true);
    router.key(enter, 0x0100, true);
    let (input, actions) = poll(&mut router, &cfg, 0);
    assert_eq!(actions, ["Fullscreen"]);
    assert_eq!(input.pad[0], 0);
    assert!(poll(&mut router, &cfg, 0).1.is_empty());
    router.key(alt, 0, false);
    assert_eq!(poll(&mut router, &cfg, 0).0.pad[0], 0);
    router.key(enter, 0, false);

    // Both edges of a quick keypad tap may arrive in the same message pump.
    let keypad = winforms_key("Separator").unwrap();
    router.key(keypad, 0x0200, true);
    router.key(keypad, 0x0200, false);
    assert_eq!(poll(&mut router, &cfg, 0).1, ["Fullscreen"]);
    router.key(enter, 0, true);
    let (input, actions) = poll(&mut router, &cfg, 0);
    assert!(actions.is_empty());
    assert_eq!(input.pad[0], 1 << 3);
}

#[test]
fn alt_enter_respects_focus_modifiers_and_keyboard_passthrough() {
    let cfg = Config::default();
    let enter = winforms_key("Enter").unwrap();
    let mut router = InputRouter::default();
    router.key(enter, 0x0100, true);
    assert!(router.update(&cfg, [None; 4], false).1.is_empty());
    assert!(poll(&mut router, &cfg, 0).1.is_empty());
    for modifiers in [0x0101, 0x0140] {
        router.key(enter, modifiers, true);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
        router.key(enter, modifiers, false);
    }
    router.set_keyboard_connected(true);
    router.key(enter, 0x0100, true);
    let (input, actions) = poll(&mut router, &cfg, 0);
    assert!(actions.is_empty());
    assert!(input.keyboard.contains(yukines_bridge::Key::Enter));
}

#[cfg(windows)]
#[test]
fn menu_accelerators_handle_quick_taps_and_respect_input_ownership() {
    for (name, modifiers, action, guest_key) in [
        ("F12", 0, "Settings", yukines_bridge::Key::F12),
        ("O", 0x0040, "Open", yukines_bridge::Key::O),
    ] {
        let cfg = Config::default();
        let key = winforms_key(name).unwrap();
        let mut router = InputRouter::default();
        router.key(key, modifiers, true);
        router.key(key, 0, false);
        assert_eq!(poll(&mut router, &cfg, 0).1, [action]);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());

        router.key(key, modifiers | 1, true);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
        router.clear();
        router.key(key, modifiers, true);
        assert!(router.update(&cfg, [None; 4], false).1.is_empty());
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
        router.clear();
        router.set_keyboard_connected(true);
        router.key(key, modifiers, true);
        let (state, actions) = poll(&mut router, &cfg, 0);
        assert!(actions.is_empty());
        assert!(state.keyboard.contains(guest_key));
    }
}

#[cfg(windows)]
#[test]
fn custom_shortcuts_override_menu_accelerators() {
    let mut cfg = Config::default();
    cfg.set(
        "ShortcutKeys",
        BTreeMap::from([("Pause", "F12"), ("SaveState", "Ctrl+O")]),
    );
    let mut router = InputRouter::default();
    for (name, modifiers, action) in [("F12", 0, "Pause"), ("O", 0x0080, "SaveState")] {
        let key = winforms_key(name).unwrap();
        router.key(key, modifiers, true);
        assert_eq!(poll(&mut router, &cfg, 0).1, [action]);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
        router.key(key, 0, false);
    }
}

#[test]
fn legacy_single_button_is_unchanged_and_keyboard_needs_no_modifier() {
    let mut cfg = Config::default();
    cfg.set(
        "ShortcutJoyButtons",
        BTreeMap::from([("Pause", 10), ("SaveState", 4)]),
    );
    cfg.set("SdlShortcutButtons", BTreeMap::from([("Pause", 0)]));
    let mut router = InputRouter::default();
    assert!(poll(&mut router, &cfg, RB).1.is_empty());
    let (input, edges) = poll(&mut router, &cfg, SOUTH | BACK);
    assert_eq!(input.pad[0], 6);
    assert_eq!(edges, ["Pause", "SaveState"]);
    assert!(poll(&mut router, &cfg, SOUTH | BACK).1.is_empty());
    cfg.set("SdlHotkeyEnable", 5);
    router.key(winforms_key("F8").unwrap(), 0, true);
    assert_eq!(poll(&mut router, &cfg, SOUTH).1, ["LoadState"]);
    cfg.set(
        "SdlShortcutButtons",
        BTreeMap::from([("Pause", -1), ("SaveState", 1000)]),
    );
    assert_eq!(cfg.shortcut_button("Pause"), None);
    assert_eq!(cfg.shortcut_button("SaveState"), None);
}

#[test]
fn chord_edges_holds_release_order_and_focus() {
    let cfg = config();
    let mut router = InputRouter::default();
    assert_eq!(poll(&mut router, &cfg, SOUTH).0.pad[0], 2);
    assert!(poll(&mut router, &cfg, SOUTH).1.is_empty());
    assert_eq!(poll(&mut router, &cfg, BACK).0.pad[0], 0);
    assert_eq!(poll(&mut router, &cfg, BACK | RB).1, ["SaveState"]);
    assert!(poll(&mut router, &cfg, BACK | RB).1.is_empty());
    let (input, edges) = poll(&mut router, &cfg, BACK | SOUTH | LT);
    assert_eq!(edges, ["RewindHold", "LoadState"]);
    assert!(input.rewind && !input.fast);
    assert_eq!(input.pad[0], 0);
    let (released, edges) = poll(&mut router, &cfg, SOUTH | LT);
    assert!(!released.rewind && edges.is_empty());
    assert_eq!(released.pad[0], 0);
    poll(&mut router, &cfg, 0);
    assert_eq!(poll(&mut router, &cfg, SOUTH).0.pad[0], 2);
    assert!(poll(&mut router, &cfg, BACK | RT).0.fast);
    let (inactive, edges) =
        router.update(&cfg, [Some(&pad(1, BACK | RB)), None, None, None], false);
    assert!(!inactive.fast && edges.is_empty());
    assert!(poll(&mut router, &cfg, BACK | RB).1.is_empty());
}

#[test]
fn suppress_only_consumed_inputs_across_snes_remaps_and_hotplug() {
    let mut cfg = config();
    cfg.set("EnableJoystick", true);
    cfg.set(
        "SdlGamepadBindings",
        [BTreeMap::from([("A", 41), ("TurboB", 10)])],
    );
    let mut router = InputRouter::default();
    router.set_peripherals(None, [true, false]);
    let p1 = pad(8, BACK | RB | RT | (1 << 32) | (1 << 9));
    let p2 = pad(9, SOUTH);
    let (input, edges) = router.update(&cfg, [Some(&p1), Some(&p2), None, None], true);
    assert!(input.fast && edges.contains(&"SaveState") && !edges.contains(&"LoadState"));
    assert_eq!(input.pad[..2], [0x10, 2]);
    assert_eq!(input.snes_extra[0], 4);
    assert!(!router.update(&cfg, [None; 4], true).0.fast);
    let restored = [pad(22, BACK | RB | RT)];
    let (assigned, _) = claim_gamepads(&mut cfg, &restored, false);
    let (input, edges) = router.update(&cfg, assigned, true);
    assert!(input.fast && edges.contains(&"SaveState"));
    assert_eq!((input.pad[0], input.snes_extra[0]), (0, 0));
    cfg.set("BlockHotkeyButtons", false);
    let (input, _) = router.update(&cfg, assigned, true);
    assert_eq!((input.pad[0], input.snes_extra[0]), (0x205, 8));
}

#[test]
fn settings_capture_chords_persist_cancel_reset_and_reject_self_chords() {
    let mut state =
        SettingsState::new_with_devices(&Config::default(), false, None, Path::new("."), vec![]);
    let index = SHORTCUT_ACTIONS
        .iter()
        .position(|(a, _)| *a == "RewindHold")
        .unwrap();
    state.apply_value(ids::SHORTCUT_LIST, DialogValue::Index(index));
    state.apply_value(ids::HOTKEY_ENABLE, DialogValue::Int(4));
    state.apply_value(ids::SHORTCUT_JOY, DialogValue::Int(4));
    assert!(state.apply().is_err());
    state.apply_value(ids::SHORTCUT_JOY, DialogValue::Int(40));
    assert!(state.shortcut_items()[index].contains("Back + L2 / LT"));
    state.apply_value(ids::SHORTCUT_LIST, DialogValue::Index(0));
    assert_eq!(state.model.int_at(ids::SHORTCUT_JOY, 0), -1);
    state.apply_value(ids::SHORTCUT_LIST, DialogValue::Index(index));
    assert_eq!(state.model.int_at(ids::SHORTCUT_JOY, 0), 40);
    state.apply().unwrap();
    assert!(state.config.flag("EnableJoystick", false));
    assert_eq!(state.config.shortcut_button("RewindHold"), Some(40));
    assert!(
        poll(&mut InputRouter::default(), &state.config, BACK | LT)
            .0
            .rewind
    );
    state.reset_shortcuts();
    state.cancel();
    assert_eq!(state.model.int_at(ids::HOTKEY_ENABLE, -1), 4);
    assert_eq!(state.model.int_at(ids::SHORTCUT_JOY, -1), 40);
    state.reset_shortcuts();
    state.apply().unwrap();
    assert_eq!(state.config.hotkey_enable(), None);
    assert_eq!(state.config.shortcut_button("RewindHold"), None);
    let mut router = InputRouter::default();
    router.key(winforms_key("Back").unwrap(), 0, true);
    assert!(poll(&mut router, &state.config, 0).0.rewind);
}
