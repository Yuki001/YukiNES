use crate::config::{Config, GamepadIdentity};
use crate::ui::input_dialog::PAD_BUTTONS;
use crate::ui::menus::WINDOW_SCALE_ACTIONS;
use crate::ui::settings::SHORTCUT_DEFAULTS;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use yukines_bridge::{ExpansionDevice, FrameInput, Key, KeyboardState};
use yukines_native_ui::sdl_input::{binding_key, key_modifier_group, menu_shortcut, GamepadState};

const DEFAULT_PADS: [[&str; 10]; 2] = [
    [
        "X", "Z", "Space", "Enter", "Up", "Down", "Left", "Right", "C", "V",
    ],
    [
        "NumPad0", "NumPad1", "NumPad2", "NumPad3", "NumPad8", "NumPad5", "NumPad4", "NumPad6",
        "NumPad7", "NumPad9",
    ],
];

const SNES_EXTRA_KEYS: [[Key; 4]; 2] = [
    [Key::A, Key::S, Key::D, Key::F],
    [
        Key::NumpadDot,
        Key::NumpadPlus,
        Key::NumpadMinus,
        Key::NumpadMultiply,
    ],
];

#[derive(Clone, Copy, Default)]
pub struct InputState {
    pub pad: [u16; 4],
    pub snes_extra: [u8; 2],
    pub pointer: Option<(u16, u16)>,
    pub click: bool,
    pub keyboard: KeyboardState,
    pub mouse_dx: i32,
    pub mouse_dy: i32,
    pub mouse_left: bool,
    pub mouse_right: bool,
    pub mic: bool,
    pub background: bool,
    pub fast: bool,
    pub slow: bool,
    pub rewind: bool,
    pub turbo_period: u64,
    pub allow_opposite: bool,
}

impl InputState {
    pub fn frame(self, seq: u64) -> FrameInput {
        let turbo_on = seq / self.turbo_period.max(1) % 2 == 0;
        let pad = self.pad.map(|buttons| {
            let mut output = buttons as u8;
            if turbo_on {
                output |= (buttons >> 8) as u8 & 3;
            }
            if !self.allow_opposite {
                for mask in [0x30, 0xc0] {
                    if output & mask == mask {
                        output &= !mask;
                    }
                }
            }
            output
        });
        let (x, y) = self
            .pointer
            .map(|(x, y)| (i32::from(x), i32::from(y)))
            .unwrap_or((-1, -1));
        FrameInput {
            pad,
            snes_extra: self.snes_extra,
            pointer_x: x,
            pointer_y: y,
            pointer_trigger: self.click,
            mic_active: self.mic,
            keyboard: self.keyboard,
            mouse_dx: self.mouse_dx,
            mouse_dy: self.mouse_dy,
            mouse_left: self.mouse_left,
            mouse_right: self.mouse_right,
            ..FrameInput::default()
        }
    }
}

// Configuration can change while a game is running. Resolve keyboard chords
// and conflicts only when that section changes, outside the per-key loop.
struct KeyboardShortcuts {
    source: serde_json::Value,
    bindings: [(&'static str, Option<u32>, u8); SHORTCUT_DEFAULTS.len()],
}

impl KeyboardShortcuts {
    fn new(cfg: &Config) -> Self {
        Self {
            source: cfg.value("ShortcutKeys").clone(),
            bindings: SHORTCUT_DEFAULTS.map(|(action, default)| {
                let value = shortcut_binding(cfg, action, default);
                let (key, modifiers) = parse_shortcut(value).unwrap_or_default();
                (action, key, modifiers)
            }),
        }
    }
}

#[derive(Default)]
pub struct InputRouter {
    keyboard_shortcuts: Option<KeyboardShortcuts>,
    keys: HashSet<u32>,
    chord_keys: HashSet<u32>,
    pending_chords: Vec<(u32, u8)>,
    modifiers: u16,
    pending_fullscreen: Option<&'static str>,
    pending_menu: Option<(u32, u8, &'static str)>,
    pub pointer: Option<(u16, u16)>,
    pub click: bool,
    keyboard_connected: bool,
    keyboard_mode: bool,
    expansion_device: Option<ExpansionDevice>,
    snes_ports: [bool; 2],
    pub mouse_buttons: (bool, bool),
    mouse_motion: (i32, i32),
    previous_shortcuts: HashSet<&'static str>,
    shortcut_pad: Option<u32>,
    blocked_buttons: u64,
    pub fast_toggle: bool,
    pub slow_toggle: bool,
}

impl InputRouter {
    pub fn toggle_fast(&mut self) {
        self.fast_toggle = !self.fast_toggle;
        if self.fast_toggle {
            self.slow_toggle = false;
        }
    }

    pub fn toggle_slow(&mut self) {
        self.slow_toggle = !self.slow_toggle;
        if self.slow_toggle {
            self.fast_toggle = false;
        }
    }

    pub fn reset_speed_toggles(&mut self) {
        self.fast_toggle = false;
        self.slow_toggle = false;
    }

    pub fn key(&mut self, key: u32, modifiers: u16, down: bool) {
        self.window_key(key, modifiers, down, false);
    }

    pub fn window_key(&mut self, key: u32, modifiers: u16, down: bool, fullscreen: bool) {
        self.modifiers = modifiers;
        if binding_key("Scroll") == Some(key) {
            if down {
                self.toggle_keyboard_mode();
            }
            return;
        }
        // Reserve plain Escape while fullscreen, even with an emulated keyboard attached.
        if down
            && fullscreen
            && modifier_groups(modifiers) == 0
            && binding_key("Escape") == Some(key)
        {
            self.pending_fullscreen = Some("ExitFullscreen");
            return;
        }
        // Capture the chord before its modifiers can be released in the same pump.
        if down && !self.keyboard_passthrough() {
            let groups = modifier_groups(modifiers);
            if groups == 4
                && matches!(
                    keyboard_mapping().get(&key),
                    Some(Key::Enter | Key::NumpadEnter)
                )
            {
                // Keep Enter out of the held keys so it cannot also trigger Start.
                self.pending_fullscreen = Some("Fullscreen");
                return;
            }
            let menu = menu_shortcut(key, groups).or_else(|| {
                if groups != 0 || fullscreen || self.keys.contains(&key) {
                    return None;
                }
                let index = key.checked_sub(u32::from(b'1'))?;
                WINDOW_SCALE_ACTIONS.get(index as usize).copied()
            });
            if let Some(action) = menu {
                self.pending_menu = Some((key, groups, action));
            }
            if key_modifier_group(key) == 0 && !self.keys.contains(&key) {
                self.pending_chords.push((key, groups));
            }
        }
        if down {
            self.keys.insert(key);
        } else {
            self.keys.remove(&key);
            self.chord_keys.remove(&key);
        }
    }

    pub fn set_keyboard_connected(&mut self, connected: bool) {
        if connected && !self.keyboard_connected {
            self.keyboard_mode = true;
            self.reset_speed_toggles();
        }
        self.keyboard_connected = connected;
    }

    pub fn set_peripherals(&mut self, expansion: Option<ExpansionDevice>, snes_ports: [bool; 2]) {
        self.expansion_device = expansion;
        self.snes_ports = snes_ports;
    }

    pub fn keyboard_mode(&self) -> bool {
        self.keyboard_mode
    }

    pub fn keyboard_passthrough(&self) -> bool {
        self.keyboard_connected && self.keyboard_mode
    }

    pub fn toggle_keyboard_mode(&mut self) {
        self.keyboard_mode = !self.keyboard_mode;
        self.clear_keys();
        if self.keyboard_passthrough() {
            self.reset_speed_toggles();
        }
    }

    pub fn move_mouse(&mut self, dx: i32, dy: i32) {
        self.mouse_motion.0 = self.mouse_motion.0.saturating_add(dx);
        self.mouse_motion.1 = self.mouse_motion.1.saturating_add(dy);
    }

    fn clear_keys(&mut self) {
        self.keys.clear();
        self.chord_keys.clear();
        self.pending_chords.clear();
        self.modifiers = 0;
        self.pending_fullscreen = None;
        self.pending_menu = None;
    }

    pub fn clear(&mut self) {
        self.clear_keys();
        self.pointer = None;
        self.click = false;
        self.mouse_buttons = (false, false);
        self.mouse_motion = (0, 0);
    }

    pub fn update(
        &mut self,
        cfg: &Config,
        pads: [Option<&GamepadState>; 4],
        focused: bool,
    ) -> (InputState, Vec<&'static str>) {
        self.update_with_ports(cfg, cfg, pads, focused)
    }

    pub fn update_with_ports(
        &mut self,
        cfg: &Config,
        ports: &Config,
        pads: [Option<&GamepadState>; 4],
        focused: bool,
    ) -> (InputState, Vec<&'static str>) {
        let mut actions = Vec::new();
        let mut active = HashSet::new();
        let mut consumed = HashSet::new();
        let passthrough = self.keyboard_passthrough();
        let mut chord_modifiers = 0;
        if let Some(action) = self.pending_fullscreen.take() {
            if focused && (!passthrough || action == "ExitFullscreen") {
                actions.push(action);
                if action == "Fullscreen" {
                    chord_modifiers = 4;
                }
            }
        }
        let peripheral_keys = self
            .expansion_device
            .map_or(&[][..], ExpansionDevice::controller_keys);
        let vb_keys = [
            (ports.value("Port1Device").as_str() == Some("VirtualBoyController"))
                .then_some([Key::Q, Key::W]),
            (ports.value("Port2Device").as_str() == Some("VirtualBoyController"))
                .then_some([Key::I, Key::O]),
        ];
        let snes_keys = |key| {
            vb_keys.iter().flatten().any(|keys| keys.contains(&key))
                || SNES_EXTRA_KEYS
                    .iter()
                    .zip(self.snes_ports)
                    .any(|(keys, attached)| attached && keys.contains(&key))
        };
        let is_peripheral_key = |key| peripheral_keys.contains(&key) || snes_keys(key);
        let mut keyboard = KeyboardState::default();
        if focused {
            for &host in &self.keys {
                if let Some(&key) = keyboard_mapping().get(&host) {
                    if passthrough || is_peripheral_key(key) {
                        keyboard.set(key, true);
                        consumed.insert(host);
                    }
                }
            }
        }
        // A chord must come from one device. Keep its inputs suppressed until
        // individually released, even if the modifier is released first.
        let pad_id = pads[0].map(|pad| pad.id);
        if self.shortcut_pad != pad_id {
            self.shortcut_pad = pad_id;
            self.blocked_buttons = 0;
        }
        let held = pads[0].map_or(0, GamepadState::held);
        let enable = cfg.hotkey_enable().map_or(0, |bit| 1u64 << bit);
        let enabled = enable == 0 || held & enable != 0;
        let suppress = enable != 0 && cfg.flag("BlockHotkeyButtons", true);
        self.blocked_buttons = if suppress {
            (self.blocked_buttons | enable) & held
        } else {
            0
        };
        let mut menu = self.pending_menu.take().filter(|(key, _, _)| {
            focused
                && !passthrough
                && !keyboard_mapping()
                    .get(key)
                    .is_some_and(|&k| is_peripheral_key(k))
        });
        // Resolve chords before standalone keys, independent of the settings row
        // order. Neither half may become a plain binding until it is released.
        let groups = modifier_groups(self.modifiers);
        let keyboard_shortcuts = self
            .keyboard_shortcuts
            .get_or_insert_with(|| KeyboardShortcuts::new(cfg));
        if &keyboard_shortcuts.source != cfg.value("ShortcutKeys") {
            *keyboard_shortcuts = KeyboardShortcuts::new(cfg);
        }
        let timer_enabled = cfg.flag("RtaTimerEnabled", false);
        let shortcuts = keyboard_shortcuts.bindings.map(|(action, key, modifiers)| {
            // Leave both keyboard and gamepad bindings available to the game
            // when the timer is disabled, including any custom timer chords.
            let timer_action = action.starts_with("Timer");
            if !timer_enabled && timer_action {
                return None;
            }
            // An explicit binding takes priority over a menu accelerator.
            if menu.is_some_and(|(k, m, _)| key == Some(k) && modifiers == m) {
                menu = None;
            }
            let held_key = key.filter(|&key| {
                // Ctrl can be released in the same pump as the key-down.
                // A quick Ctrl+R must never become a bare reset or Ctrl+M a mic press.
                // Timer commands also need bare taps that ended before this poll.
                let pressed = self.pending_chords.iter().find(|&&(k, mask)| {
                    k == key && (mask != 0 || timer_action)
                });
                let matched = match pressed {
                    Some((_, pressed)) => modifiers == *pressed,
                    None => {
                        self.keys.contains(&key) && modifiers == groups & !key_modifier_group(key)
                    }
                };
                !passthrough
                    && matched
                    && !keyboard_mapping()
                        .get(&key)
                        .is_some_and(|&key| is_peripheral_key(key))
            });
            if modifiers != 0 && held_key.is_some() {
                chord_modifiers |= modifiers;
                self.chord_keys
                    .extend(held_key.filter(|k| self.keys.contains(k)));
            }
            Some((action, held_key, modifiers))
        });
        self.pending_chords.clear();
        if let Some((_, modifiers, _)) = menu {
            chord_modifiers |= modifiers;
        }
        if chord_modifiers != 0 {
            self.chord_keys.extend(
                self.keys
                    .iter()
                    .copied()
                    .filter(|&key| key_modifier_group(key) & chord_modifiers != 0),
            );
        }
        consumed.extend(&self.chord_keys);
        for (action, key, modifiers) in shortcuts.into_iter().flatten() {
            let button = if enabled && held & !enable != 0 {
                cfg.shortcut_button(action).map_or(0, |bit| 1u64 << bit)
            } else {
                0
            };
            let from_gamepad = button != enable && held & button != 0;
            if from_gamepad && suppress {
                self.blocked_buttons |= button;
            }
            let from_keyboard =
                key.is_some_and(|key| modifiers != 0 || !self.chord_keys.contains(&key));
            if from_keyboard {
                consumed.extend(key);
            }
            if from_keyboard || from_gamepad {
                active.insert(action);
                if focused && !self.previous_shortcuts.contains(action) {
                    actions.push(action);
                }
            }
        }
        // The number row is a fallback. Explicit shortcuts (including the timer) have
        // already claimed their keys, and a game control binding also takes priority.
        let mut scale = menu.take_if(|(_, _, action)| WINDOW_SCALE_ACTIONS.contains(action));
        if let Some((key, _, action)) = menu {
            consumed.insert(key);
            actions.push(action);
        }
        self.previous_shortcuts = active;
        // Consume toggles here so the desktop cannot dispatch the edge twice.
        actions.retain(|action| {
            match *action {
                "FastForwardToggle" => self.toggle_fast(),
                "SlowMotionToggle" => self.toggle_slow(),
                _ => return true,
            }
            false
        });
        let mut state = InputState {
            turbo_period: cfg.int("TurboPeriodFrames", 4).clamp(1, 120) as u64,
            allow_opposite: cfg.flag("AllowOppositeDirections", false),
            ..InputState::default()
        };
        let (dx, dy) = std::mem::take(&mut self.mouse_motion);
        if !focused {
            return (state, actions);
        }
        state.mouse_dx = dx;
        state.mouse_dy = dy;
        (state.mouse_left, state.mouse_right) = self.mouse_buttons;
        state.keyboard = keyboard;
        state.pointer = self.pointer;
        state.click = self.click;
        state.mic = cfg.flag("EnableMic", false) && self.previous_shortcuts.contains("Microphone");
        state.fast = self.fast_toggle || self.previous_shortcuts.contains("FastForwardHold");
        state.slow = self.slow_toggle || self.previous_shortcuts.contains("SlowMotionHold");
        state.rewind = self.previous_shortcuts.contains("RewindHold");

        for (i, name) in ["Pad1", "Pad2", "FourScorePad3", "FourScorePad4"]
            .into_iter()
            .enumerate()
        {
            let snes = self.snes_ports.get(i).copied().unwrap_or(false);
            if let Some(pad) = pads[i] {
                let blocked = if i == 0 { self.blocked_buttons } else { 0 };
                state.pad[i] = pad.nes_buttons_without(blocked);
                if snes {
                    let buttons = pad.snes_action_buttons(blocked);
                    state.pad[i] = (state.pad[i] & !3) | u16::from(buttons & 3);
                    state.snes_extra[i] = buttons >> 2;
                }
                let bindings = &cfg.value("SdlGamepadBindings")[i];
                for (bit, button) in PAD_BUTTONS.into_iter().enumerate() {
                    let binding = &bindings[button];
                    if let Some(sdl) = binding.as_i64() {
                        state.pad[i] &= !(1 << bit);
                        if (0..64).contains(&sdl) && pad.held() & !blocked & (1 << sdl) != 0 {
                            state.pad[i] |= 1 << bit;
                        }
                    }
                }
            }
            if snes && !passthrough {
                for (bit, key) in SNES_EXTRA_KEYS[i]
                    .into_iter()
                    .chain(vb_keys[i].into_iter().flatten())
                    .enumerate()
                {
                    state.snes_extra[i] |= u8::from(keyboard.contains(key)) << bit;
                }
            }
            // A quick scale accelerator can outlive its key-up. Still check
            // its conflicts, even when there are no held keyboard keys.
            if passthrough || (self.keys.is_empty() && scale.is_none()) {
                continue;
            }
            let bindings = cfg.value(name);
            for (bit, button) in PAD_BUTTONS.into_iter().enumerate() {
                let key = if bindings.is_object() {
                    key_value(&bindings[button])
                } else {
                    DEFAULT_PADS.get(i).and_then(|pad| binding_key(pad[bit]))
                };
                if let Some(key) = key {
                    if scale.is_some_and(|(digit, _, _)| digit == key) {
                        scale = None;
                    }
                    if self.keys.contains(&key) && consumed.insert(key) {
                        state.pad[i] |= 1 << bit;
                    }
                }
            }
        }
        if let Some((_, _, action)) = scale {
            actions.push(action);
        }
        (state, actions)
    }
}

/// Maps a per-slot shortcut action to its zero-based save slot and save/load direction.
pub fn slot_shortcut_target(action: &str) -> Option<(u8, bool)> {
    let (rest, save) = action
        .strip_prefix("SaveStateSlot")
        .map(|rest| (rest, true))
        .or_else(|| {
            action
                .strip_prefix("LoadStateSlot")
                .map(|rest| (rest, false))
        })?;
    let slot = rest.parse::<u8>().ok()?;
    if (1..=10).contains(&slot) {
        Some((slot - 1, save))
    } else {
        None
    }
}

fn keyboard_mapping() -> &'static HashMap<u32, Key> {
    use Key::*;
    static MAPPING: OnceLock<HashMap<u32, Key>> = OnceLock::new();
    MAPPING.get_or_init(|| {
        let letters = [
            A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z,
        ];
        let digits = [Num0, Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9];
        let number_pad = [
            Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8,
            Numpad9,
        ];
        let function = [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12];
        let named = [
            ("Enter", Enter),
            ("Back", Backspace),
            ("Space", Space),
            ("Tab", Tab),
            ("Escape", Esc),
            ("Up", Up),
            ("Down", Down),
            ("Left", Left),
            ("Right", Right),
            ("PageUp", PageUp),
            ("PageDown", PageDown),
            ("Home", Home),
            ("End", End),
            ("Insert", Insert),
            ("Delete", Delete),
            ("CapsLock", CapsLock),
            ("NumLock", NumLock),
            ("Pause", Pause),
            ("LShiftKey", LeftShift),
            ("RShiftKey", RightShift),
            ("LControlKey", LeftCtrl),
            ("RControlKey", RightCtrl),
            ("LMenu", LeftAlt),
            ("RMenu", RightAlt),
            ("Apps", Menu),
            ("Oem1", Semicolon),
            ("OemPlus", Equal),
            ("OemComma", Comma),
            ("LWin", LeftMeta),
            ("RWin", RightMeta),
            ("Snapshot", PrintScreen),
            ("F13", ScrollLock),
            ("OemMinus", Minus),
            ("OemPeriod", Dot),
            ("Oem2", Slash),
            ("Oem3", Grave),
            ("Oem4", LeftBracket),
            ("Oem5", Backslash),
            ("Oem6", RightBracket),
            ("Oem7", Apostrophe),
            ("Oem102", Underscore),
            ("Multiply", NumpadMultiply),
            ("Add", NumpadPlus),
            ("Separator", NumpadEnter),
            ("Subtract", NumpadMinus),
            ("Decimal", NumpadDot),
            ("Divide", NumpadDivide),
            ("KanaMode", Kana),
            ("OemYen", Yen),
            ("OemRo", Underscore),
        ];
        (b'a'..=b'z')
            .map(u32::from)
            .zip(letters)
            .chain((b'0'..=b'9').map(u32::from).zip(digits))
            .chain(
                number_pad
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, key)| Some((binding_key(&format!("NumPad{i}"))?, key))),
            )
            .chain(
                function
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, key)| Some((binding_key(&format!("F{}", i + 1))?, key))),
            )
            .chain(
                named
                    .into_iter()
                    .filter_map(|(name, key)| Some((binding_key(name)?, key))),
            )
            .chain(
                [
                    (b'@', AtSign),
                    (b':', Colon),
                    (b'^', Caret),
                    (b'_', Underscore),
                ]
                .map(|(code, key)| (u32::from(code), key)),
            )
            .collect()
    })
}

fn key_value(value: &serde_json::Value) -> Option<u32> {
    if let Some(name) = value.as_str() {
        binding_key(name)
    } else {
        binding_key(&yukines_native_ui::sdl_input::binding_key_name(
            u32::try_from(value.as_u64()?).ok()?,
        )?)
    }
}

fn modifier_groups(sdl: u16) -> u8 {
    u8::from(sdl & 0x0003 != 0)
        | u8::from(sdl & 0x00c0 != 0) << 1
        | u8::from(sdl & 0x0300 != 0) << 2
}

pub(crate) fn shortcut_binding<'a>(cfg: &'a Config, action: &str, default: &'a str) -> &'a str {
    let keys = cfg.value("ShortcutKeys");
    if let Some(value) = keys[action].as_str().filter(|value| !value.is_empty()) {
        return value;
    }
    // An older profile may already use a new recording default. Compare
    // parsed chords so legacy names such as "Control, R" also take priority.
    if matches!(action, "ToggleAviRecording" | "ToggleMovieRecording")
        && keys.as_object().is_some_and(|map| !map.is_empty())
        && parse_shortcut(default).is_some_and(|chord| {
            chord.0.is_some()
                && SHORTCUT_DEFAULTS
                    .iter()
                    .any(|&(name, _)| keys[name].as_str().and_then(parse_shortcut) == Some(chord))
        })
    {
        return "None";
    }
    default
}

pub(crate) fn shortcut_label(cfg: &Config, (action, default): (&str, &str)) -> String {
    let value = shortcut_binding(cfg, action, default);
    if matches!(parse_shortcut(value), Some((Some(_), _))) {
        yukines_native_ui::sdl_input::shortcut_key_label(value)
    } else {
        String::new()
    }
}

/// Parses a configured shortcut chord into `(key, modifier group mask)`.
/// Returns `None` when the key name is not recognized by the backend.
pub fn parse_shortcut(value: &str) -> Option<(Option<u32>, u8)> {
    let mut key = None;
    let mut modifiers = 0;
    for part in value.split([',', '+']).map(str::trim) {
        match part {
            "Shift" => modifiers |= 1,
            "Control" | "Ctrl" => modifiers |= 2,
            "Alt" => modifiers |= 4,
            "None" | "" => {}
            _ => key = Some(binding_key(part)?),
        }
    }
    Some((key, modifiers))
}

pub fn claim_gamepads<'a>(
    cfg: &mut Config,
    pads: &'a [GamepadState],
    four_players: bool,
) -> ([Option<&'a GamepadState>; 4], bool) {
    let mut assigned = [None; 4];
    if pads.is_empty() {
        return (assigned, false);
    }
    let enabled = [
        cfg.flag("EnableJoystick", false),
        cfg.flag("EnableJoystick2", false),
        four_players,
        four_players,
    ];
    if !enabled.contains(&true) {
        return (assigned, false);
    }
    let mut saved: [GamepadIdentity; 4] = cfg.decode("SdlGamepads");
    let mut changed = false;
    let mut taken = HashSet::new();
    let mut order_by_guid = std::collections::BTreeMap::new();
    let order: Vec<_> = pads
        .iter()
        .map(|pad| {
            let n = order_by_guid.entry(pad.guid.as_str()).or_insert(0);
            let index = *n;
            *n += 1;
            index
        })
        .collect();

    for pass in 0..4 {
        for i in 0..4 {
            if !enabled[i] || assigned[i].is_some() {
                continue;
            }
            let identity = &saved[i];
            let found = pads.iter().zip(&order).find(|(pad, ordinal)| {
                !taken.contains(&pad.id)
                    && match pass {
                        0 => {
                            pad.guid == identity.guid
                                && !identity.path.is_empty()
                                && pad.path == identity.path
                        }
                        1 => {
                            pad.guid == identity.guid
                                && pad.id == identity.instance
                                && (identity.path.is_empty() || pad.path.is_empty())
                        }
                        2 => {
                            pad.guid == identity.guid
                                && **ordinal == identity.order
                                && (identity.path.is_empty() || pad.path.is_empty())
                        }
                        _ => true,
                    }
            });
            if let Some((pad, &ordinal)) = found {
                taken.insert(pad.id);
                assigned[i] = Some(pad);
                if pass < 3 || identity.guid.is_empty() {
                    let order = if pass < 2 { identity.order } else { ordinal };
                    if identity.instance == pad.id && identity.order == order
                        && identity.guid == pad.guid && identity.path == pad.path
                    {
                        continue;
                    }
                    changed = true;
                    saved[i] = GamepadIdentity {
                        guid: pad.guid.clone(),
                        path: pad.path.clone(),
                        instance: pad.id,
                        order,
                    };
                }
            }
        }
    }
    if changed {
        cfg.set("SdlGamepads", saved);
    }
    (assigned, changed)
}
