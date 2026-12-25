//! Input configuration dialog: Controller 1 / Controller 2 / Four Score
//! tabs with interactive keyboard and gamepad capture,
//! 1P/2P conflict detection and `Apply -> edit -> Cancel` rollback.

use crate::config::{Config, GamepadIdentity};
use crate::i18n::{t, tf};
use crate::ui::dialogs::{footer, SessionAction};
use serde_json::{json, Map, Value};
use yukines_native_ui::sdl_input::{
    binding_key, binding_key_name, shortcut_key_label, GamepadState, DEFAULT_GAMEPAD_BINDING,
    UNBOUND_GAMEPAD_BUTTON,
};
use yukines_native_ui::{DialogControlSpec, DialogLayoutSpec, DialogModel, DialogSpec, DialogTabSpec, DialogValue};

pub const PAD_BUTTONS: [&str; 10] = [
    "A", "B", "Select", "Start", "Up", "Down", "Left", "Right", "TurboA", "TurboB",
];
pub const PAD_LABELS: [&str; 10] = [
    "A", "B", "Select", "Start", "Up", "Down", "Left", "Right", "Turbo A", "Turbo B",
];
pub const DEFAULT_PAD1: [&str; 10] = [
    "X", "Z", "Space", "Enter", "Up", "Down", "Left", "Right", "C", "V",
];
pub const DEFAULT_PAD2: [&str; 10] = [
    "NumPad0", "NumPad1", "NumPad2", "NumPad3", "NumPad8", "NumPad5", "NumPad4", "NumPad6",
    "NumPad7", "NumPad9",
];

/// Fixed label column for the `A/B/Select/...` rows so every `KeyCapture`
/// button lines up in one straight vertical stack.
pub const KEY_LABEL_DIP: i32 = 85;

pub const TAB_PAD1: usize = 0;
pub const TAB_PAD2: usize = 1;
pub const TAB_FOURSCORE: usize = 2;

pub mod ids {
    pub const PAD1_KEY_BASE: u16 = 2000;
    pub const PAD2_KEY_BASE: u16 = 2010;
    pub const PAD3_KEY_BASE: u16 = 2020;
    pub const PAD4_KEY_BASE: u16 = 2030;
    pub const DEAD_ZONE: u16 = 2062;
    pub const ENABLE_JOYSTICK1: u16 = 2063;
    pub const ENABLE_JOYSTICK2: u16 = 2064;
    pub const DEFAULTS: u16 = 2065;
    pub const UNSET_ALL: u16 = 2066;
    pub const CONFLICT_HINT_BASE: u16 = 2067;
    pub const PAD3_ENABLED: u16 = 2070;
    pub const PAD4_ENABLED: u16 = 2071;
    pub const GAMEPAD_BINDING_BASE: u16 = 2100;
}

const LABEL_BASE: u16 = 9200;
const GROUP_BASE: u16 = 8200;

/// One pad's keyboard bindings in `PadMap` order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PadMap(pub [String; 10]);

impl PadMap {
    pub fn defaults(pad: usize) -> Self {
        let source = if pad == 0 { DEFAULT_PAD1 } else { DEFAULT_PAD2 };
        Self(source.map(str::to_string))
    }

    pub fn from_config(value: &Value, pad: usize) -> Self {
        let mut map = Self::defaults(pad);
        if value.is_object() {
            for (index, button) in PAD_BUTTONS.iter().enumerate() {
                if let Some(text) = value[*button].as_str() {
                    map.0[index] = text.to_string();
                } else if let Some(name) = value[*button].as_u64()
                    .and_then(|vk| u32::try_from(vk).ok())
                    .and_then(binding_key_name)
                {
                    map.0[index] = name;
                }
            }
        }
        map
    }

    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        for (index, button) in PAD_BUTTONS.iter().enumerate() {
            object.insert((*button).to_string(), json!(self.0[index]));
        }
        Value::Object(object)
    }

    pub fn get(&self, index: usize) -> &str {
        self.0.get(index).map_or("", String::as_str)
    }

    pub fn set(&mut self, index: usize, value: &str) {
        if let Some(slot) = self.0.get_mut(index) {
            *slot = value.to_string();
        }
    }
}

pub struct InputState {
    pub config: Config,
    pub model: DialogModel,
    pub pads: [PadMap; 4],
    gamepads: [GamepadIdentity; 4],
    pub media: String,
}

fn pad_label(index: usize) -> String {
    let key = match index {
        0 => "input.pad.a",
        1 => "input.pad.b",
        2 => "input.pad.select",
        3 => "input.pad.start",
        4 => "input.pad.up",
        5 => "input.pad.down",
        6 => "input.pad.left",
        7 => "input.pad.right",
        8 => "input.pad.turbo_a",
        9 => "input.pad.turbo_b",
        _ => return PAD_LABELS.get(index).copied().unwrap_or("").to_string(),
    };
    t(key)
}

impl InputState {
    pub fn new(config: &Config, media: impl Into<String>) -> Self {
        let pads = [
            PadMap::from_config(config.value("Pad1"), 0),
            PadMap::from_config(config.value("Pad2"), 1),
            PadMap::from_config(config.value("FourScorePad3"), 0),
            PadMap::from_config(config.value("FourScorePad4"), 1),
        ];
        let mut model = DialogModel::new();
        for (pad, map) in pads.iter().enumerate() {
            let base = pad_base(pad);
            for (index, name) in PAD_BUTTONS.iter().enumerate() {
                model.define_text(base + index as u16, map.get(index).to_string());
                let binding = config.value("SdlGamepadBindings")[pad][name]
                    .as_i64()
                    .map(|button| button.max(UNBOUND_GAMEPAD_BUTTON))
                    .unwrap_or(DEFAULT_GAMEPAD_BINDING);
                model.define_int(gamepad_binding_id(pad, index), binding);
            }
        }
        model.define_int(
            ids::DEAD_ZONE,
            (config.number("JoystickDeadZone", 0.35) * 100.0).round() as i64,
        );
        model.define_bool(
            ids::ENABLE_JOYSTICK1,
            config.flag("EnableJoystick", false),
        );
        model.define_bool(
            ids::ENABLE_JOYSTICK2,
            config.flag("EnableJoystick2", false),
        );
        let four_players = config.live().controller_mode.has_four_players();
        model.define_bool(ids::PAD3_ENABLED, four_players);
        model.define_bool(ids::PAD4_ENABLED, four_players);

        Self {
            config: config.clone(),
            model,
            pads,
            gamepads: config.decode("SdlGamepads"),
            media: media.into(),
        }
    }

    pub fn spec(&self) -> DialogSpec {
        DialogSpec {
            title: tf("input.title", &[("media", &self.media)]),
            // Default dialog size (610 x 590).
            width_dip: 610,
            height_dip: 620,
            tabs: vec![
                DialogTabSpec {
                    title: t("input.tab_controller1"),
                    layout: self.pad_page(0),
                },
                DialogTabSpec {
                    title: t("input.tab_controller2"),
                    layout: self.pad_page(1),
                },
                DialogTabSpec {
                    title: t("input.tab_fourscore"),
                    layout: self.four_score_page(),
                },
            ],
            footer_buttons: footer(),
        }
    }

    fn pad_page(&self, pad: usize) -> DialogLayoutSpec {
        let mut option_rows = vec![
            DialogLayoutSpec::Control(DialogControlSpec::check(
                ids::ENABLE_JOYSTICK1 + pad as u16,
                t("input.enable_gamepad"),
                self.model
                    .bool_at(ids::ENABLE_JOYSTICK1 + pad as u16, false),
            )),
            DialogLayoutSpec::row_w(
                KEY_LABEL_DIP,
                DialogControlSpec::label(LABEL_BASE + 20 + pad as u16, t("input.dead_zone")),
                DialogControlSpec::spin(
                    ids::DEAD_ZONE,
                    self.model.int_at(ids::DEAD_ZONE, 35),
                    0,
                    100,
                ),
            ),
            DialogLayoutSpec::Control(DialogControlSpec::label(
                LABEL_BASE + 22 + pad as u16,
                t("input.gamepad_hint"),
            )),
            DialogLayoutSpec::hstack(
                8,
                vec![
                    DialogLayoutSpec::Control(DialogControlSpec::button(
                        ids::DEFAULTS,
                        t("input.defaults"),
                        false,
                    )),
                    DialogLayoutSpec::Control(DialogControlSpec::button(
                        ids::UNSET_ALL,
                        t("input.unset_all"),
                        false,
                    )),
                ],
            ),
        ];
        option_rows.push(DialogLayoutSpec::control(DialogControlSpec::hint(
            ids::CONFLICT_HINT_BASE + pad as u16,
            self.conflict_summary(),
        )));
        option_rows.extend(self.binding_rows(pad));
        let pad_num = (pad + 1).to_string();
        let column = DialogLayoutSpec::group(
            GROUP_BASE + pad as u16,
            tf("input.group_bindings", &[("pad", &pad_num)]),
            DialogLayoutSpec::vstack(6, option_rows),
        );
        DialogLayoutSpec::scrollable(GROUP_BASE + 10 + pad as u16, 430, column)
    }

    fn four_score_page(&self) -> DialogLayoutSpec {
        let mut rows = Vec::new();
        for pad in [2usize, 3] {
            let pad_num = (pad + 1).to_string();
            let mut group_rows = vec![DialogLayoutSpec::Control(DialogControlSpec::check(
                if pad == 2 { ids::PAD3_ENABLED } else { ids::PAD4_ENABLED },
                tf("input.fourscore_connected", &[("pad", &pad_num)]),
                self.model
                    .bool_at(if pad == 2 { ids::PAD3_ENABLED } else { ids::PAD4_ENABLED }, false),
            ))];
            group_rows.extend(self.binding_rows(pad));
            rows.push(DialogLayoutSpec::group(
                GROUP_BASE + 20 + pad as u16,
                tf("input.group_bindings", &[("pad", &pad_num)]),
                DialogLayoutSpec::vstack(6, group_rows),
            ));
        }
        DialogLayoutSpec::scrollable(GROUP_BASE + 30, 430, DialogLayoutSpec::vstack(10, rows))
    }

    fn binding_rows(&self, pad: usize) -> Vec<DialogLayoutSpec> {
        let label_base = LABEL_BASE + pad as u16 * 40;
        let row = |label, keyboard, gamepad| {
            DialogLayoutSpec::hstack(
                8,
                vec![
                    DialogLayoutSpec::control(label),
                    DialogLayoutSpec::control(keyboard),
                    DialogLayoutSpec::control(gamepad),
                ],
            )
        };
        let mut rows = vec![row(
            DialogControlSpec::label(label_base + 10, t("input.col_nes_input"))
                .fixed()
                .with_width(KEY_LABEL_DIP),
            DialogControlSpec::label(label_base + 11, t("input.col_keyboard"))
                .fixed()
                .with_width(120),
            DialogControlSpec::label(label_base + 12, t("input.col_gamepad")),
        )];
        for index in 0..PAD_LABELS.len() {
            let keyboard = pad_base(pad) + index as u16;
            let gamepad = gamepad_binding_id(pad, index);
            rows.push(row(
                DialogControlSpec::label(label_base + index as u16, pad_label(index))
                    .fixed()
                    .with_width(KEY_LABEL_DIP),
                DialogControlSpec::key_capture(keyboard, self.model.text_at(keyboard)),
                DialogControlSpec::gamepad_capture(
                    gamepad,
                    self.model.int_at(gamepad, DEFAULT_GAMEPAD_BINDING),
                ),
            ));
        }
        rows
    }

    /// Keyboard bindings used by more than one pad/button.
    pub fn conflicts(&self) -> Vec<String> {
        let mut seen = std::collections::HashMap::<u32, String>::new();
        let mut conflicts = Vec::new();
        for pad in 0..2 {
            let base = pad_base(pad);
            let pad_num = (pad + 1).to_string();
            for index in 0..PAD_LABELS.len() {
                let key = self.model.text_at(base + index as u16);
                let Some(code) = binding_key(key) else {
                    continue;
                };
                let button = pad_label(index);
                let owner = tf("input.conflict_owner", &[("pad", &pad_num), ("button", &button)]);
                if let Some(existing) = seen.get(&code) {
                    conflicts.push(tf(
                        "input.conflict_item",
                        &[("key", &shortcut_key_label(key)), ("existing", existing), ("owner", &owner)],
                    ));
                } else {
                    seen.insert(code, owner);
                }
            }
        }
        conflicts
    }

    pub fn conflict_summary(&self) -> String {
        let conflicts = self.conflicts();
        if conflicts.is_empty() {
            t("input.conflicts_none")
        } else {
            let list = conflicts.join("; ");
            tf("input.conflicts_found", &[("list", &list)])
        }
    }

    pub fn apply_value(&mut self, id: u16, value: DialogValue) -> Vec<SessionAction> {
        let changed = self.model.set(id, value.clone());
        if changed {
            if let DialogValue::Text(text) = &value {
                if let Some((pad, button)) = pad_button(id) {
                    self.pads[pad].set(button, text);
                }
            }
        }
        if id == ids::DEFAULTS {
            self.reset_defaults();
        }
        if id == ids::UNSET_ALL {
            self.unset_all();
        }
        Vec::new()
    }

    pub fn bind_gamepad(&mut self, id: u16, pad: &GamepadState, devices: &[GamepadState]) {
        if !(ids::GAMEPAD_BINDING_BASE..gamepad_binding_id(4, 0)).contains(&id)
            || pad.pressed_bindings == 0
        {
            return;
        }
        let slot = usize::from(id - ids::GAMEPAD_BINDING_BASE) / PAD_BUTTONS.len();
        let order = devices
            .iter()
            .take_while(|device| device.id != pad.id)
            .filter(|device| device.guid == pad.guid)
            .count();
        for (index, identity) in self.gamepads.iter_mut().enumerate() {
            if index != slot && identity.guid == pad.guid {
                let same_device = if identity.path.is_empty() || pad.path.is_empty() {
                    identity.instance == pad.id
                } else {
                    identity.path == pad.path
                };
                if same_device {
                    *identity = GamepadIdentity::default();
                }
            }
        }
        self.gamepads[slot] = GamepadIdentity {
            guid: pad.guid.clone(),
            path: pad.path.clone(),
            instance: pad.id,
            order,
        };
        if let Some(&enable) = [ids::ENABLE_JOYSTICK1, ids::ENABLE_JOYSTICK2].get(slot) {
            self.model.set_bool(enable, true);
        }
        self.model
            .set_int(id, i64::from(pad.pressed_bindings.trailing_zeros()));
    }

    pub fn is_dirty(&self) -> bool {
        self.model.is_dirty()
            || self.gamepads != self.config.decode::<[GamepadIdentity; 4]>("SdlGamepads")
    }

    pub fn reset_defaults(&mut self) {
        for (pad, map) in self.pads.iter_mut().enumerate() {
            *map = PadMap::defaults(pad.min(1));
            let base = pad_base(pad);
            for index in 0..10 {
                let value = map.get(index).to_string();
                self.model.set_text(base + index as u16, value);
                self.model
                    .set_int(gamepad_binding_id(pad, index), DEFAULT_GAMEPAD_BINDING);
            }
        }
    }

    pub fn unset_all(&mut self) {
        for pad in 0..4 {
            for index in 0..10 {
                self.pads[pad].set(index, "");
                self.model.set_text(pad_base(pad) + index as u16, "");
                self.model
                    .set_int(gamepad_binding_id(pad, index), UNBOUND_GAMEPAD_BUTTON);
            }
        }
    }

    pub fn apply(&mut self) -> Result<Vec<SessionAction>, String> {
        let mut config = self.config.clone();
        config.set("Pad1", self.pads[0].to_json());
        config.set("Pad2", self.pads[1].to_json());
        config.set("FourScorePad3", self.pads[2].to_json());
        config.set("FourScorePad4", self.pads[3].to_json());
        let gamepad_bindings: [_; 4] = std::array::from_fn(|pad| {
            PAD_BUTTONS
                .iter()
                .enumerate()
                .filter_map(|(index, name)| {
                    let button = self.model.int_at(
                        gamepad_binding_id(pad, index),
                        DEFAULT_GAMEPAD_BINDING,
                    );
                    (button != DEFAULT_GAMEPAD_BINDING).then(|| ((*name).to_owned(), json!(button)))
                })
                .collect::<Map<_, _>>()
        });
        config.set("SdlGamepadBindings", gamepad_bindings);
        config.set("SdlGamepads", &self.gamepads);
        config.set(
            "JoystickDeadZone",
            (self.model.int_at(ids::DEAD_ZONE, 35).clamp(0, 100) as f64) / 100.0,
        );
        config.set(
            "EnableJoystick",
            self.model.bool_at(ids::ENABLE_JOYSTICK1, false),
        );
        config.set(
            "EnableJoystick2",
            self.model.bool_at(ids::ENABLE_JOYSTICK2, false),
        );
        if self.model.bool_at(ids::PAD3_ENABLED, false)
            && self.model.bool_at(ids::PAD4_ENABLED, false)
            && !config.live().controller_mode.has_four_players()
        {
            config.set("ControllerMode", 2);
        }
        self.config = config;
        self.model.mark_applied();
        Ok(vec![SessionAction::ApplyLive, SessionAction::Status(
            t("input.applied"),
        )])
    }

    pub fn cancel(&mut self) -> Vec<SessionAction> {
        self.model.rollback();
        self.gamepads = self.config.decode("SdlGamepads");
        Vec::new()
    }
}

pub fn gamepad_binding_id(pad: usize, index: usize) -> u16 {
    ids::GAMEPAD_BINDING_BASE + (pad * PAD_BUTTONS.len() + index) as u16
}

pub fn pad_base(pad: usize) -> u16 {
    match pad {
        0 => ids::PAD1_KEY_BASE,
        1 => ids::PAD2_KEY_BASE,
        2 => ids::PAD3_KEY_BASE,
        _ => ids::PAD4_KEY_BASE,
    }
}

fn pad_button(id: u16) -> Option<(usize, usize)> {
    for pad in 0..4 {
        let base = pad_base(pad);
        if (base..base + 10).contains(&id) {
            return Some((pad, (id - base) as usize));
        }
    }
    None
}
