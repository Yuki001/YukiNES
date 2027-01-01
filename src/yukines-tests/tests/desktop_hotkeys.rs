//! Shortcut capture, old settings and input routing across device changes.
use std::collections::BTreeMap;
use std::path::Path;
use yukines_desktop::config::Config;
use yukines_desktop::input::{claim_gamepads, InputRouter, InputState};
use yukines_desktop::native_ui::sdl_input::{winforms_key, GamepadState};
use yukines_desktop::native_ui::DialogValue;
use yukines_desktop::ui::settings::{ids, SettingsState, SHORTCUT_DEFAULTS};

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

#[cfg(windows)]
#[test]
fn capture_button_uses_scan_code_and_extended_bit_for_both_editors() {
    use yukines_desktop::native_ui::probe::capture_key_messages;

    let ctrl = (0x11, 0x1d, false);
    let shift = (0x10, 0x2a, false);
    for (key, expected) in [
        ((0x0d, 0x1c, false), "Enter"),
        ((0x0d, 0x1c, true), "Separator"),
        (shift, "LShiftKey"),
        ((0x10, 0x36, false), "RShiftKey"),
        (ctrl, "LControlKey"),
        ((0x11, 0x1d, true), "RControlKey"),
        ((0x12, 0x38, false), "LMenu"),
        ((0x12, 0x38, true), "RMenu"),
        ((0x31, 0x02, false), "D1"),
        ((0x61, 0x4f, false), "NumPad1"),
        ((0x23, 0x4f, false), "NumPad1"),
        ((0x23, 0x4f, true), "End"),
        ((0x6b, 0x4e, false), "Add"),
        ((0x6f, 0x35, true), "Divide"),
        ((0xbf, 0x35, false), "Oem2"),
        ((0xdc, 0x7d, false), "OemYen"),
        ((0xe2, 0x73, false), "OemRo"),
    ] {
        for shortcut in [false, true] {
            let captured = capture_key_messages(shortcut, &[key]).unwrap();
            assert_eq!(captured, [expected], "{key:?}, shortcut={shortcut}");
            assert!(winforms_key(&captured[0]).is_some());
        }
    }
    for (extended, key) in [(false, "Enter"), (true, "Separator")] {
        let chord = [ctrl, (0x0d, 0x1c, extended)];
        assert_eq!(
            capture_key_messages(true, &chord).unwrap(),
            [format!("Ctrl+{key}")]
        );
        assert_eq!(capture_key_messages(false, &chord).unwrap(), [key]);
    }
    let chord = [shift, (0x41, 0x1e, false)];
    assert_eq!(capture_key_messages(false, &chord).unwrap(), ["A"]);
    assert_eq!(capture_key_messages(true, &chord).unwrap(), ["Shift+A"]);
    assert!(capture_key_messages(true, &[ctrl, (0x1b, 1, false)])
        .unwrap()
        .is_empty());
    assert!(capture_key_messages(false, &[(0xff, 0, false)])
        .unwrap()
        .is_empty());
}

#[test]
fn keycaps_are_distinct_without_changing_the_binding_names() {
    use yukines_desktop::native_ui::sdl_input::shortcut_key_label;
    for (name, label) in [
        ("Enter", "Enter"),
        ("Separator", "NumEnter"),
        ("Ctrl+Enter", "Ctrl+Enter"),
        ("Ctrl+Separator", "Ctrl+NumEnter"),
        ("Control, Shift, Separator", "Ctrl+Shift+NumEnter"),
        ("LShiftKey", "LShift"),
        ("RShiftKey", "RShift"),
        ("LControlKey", "LCtrl"),
        ("RControlKey", "RCtrl"),
        ("LMenu", "LAlt"),
        ("RMenu", "RAlt"),
        ("Oem2", "/"),
        ("Divide", "Num/"),
        ("D1", "1"),
        ("NumPad1", "NumPad1"),
    ] {
        assert_eq!(shortcut_key_label(name), label);
    }
}

#[test]
fn legacy_pad_keys_keep_their_identity_in_the_editor() {
    use yukines_desktop::ui::input_dialog::InputState;

    let mut cfg = Config::default();
    cfg.set("Pad1", BTreeMap::from([("A", 0x6c), ("B", 0xa3)]));
    cfg.set(
        "Pad2",
        BTreeMap::from([("A", "Separator"), ("B", "ControlKey")]),
    );
    let mut editor = InputState::new(&cfg, "sample");
    assert_eq!(editor.conflicts().len(), 1);
    assert!(editor.conflict_summary().contains("NumEnter"));
    editor.apply().unwrap();
    assert_eq!(editor.config.value("Pad1")["A"], "Separator");
    assert_eq!(editor.config.value("Pad1")["B"], "RControlKey");
    assert_eq!(winforms_key("ControlKey"), winforms_key("LControlKey"));
    assert_eq!(winforms_key("Return"), winforms_key("Enter"));
}

#[test]
fn pad_and_shortcut_bindings_remain_distinct_after_restart() {
    use yukines_desktop::config::ConfigStore;
    use yukines_desktop::ui::input_dialog::{self, PAD_BUTTONS};

    let dir = yukines_tests::TempDirGuard::new("physical-keys");
    let mut store = ConfigStore::open(dir.path().into());
    let bindings = [
        ("Enter", 0),
        ("Separator", 0),
        ("LShiftKey", 0x01),
        ("RShiftKey", 0x02),
        ("LControlKey", 0x40),
        ("RControlKey", 0x80),
        ("LMenu", 0x100),
        ("RMenu", 0x200),
    ];
    let mut input = input_dialog::InputState::new(&store.values, "sample");
    for (i, (name, _)) in bindings.iter().enumerate() {
        input.apply_value(
            input_dialog::pad_base(0) + i as u16,
            DialogValue::Text((*name).into()),
        );
    }
    assert!(input.conflicts().is_empty());
    input.apply().unwrap();
    store.values = input.config;
    store.save().unwrap();
    let mut store = ConfigStore::open(dir.path().into());
    let reopened = input_dialog::InputState::new(&store.values, "sample");
    let mut router = InputRouter::default();
    for (i, (name, mods)) in bindings.into_iter().enumerate() {
        assert_eq!(store.values.value("Pad1")[PAD_BUTTONS[i]], name);
        assert_eq!(reopened.pads[0].get(i), name);
        let key = winforms_key(name).unwrap();
        router.key(key, mods, true);
        let (input, actions) = poll(&mut router, &store.values, 0);
        assert_eq!(input.pad, [1 << i, 0, 0, 0], "{name}");
        assert!(actions.is_empty());
        router.key(key, 0, false);
        assert_eq!(poll(&mut router, &store.values, 0).0.pad, [0; 4]);
    }

    let shortcuts = [
        ("Pause", "Enter", 0),
        ("FrameAdvance", "Separator", 0),
        ("SaveState", "Ctrl+Enter", 0x40),
        ("LoadState", "Ctrl+Separator", 0x80),
        ("SoftReset", "LShiftKey", 0x01),
        ("HardReset", "RShiftKey", 0x02),
        ("SlotPrev", "LControlKey", 0x40),
        ("SlotNext", "RControlKey", 0x80),
        ("VsInsertCoin1", "LMenu", 0x100),
        ("VsInsertCoin2", "RMenu", 0x200),
    ];
    let field = |action| {
        let i = SHORTCUT_DEFAULTS
            .iter()
            .position(|&(a, _)| a == action)
            .unwrap();
        ids::SHORTCUT_KEY_BASE + i as u16
    };
    let mut settings =
        SettingsState::new_with_devices(&store.values, false, None, dir.path(), vec![]);
    for (action, name, _) in shortcuts {
        settings.apply_value(field(action), DialogValue::Text(name.into()));
    }
    settings.apply().unwrap();
    store.values = settings.config;
    store.save().unwrap();
    let cfg = ConfigStore::open(dir.path().into()).values;
    let reopened = SettingsState::new_with_devices(&cfg, false, None, dir.path(), vec![]);
    let mut router = InputRouter::default();
    for (action, name, mods) in shortcuts {
        assert_eq!(cfg.value("ShortcutKeys")[action], name);
        assert_eq!(reopened.model.text_at(field(action)), name);
        let key = winforms_key(name.strip_prefix("Ctrl+").unwrap_or(name)).unwrap();
        router.key(key, mods, true);
        let (input, actions) = poll(&mut router, &cfg, 0);
        assert_eq!(actions, [action], "{name}");
        assert_eq!(input.pad, [0; 4]);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
        router.key(key, 0, false);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
    }
}

#[test]
fn enter_chords_do_not_retrigger_their_parts_on_release() {
    let mut cfg = Config::default();
    cfg.set(
        "Pad1",
        BTreeMap::from([("A", "LControlKey"), ("B", "Separator")]),
    );
    cfg.set(
        "ShortcutKeys",
        BTreeMap::from([
            ("Pause", "Enter"),
            ("SlotPrev", "RControlKey"),
            ("SaveState", "Ctrl+Enter"),
            ("LoadState", "Ctrl+Separator"),
        ]),
    );
    for (side, mask) in [("LControlKey", 0x40), ("RControlKey", 0x80)] {
        let ctrl = winforms_key(side).unwrap();
        for (name, action) in [("Enter", "SaveState"), ("Separator", "LoadState")] {
            let enter = winforms_key(name).unwrap();
            for ctrl_first in [false, true] {
                let mut router = InputRouter::default();
                router.key(ctrl, mask, true);
                router.key(enter, mask, true);
                let (input, actions) = poll(&mut router, &cfg, 0);
                assert_eq!(actions, [action]);
                assert_eq!(input.pad, [0; 4]);
                if ctrl_first {
                    router.key(ctrl, 0, false);
                } else {
                    router.key(enter, mask, false);
                }
                let (input, actions) = poll(&mut router, &cfg, 0);
                assert!(actions.is_empty());
                assert_eq!(input.pad, [0; 4]);
                router.key(if ctrl_first { enter } else { ctrl }, 0, false);
                assert!(poll(&mut router, &cfg, 0).1.is_empty());
                router.key(enter, 0, true);
                let (input, actions) = poll(&mut router, &cfg, 0);
                if name == "Enter" {
                    assert_eq!(actions, ["Pause"]);
                } else {
                    assert_eq!(input.pad[0], 2);
                }
            }
        }
    }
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
    let index = SHORTCUT_DEFAULTS
        .iter()
        .position(|(a, _)| *a == "RewindHold")
        .unwrap();
    let joy = ids::SHORTCUT_JOY_BASE + index as u16;
    state.apply_value(ids::HOTKEY_ENABLE, DialogValue::Int(4));
    state.apply_value(joy, DialogValue::Int(4));
    assert!(state.apply().is_err());
    state.apply_value(joy, DialogValue::Int(40));
    assert_eq!(state.model.int_at(ids::SHORTCUT_JOY_BASE, 0), -1);
    assert_eq!(state.model.int_at(joy, 0), 40);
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
    assert_eq!(state.model.int_at(joy, -1), 40);
    state.reset_shortcuts();
    state.apply().unwrap();
    assert_eq!(state.config.hotkey_enable(), None);
    assert_eq!(state.config.shortcut_button("RewindHold"), None);
    let mut router = InputRouter::default();
    router.key(winforms_key("Back").unwrap(), 0, true);
    assert!(poll(&mut router, &state.config, 0).0.rewind);
}

#[test]
fn fast_toggle_is_consumed_once_before_desktop_dispatch() {
    let cfg = Config::default();
    let mut router = InputRouter::default();
    let key = winforms_key("Oemtilde").unwrap();
    for expected in [true, false] {
        router.key(key, 0, true);
        let (input, actions) = poll(&mut router, &cfg, 0);
        assert_eq!(input.fast, expected);
        assert!(!actions.contains(&"FastForwardToggle"));
        assert_eq!(poll(&mut router, &cfg, 0).0.fast, expected);
        router.key(key, 0, false);
        assert_eq!(poll(&mut router, &cfg, 0).0.fast, expected);
    }
}

#[test]
fn captured_oem_keys_control_slow_motion() {
    use yukines_desktop::native_ui::sdl_input::binding_key_name;

    let mut cfg = Config::default();
    cfg.set(
        "ShortcutKeys",
        BTreeMap::from([
            ("SlowMotionHold", binding_key_name(0xbb).unwrap()),
            ("SlowMotionToggle", binding_key_name(0xbd).unwrap()),
        ]),
    );
    let mut router = InputRouter::default();
    for (key, down, slow) in [
        (b'=', true, true),
        (b'=', false, false),
        (b'-', true, true),
        (b'-', false, true),
        (b'-', true, false),
    ] {
        router.key(key.into(), 0, down);
        assert_eq!(poll(&mut router, &cfg, 0).0.slow, slow);
    }
}

#[test]
fn slow_motion_hold_toggle_chords_and_resets() {
    let mut cfg = Config::default();
    cfg.set("SdlHotkeyEnable", 4);
    cfg.set(
        "SdlShortcutButtons",
        BTreeMap::from([("SlowMotionHold", 0), ("SlowMotionToggle", 10)]),
    );
    cfg.set(
        "ShortcutKeys",
        BTreeMap::from([("SlowMotionHold", "G"), ("SlowMotionToggle", "H")]),
    );
    let mut router = InputRouter::default();
    let hold = winforms_key("G").unwrap();
    let toggle = winforms_key("H").unwrap();
    router.key(hold, 0, true);
    assert!(poll(&mut router, &cfg, 0).0.slow);
    router.key(hold, 0, false);
    assert!(!poll(&mut router, &cfg, SOUTH).0.slow);
    let input = poll(&mut router, &cfg, BACK | SOUTH).0;
    assert!(input.slow && input.pad[0] == 0);
    assert!(!poll(&mut router, &cfg, SOUTH).0.slow);
    assert!(!poll(&mut router, &cfg, RB).0.slow);
    for _ in 0..2 {
        let (input, actions) = poll(&mut router, &cfg, BACK | RB);
        assert!(input.slow && actions.is_empty());
    }
    assert!(poll(&mut router, &cfg, 0).0.slow);
    router.key(toggle, 0, true);
    assert!(!poll(&mut router, &cfg, 0).0.slow);
    router.key(toggle, 0, false);
    router.toggle_slow();
    assert!(router.slow_toggle && !router.fast_toggle);
    // Holding FastForward temporarily overrides SlowMotionToggle without clearing it.
    let ff_hold = winforms_key("Tab").unwrap();
    router.key(ff_hold, 0, true);
    let held_fast = poll(&mut router, &cfg, 0).0;
    assert!(held_fast.fast && held_fast.slow);
    router.key(ff_hold, 0, false);
    let resumed_slow = poll(&mut router, &cfg, 0).0;
    assert!(!resumed_slow.fast && resumed_slow.slow);
    // Switching speed toggles is mutually exclusive.
    router.toggle_fast();
    assert!(router.fast_toggle && !router.slow_toggle);
    router.toggle_slow();
    assert!(router.slow_toggle && !router.fast_toggle);
    router.set_keyboard_connected(true);
    assert!(!router.slow_toggle && !router.fast_toggle);
    router.toggle_keyboard_mode();
    router.toggle_fast();
    router.toggle_keyboard_mode();
    assert!(!router.fast_toggle);
    router.key(hold, 0, true);
    assert!(!poll(&mut router, &cfg, 0).0.slow);
    router.toggle_keyboard_mode();
    router.toggle_slow();
    router.toggle_keyboard_mode();
    assert!(!router.slow_toggle);
    router.toggle_slow();
    router.reset_speed_toggles();
    assert!(!poll(&mut router, &cfg, 0).0.slow);
}

#[test]
fn slow_motion_yields_to_fast_disk_and_rewind_then_resumes() {
    use yukines_desktop::emu_thread::session_worker::effective_speed;
    let mut input = InputState::default();
    assert_eq!(effective_speed(&input, false, 2, 125), (None, None, false));
    input.slow = true;
    assert_eq!(
        effective_speed(&input, false, 2, 125),
        (None, Some(125), false)
    );
    assert_eq!(
        effective_speed(&input, true, 2, 125),
        (Some(0), None, false)
    );
    input.fast = true;
    assert_eq!(
        effective_speed(&input, false, 2, 125),
        (Some(2), None, false)
    );
    input.rewind = true;
    assert_eq!(effective_speed(&input, true, 2, 125), (None, None, true));
    input.fast = false;
    input.rewind = false;
    assert_eq!(
        effective_speed(&input, false, 2, 750),
        (None, Some(750), false)
    );
}

#[test]
fn recording_chords_trigger_once_and_never_leak_into_reset_or_microphone() {
    let mut cfg = Config::default();
    cfg.set("EnableMic", true);
    cfg.set("Pad1", BTreeMap::from([("A", "R"), ("B", "M")]));
    for (letter, action, bare) in [
        ("R", "ToggleAviRecording", "SoftReset"),
        ("M", "ToggleMovieRecording", "Microphone"),
    ] {
        let key = winforms_key(letter).unwrap();
        let ctrl = winforms_key("LControlKey").unwrap();
        let mut router = InputRouter::default();
        router.key(ctrl, 0x40, true);
        router.key(key, 0x40, true);
        let (input, actions) = poll(&mut router, &cfg, 0);
        assert_eq!(actions, [action]);
        assert!(!input.mic && input.pad[0] == 0);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
        router.key(ctrl, 0, false);
        let (input, actions) = poll(&mut router, &cfg, 0);
        assert!(actions.is_empty() && !input.mic && input.pad[0] == 0);
        router.key(key, 0, false);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());

        // The modifier can also be released before the next input sample.
        router.key(ctrl, 0x40, true);
        router.key(key, 0x40, true);
        router.key(ctrl, 0, false);
        let (input, actions) = poll(&mut router, &cfg, 0);
        assert_eq!(actions, [action]);
        assert!(!input.mic && input.pad[0] == 0);
        router.key(key, 0, false);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
        // A fully released quick tap must not suppress the next plain press.
        router.key(key, 0x80, true);
        router.key(key, 0, false);
        assert_eq!(poll(&mut router, &cfg, 0).1, [action]);
        router.key(key, 0, true);
        let (input, actions) = poll(&mut router, &cfg, 0);
        assert_eq!(actions, [bare]);
        assert_eq!(input.mic, letter == "M");

        router.clear();
        router.set_keyboard_connected(true);
        router.key(key, 0x80, true);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
    }
}

#[test]
fn recording_defaults_yield_to_existing_shortcuts_until_the_chord_is_free() {
    use yukines_desktop::ui::menus::{self, ids as menu, MenuSnapshot};

    let dir = yukines_tests::TempDirGuard::new("recording-legacy-shortcuts");
    for (action, previous, id) in [
        ("ToggleAviRecording", "SoftReset", menu::RECORD_AVI),
        ("ToggleMovieRecording", "SaveState", menu::MOVIE_RECORD),
    ] {
        let index = SHORTCUT_DEFAULTS
            .iter()
            .position(|(name, _)| *name == action)
            .unwrap();
        let default = SHORTCUT_DEFAULTS[index].1;
        let mut parts = default.rsplit('+');
        let key = winforms_key(parts.next().unwrap()).unwrap();
        let modifiers = parts.fold(0, |mask, part| {
            mask | match part {
                "Ctrl" => 0x40,
                "Shift" => 0x01,
                "Alt" => 0x100,
                _ => panic!("unknown modifier {part}"),
            }
        });
        let legacy = default.replace("Ctrl", "Control").replace('+', ", ");
        let mut cfg = Config::default();
        cfg.set("ShortcutKeys", BTreeMap::from([(previous, legacy)]));
        cfg.set("SdlShortcutButtons", BTreeMap::from([(action, 14)]));
        let mut snapshot = MenuSnapshot {
            has_media: true,
            ..Default::default()
        };
        snapshot.set_recording_shortcuts(&cfg);
        assert!(!menus::menu_item_state(&snapshot)[&id].0.contains('\t'));
        let settings = SettingsState::new_with_devices(&cfg, false, None, dir.path(), vec![]);
        let row = ids::SHORTCUT_KEY_BASE + index as u16;
        assert_eq!(settings.model.text_at(row), "None");

        let mut router = InputRouter::default();
        router.key(key, modifiers, true);
        assert_eq!(poll(&mut router, &cfg, 0).1, [previous]);
        router.key(key, 0, false);
        assert_eq!(poll(&mut router, &cfg, 1 << 14).1, [action]);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());

        // The same router must notice a live edit, including the reverse change.
        cfg.set("ShortcutKeys", BTreeMap::from([(previous, "None")]));
        snapshot.set_recording_shortcuts(&cfg);
        assert!(menus::menu_item_state(&snapshot)[&id].0.contains('\t'));
        router.key(key, modifiers, true);
        assert_eq!(poll(&mut router, &cfg, 0).1, [action]);
        router.key(key, 0, false);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
        cfg.set("ShortcutKeys", BTreeMap::from([(previous, default)]));
        router.key(key, modifiers, true);
        assert_eq!(poll(&mut router, &cfg, 0).1, [previous]);
    }
}

#[test]
fn recording_shortcuts_follow_keyboard_and_gamepad_edits_in_both_menu_states() {
    use yukines_desktop::ui::menus::{self, ids as menu, MenuSnapshot};

    let dir = yukines_tests::TempDirGuard::new("recording-shortcuts");
    let mut state =
        SettingsState::new_with_devices(&Config::default(), false, None, dir.path(), vec![]);
    let index = |action| {
        SHORTCUT_DEFAULTS
            .iter()
            .position(|(name, _)| *name == action)
            .unwrap() as u16
    };
    let avi = index("ToggleAviRecording");
    let movie = index("ToggleMovieRecording");
    state.apply_value(
        ids::SHORTCUT_KEY_BASE + avi,
        DialogValue::Text("Alt+D3".into()),
    );
    state.clear_shortcut(ids::SHORTCUT_CLEAR_BASE + movie);
    state.apply_value(ids::SHORTCUT_JOY_BASE + movie, DialogValue::Int(14));
    state.apply().unwrap();

    let mut router = InputRouter::default();
    let key = winforms_key("D3").unwrap();
    router.key(key, 0x0100, true);
    assert_eq!(
        poll(&mut router, &state.config, 0).1,
        ["ToggleAviRecording"]
    );
    router.key(key, 0, false);
    for letter in ["M", "R"] {
        let key = winforms_key(letter).unwrap();
        router.key(key, 0x40, true);
        assert!(poll(&mut router, &state.config, 0).1.is_empty());
        router.key(key, 0, false);
    }
    assert_eq!(
        poll(&mut router, &state.config, 1 << 14).1,
        ["ToggleMovieRecording"]
    );
    assert!(poll(&mut router, &state.config, 1 << 14).1.is_empty());

    for active in [false, true] {
        let mut snapshot = MenuSnapshot {
            has_media: true,
            recording_avi: active,
            movie_active: active,
            ..Default::default()
        };
        snapshot.set_recording_shortcuts(&state.config);
        let items = menus::menu_item_state(&snapshot);
        assert!(items[&menu::RECORD_AVI].0.ends_with("\tAlt+3"));
        for id in [menu::MOVIE_RECORD, menu::MOVIE_STOP] {
            assert!(!items[&id].0.contains('\t'));
        }
    }
    state.reset_shortcuts();
    state.apply().unwrap();
    let mut snapshot = MenuSnapshot {
        has_media: true,
        recording_avi: true,
        movie_active: true,
        ..Default::default()
    };
    snapshot.set_recording_shortcuts(&state.config);
    let items = menus::menu_item_state(&snapshot);
    assert!(items[&menu::RECORD_AVI].0.ends_with("\tCtrl+R"));
    assert!(items[&menu::MOVIE_STOP].0.ends_with("\tCtrl+M"));
    assert!(!items[&menu::MOVIE_RECORD].0.contains('\t'));
    assert_eq!(state.config.shortcut_button("ToggleMovieRecording"), None);
}

#[test]
fn idle_poll_preserves_gamepad_identity_and_quick_scale_conflicts() {
    let mut cfg = Config::default();
    let mut router = InputRouter::default();
    let mut pads = [pad(17, 0)];
    cfg.set("EnableJoystick", true);
    assert!(claim_gamepads(&mut cfg, &pads, false).1);
    let saved = cfg.value("SdlGamepads").clone();
    for active in [true, false] {
        cfg.set("EnableJoystick", active);
        for list in [&pads[..], &[]] {
            let (assigned, changed) = claim_gamepads(&mut cfg, list, false);
            assert!(!changed);
            assert_eq!(assigned[0].is_some(), active && !list.is_empty());
            assert_eq!(cfg.value("SdlGamepads"), &saved);
        }
    }
    cfg.set("EnableJoystick", true);
    pads[0].id = 18;
    assert!(claim_gamepads(&mut cfg, &pads, false).1);
    assert!(!claim_gamepads(&mut cfg, &pads, false).1);

    // Both events arrive in one pump. A scale key assigned to a game
    // control must still suppress the scale accelerator after release.
    let digit = winforms_key("D2").unwrap();
    cfg.set("Pad1", BTreeMap::from([("A", "D2")]));
    for key in [digit, winforms_key("D3").unwrap()] {
        router.key(key, 0, true);
        router.key(key, 0, false);
        let (state, actions) = router.update(&cfg, [None; 4], true);
        assert_eq!(state.pad[0], 0);
        if key == digit {
            assert!(actions.is_empty());
        } else {
            assert_eq!(actions, ["Scale3"]);
        }
    }
}

#[test]
fn window_scale_uses_unclaimed_number_row_keys_only() {
    let mut cfg = Config::default();
    let mut router = InputRouter::default();
    for digit in 1..=6 {
        let key = winforms_key(&format!("D{digit}")).unwrap();
        router.key(key, 0, true);
        assert_eq!(poll(&mut router, &cfg, 0).1, [format!("Scale{digit}")]);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
        router.key(key, 0, false);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
    }
    let key = winforms_key("D2").unwrap();
    router.window_key(key, 0, true, true);
    router.window_key(key, 0, false, true);
    assert!(poll(&mut router, &cfg, 0).1.is_empty());
    cfg.set("ShortcutKeys", BTreeMap::from([("Pause", "D2")]));
    router.key(key, 0, true);
    assert_eq!(poll(&mut router, &cfg, 0).1, ["Pause"]);
    router.key(key, 0, false);
    router.set_keyboard_connected(true);
    router.key(winforms_key("D5").unwrap(), 0, true);
    assert!(poll(&mut router, &cfg, 0).1.is_empty());
}

#[test]
fn quick_timer_taps_take_priority_over_scale_and_survive_key_up() {
    let mut cfg = Config::default();
    cfg.set("RtaTimerEnabled", true);
    let mut router = InputRouter::default();
    for (key, action) in [("D1", "TimerStartOrSplit"), ("D9", "TimerCycleMode")] {
        let key = winforms_key(key).unwrap();
        for fullscreen in [false, true] {
            router.window_key(key, 0, true, fullscreen);
            router.window_key(key, 0, false, fullscreen);
            assert_eq!(poll(&mut router, &cfg, 0).1, [action]);
            assert!(poll(&mut router, &cfg, 0).1.is_empty());
        }
    }
}

#[test]
fn timer_shortcuts_only_claim_game_controls_while_enabled() {
    let mut cfg = Config::default();
    cfg.set("Pad1", BTreeMap::from([("A", "D1")]));
    cfg.set("SdlHotkeyEnable", 4);
    cfg.set("SdlShortcutButtons", BTreeMap::from([("TimerFinish", 0)]));
    let mut router = InputRouter::default();
    let key = winforms_key("D1").unwrap();

    for enabled in [false, true, false] {
        cfg.set("RtaTimerEnabled", enabled);
        router.key(key, 0, true);
        let (input, actions) = poll(&mut router, &cfg, BACK | SOUTH);
        if enabled {
            assert_eq!(actions, ["TimerStartOrSplit", "TimerFinish"]);
            assert_eq!(input.pad[0], 0);
        } else {
            assert!(actions.is_empty());
            assert_eq!(input.pad[0], 3, "D1 and South should reach the game as A+B");
        }
        router.key(key, 0, false);
        poll(&mut router, &cfg, 0);
    }
}

#[test]
fn slot_shortcuts_default_to_number_row_chords_and_route_each_slot() {
    use yukines_desktop::input::slot_shortcut_target;

    assert_eq!(
        SHORTCUT_DEFAULTS.len(),
        yukines_desktop::ui::settings::GENERAL_SHORTCUT_COUNT + 2 * yukines_desktop::ui::settings::SLOT_COUNT
    );
    let cfg = Config::default();
    for slot in 1..=10u8 {
        let digit = if slot == 10 {
            '0'
        } else {
            char::from(b'0' + slot)
        };
        let save_action = format!("SaveStateSlot{slot}");
        let load_action = format!("LoadStateSlot{slot}");
        let save = SHORTCUT_DEFAULTS
            .iter()
            .find(|(action, _)| *action == save_action.as_str())
            .copied()
            .unwrap();
        let load = SHORTCUT_DEFAULTS
            .iter()
            .find(|(action, _)| *action == load_action.as_str())
            .copied()
            .unwrap();
        assert_eq!(save.1, format!("Shift+D{digit}"));
        assert_eq!(load.1, format!("Ctrl+D{digit}"));
        assert_eq!(slot_shortcut_target(&save_action), Some((slot - 1, true)));
        assert_eq!(slot_shortcut_target(&load_action), Some((slot - 1, false)));

        let key = winforms_key(&format!("D{digit}")).unwrap();
        for (modifiers, action) in [
            (0x0001, save_action.as_str()),
            (0x0040, load_action.as_str()),
        ] {
            let mut router = InputRouter::default();
            router.key(key, modifiers, true);
            let actions = poll(&mut router, &cfg, 0).1;
            assert_eq!(actions.len(), 1, "{action}");
            assert_eq!(actions[0], action);
            assert!(poll(&mut router, &cfg, 0).1.is_empty());
            router.key(key, 0, false);
            assert!(poll(&mut router, &cfg, 0).1.is_empty());

            // The bare digit is not itself a save/load shortcut.
            router.key(key, 0, true);
            let actions = poll(&mut router, &cfg, 0).1;
            assert!(
                actions
                    .iter()
                    .all(|action| !action.ends_with(&format!("Slot{slot}"))),
                "bare digit triggered {actions:?}"
            );
            router.key(key, 0, false);
            assert!(poll(&mut router, &cfg, 0).1.is_empty());
        }
    }
    assert_eq!(slot_shortcut_target("SaveStateSlot0"), None);
    assert_eq!(slot_shortcut_target("LoadStateSlot11"), None);
    assert_eq!(slot_shortcut_target("SaveState"), None);
}

#[test]
fn slot_shortcuts_bind_gamepads_edit_chords_and_reset() {
    let dir = yukines_tests::TempDirGuard::new("slot-shortcut-gamepad");
    let mut state =
        SettingsState::new_with_devices(&Config::default(), false, None, dir.path(), vec![]);
    let index = SHORTCUT_DEFAULTS
        .iter()
        .position(|(action, _)| *action == "SaveStateSlot5")
        .unwrap();
    let key = ids::SHORTCUT_KEY_BASE + index as u16;
    let joy = ids::SHORTCUT_JOY_BASE + index as u16;
    assert_eq!(state.model.text_at(key), "Shift+D5");
    state.apply_value(key, DialogValue::Text("Ctrl+Alt+R".into()));
    state.apply_value(joy, DialogValue::Int(14));
    state.apply().expect("apply slot shortcut");
    assert_eq!(
        state.config.value("ShortcutKeys")["SaveStateSlot5"],
        "Ctrl+Alt+R"
    );
    assert_eq!(state.config.shortcut_button("SaveStateSlot5"), Some(14));

    let mut router = InputRouter::default();
    let r = winforms_key("R").unwrap();
    router.key(r, 0x0140, true);
    assert_eq!(poll(&mut router, &state.config, 0).1, ["SaveStateSlot5"]);
    router.key(r, 0, false);
    assert!(poll(&mut router, &state.config, 0).1.is_empty());

    let mut cfg = Config::default();
    cfg.set(
        "SdlShortcutButtons",
        BTreeMap::from([("SaveStateSlot4", 12), ("LoadStateSlot10", 13)]),
    );
    let mut router = InputRouter::default();
    assert_eq!(poll(&mut router, &cfg, 1 << 12).1, ["SaveStateSlot4"]);
    assert!(poll(&mut router, &cfg, 1 << 12).1.is_empty());
    assert_eq!(poll(&mut router, &cfg, 1 << 13).1, ["LoadStateSlot10"]);

    state.reset_shortcuts();
    state.apply().expect("reset shortcuts");
    assert_eq!(
        state.config.value("ShortcutKeys")["SaveStateSlot5"],
        "Shift+D5"
    );
    assert_eq!(state.config.shortcut_button("SaveStateSlot5"), None);
}

#[test]
fn slow_motion_menu_reflects_latch_and_media_availability() {
    use yukines_desktop::ui::menus::{self, MenuSnapshot};
    for (has_media, slow) in [(false, false), (true, false), (true, true)] {
        let snapshot = MenuSnapshot {
            has_media,
            slow,
            ..Default::default()
        };
        let states = menus::menu_item_state(&snapshot);
        let (_, checked, enabled) = &states[&menus::ids::SLOW_MOTION];
        assert_eq!((*checked, *enabled), (Some(slow), has_media));
    }
}

#[test]
fn movie_mode_and_stop_shortcuts_default_to_q_and_f7() {
    for (action, default) in [("ToggleMovieReadOnly", "Q"), ("StopMovie", "F7")] {
        let found = SHORTCUT_DEFAULTS
            .iter()
            .find(|(name, _)| *name == action)
            .copied()
            .expect("movie shortcut default");
        assert_eq!(found.1, default);

        let cfg = Config::default();
        let key = winforms_key(default).expect("valid default key");
        let mut router = InputRouter::default();
        router.key(key, 0, true);
        assert_eq!(poll(&mut router, &cfg, 0).1, [action]);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
        router.key(key, 0, false);
        assert!(poll(&mut router, &cfg, 0).1.is_empty());
    }
}

#[test]
fn input_hud_player_count_defaults_to_one_and_persists_1_to_4() {
    let dir = yukines_tests::TempDirGuard::new("input-hud-players");
    let mut state = SettingsState::new_with_devices(
        &Config::default(),
        false,
        None,
        dir.path(),
        vec![],
    );
    assert_eq!(state.model.index_at(ids::INPUT_HUD_PLAYERS, 0), 0);
    for (index, expected) in [(1usize, 2), (2, 3), (3, 4), (0, 1)] {
        state.apply_value(ids::INPUT_HUD_PLAYERS, DialogValue::Index(index));
        state.apply().expect("apply input HUD players");
        assert_eq!(state.config.int("InputHudPlayers", 1), expected);
        let reopened = SettingsState::new_with_devices(
            &state.config,
            false,
            None,
            dir.path(),
            vec![],
        );
        assert_eq!(
            reopened.model.index_at(ids::INPUT_HUD_PLAYERS, 0),
            index
        );
    }
    // Invalid stored values clamp into the supported 1..=4 range.
    let mut clamped = Config::default();
    clamped.set("InputHudPlayers", 99);
    let state = SettingsState::new_with_devices(&clamped, false, None, dir.path(), vec![]);
    assert_eq!(state.model.index_at(ids::INPUT_HUD_PLAYERS, 0), 3);
}
