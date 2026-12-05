use std::collections::HashSet;
use yukines_bridge::FrameInput;
use yukines_desktop::config::{Config, GamepadIdentity};
use yukines_native_ui::sdl_input::{key_modifier_group, winforms_key, GamepadState};

const BUTTONS: [&str; 10] = [
    "A", "B", "Select", "Start", "Up", "Down", "Left", "Right", "TurboA", "TurboB",
];
const DEFAULT_PADS: [[&str; 10]; 2] = [
    [
        "X", "Z", "Space", "Enter", "Up", "Down", "Left", "Right", "C", "V",
    ],
    [
        "NumPad0", "NumPad1", "NumPad2", "NumPad3", "NumPad8", "NumPad5", "NumPad4", "NumPad6",
        "NumPad7", "NumPad9",
    ],
];

const SHORTCUTS: [(&str, &str); 13] = [
    ("Pause", "P"),
    ("FrameAdvance", "OemPeriod"),
    ("FastForwardToggle", "Oemtilde"),
    ("FastForwardHold", "Tab"),
    ("RewindHold", "Back"),
    ("SoftReset", "R"),
    ("HardReset", "T"),
    ("SaveState", "F5"),
    ("LoadState", "F8"),
    ("Screenshot", "F9"),
    ("SlotNext", "PageUp"),
    ("SlotPrev", "PageDown"),
    ("Microphone", "M"),
];

#[derive(Clone, Copy, Default)]
pub struct InputState {
    pub pad: [u16; 4],
    pub pointer: Option<(u16, u16)>,
    pub click: bool,
    pub mic: bool,
    pub fast: bool,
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
            pointer_x: x,
            pointer_y: y,
            pointer_trigger: self.click,
            mic_active: self.mic,
            ..FrameInput::default()
        }
    }
}

#[derive(Default)]
pub struct InputRouter {
    keys: HashSet<u32>,
    modifiers: u16,
    pub pointer: Option<(u16, u16)>,
    pub click: bool,
    previous_shortcuts: HashSet<&'static str>,
    pub fast_toggle: bool,
}

impl InputRouter {
    pub fn key(&mut self, key: u32, modifiers: u16, down: bool) {
        self.modifiers = modifiers;
        if down {
            self.keys.insert(key);
        } else {
            self.keys.remove(&key);
        }
    }

    pub fn clear(&mut self) {
        self.keys.clear();
        self.modifiers = 0;
        self.pointer = None;
        self.click = false;
    }

    pub fn update(
        &mut self,
        cfg: &Config,
        pads: [Option<&GamepadState>; 4],
        focused: bool,
    ) -> (InputState, Vec<&'static str>) {
        let mut actions = Vec::new();
        let mut active = HashSet::new();
        let mut consumed = HashSet::new();
        for (action, default) in SHORTCUTS {
            let value = cfg.value("ShortcutKeys")[action]
                .as_str()
                .unwrap_or(default);
            let Some((key, modifiers)) = shortcut(value) else {
                continue;
            };
            let mapped_button = cfg.value("SdlShortcutButtons")[action]
                .as_u64()
                .filter(|&n| n < 32);
            let from_gamepad = pads[0]
                .zip(mapped_button)
                .is_some_and(|(pad, n)| pad.sdl_buttons & (1 << n) != 0);
            let from_keyboard = key.is_some_and(|key| {
                self.keys.contains(&key)
                    && modifiers == modifier_groups(self.modifiers) & !key_modifier_group(key)
            });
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
        self.previous_shortcuts = active;
        if actions.contains(&"FastForwardToggle") {
            self.fast_toggle = !self.fast_toggle;
        }
        let mut state = InputState {
            turbo_period: cfg.int("TurboPeriodFrames", 4).clamp(1, 120) as u64,
            allow_opposite: cfg.flag("AllowOppositeDirections", false),
            ..InputState::default()
        };
        if !focused {
            return (state, actions);
        }
        state.pointer = self.pointer;
        state.click = self.click;
        state.mic = cfg.flag("EnableMic", false) && self.previous_shortcuts.contains("Microphone");
        state.fast = self.fast_toggle || self.previous_shortcuts.contains("FastForwardHold");
        state.rewind = self.previous_shortcuts.contains("RewindHold");

        for (i, name) in ["Pad1", "Pad2", "FourScorePad3", "FourScorePad4"]
            .into_iter()
            .enumerate()
        {
            let bindings = cfg.value(name);
            if let Some(pad) = pads[i] {
                state.pad[i] = pad.nes_buttons;
                for (bit, button) in BUTTONS.into_iter().enumerate() {
                    let binding = &cfg.value("SdlGamepadBindings")[i][button];
                    if let Some(sdl) = binding.as_i64() {
                        state.pad[i] &= !(1 << bit);
                        if (0..32).contains(&sdl) && pad.sdl_buttons & (1 << sdl) != 0 {
                            state.pad[i] |= 1 << bit;
                        }
                    }
                }
            }
            for (bit, button) in BUTTONS.into_iter().enumerate() {
                let key = if bindings.is_object() {
                    key_value(&bindings[button])
                } else {
                    DEFAULT_PADS.get(i).and_then(|pad| winforms_key(pad[bit]))
                };
                if let Some(key) = key {
                    if self.keys.contains(&key) && consumed.insert(key) {
                        state.pad[i] |= 1 << bit;
                    }
                }
            }
        }
        (state, actions)
    }
}

fn key_value(value: &serde_json::Value) -> Option<u32> {
    if let Some(name) = value.as_str() {
        winforms_key(name)
    } else {
        winforms_key(&yukines_native_ui::sdl_input::winforms_vk_name(
            u32::try_from(value.as_u64()?).ok()?,
        )?)
    }
}

fn modifier_groups(sdl: u16) -> u8 {
    u8::from(sdl & 0x0003 != 0)
        | u8::from(sdl & 0x00c0 != 0) << 1
        | u8::from(sdl & 0x0300 != 0) << 2
}

fn shortcut(value: &str) -> Option<(Option<u32>, u8)> {
    let mut key = None;
    let mut modifiers = 0;
    for part in value.split([',', '+']).map(str::trim) {
        match part {
            "Shift" => modifiers |= 1,
            "Control" | "Ctrl" => modifiers |= 2,
            "Alt" => modifiers |= 4,
            "None" | "" => {}
            _ => key = Some(winforms_key(part)?),
        }
    }
    Some((key, modifiers))
}

pub fn claim_gamepads<'a>(
    cfg: &mut Config,
    pads: &'a [GamepadState],
) -> ([Option<&'a GamepadState>; 4], bool) {
    let mut saved: [GamepadIdentity; 4] = cfg.decode("SdlGamepads");
    let original = saved.clone();
    let mut assigned = [None; 4];
    let mut taken = HashSet::new();
    let enabled = [
        cfg.flag("EnableJoystick", false),
        cfg.flag("EnableJoystick2", false),
        cfg.int("ControllerMode", 0) == 2,
        cfg.int("ControllerMode", 0) == 2,
    ];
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
    let changed = saved != original;
    if changed {
        cfg.set("SdlGamepads", saved);
    }
    (assigned, changed)
}
