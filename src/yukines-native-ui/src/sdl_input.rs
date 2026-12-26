use sdl3_sys::gamepad::*;
use sdl3_sys::hints::{SDL_SetHint, SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS};
use sdl3_sys::init::{SDL_InitSubSystem, SDL_QuitSubSystem, SDL_INIT_GAMEPAD};
use sdl3_sys::joystick::SDL_JoystickID;
use sdl3_sys::keycode::SDL_Keycode as Key;
use sdl3_sys::stdinc::SDL_free;
use std::collections::BTreeMap;
use std::ffi::CStr;
use std::fmt::Write;
use std::ptr::NonNull;

pub use winforms_key as binding_key;
pub use winforms_vk_name as binding_key_name;

pub fn winforms_key(name: &str) -> Option<u32> {
    let n = name.trim().to_ascii_lowercase();
    let key = match n.as_str() {
        "back" | "backspace" => Key::BACKSPACE,
        "return" | "enter" => Key::RETURN,
        "space" => Key::SPACE,
        "tab" => Key::TAB,
        "escape" => Key::ESCAPE,
        "up" => Key::UP,
        "down" => Key::DOWN,
        "left" => Key::LEFT,
        "right" => Key::RIGHT,
        "prior" | "pageup" => Key::PAGEUP,
        "next" | "pagedown" => Key::PAGEDOWN,
        "home" => Key::HOME,
        "end" => Key::END,
        "insert" => Key::INSERT,
        "delete" => Key::DELETE,
        "capslock" | "capital" => Key::CAPSLOCK,
        "numlock" => Key::NUMLOCKCLEAR,
        "scroll" => Key::SCROLLLOCK,
        "pause" => Key::PAUSE,
        "kanamode" => international_key(sdl3_sys::scancode::SDL_Scancode::LANG3)?,
        "oemyen" => international_key(sdl3_sys::scancode::SDL_Scancode::INTERNATIONAL3)?,
        "oemro" => international_key(sdl3_sys::scancode::SDL_Scancode::INTERNATIONAL1)?,
        "snapshot" | "printscreen" => Key::PRINTSCREEN,
        "shiftkey" | "lshiftkey" => Key::LSHIFT,
        "rshiftkey" => Key::RSHIFT,
        "controlkey" | "lcontrolkey" => Key::LCTRL,
        "rcontrolkey" => Key::RCTRL,
        "menu" | "lmenu" => Key::LALT,
        "rmenu" => Key::RALT,
        "lwin" => Key::LGUI,
        "rwin" => Key::RGUI,
        "apps" => Key::APPLICATION,
        "oem1" | "oemsemicolon" => Key::SEMICOLON,
        "oemplus" => Key::EQUALS,
        "oemcomma" => Key::COMMA,
        "oemminus" => Key::MINUS,
        "oemperiod" => Key::PERIOD,
        "oem2" | "oemquestion" => Key::SLASH,
        "oem3" | "oemtilde" => Key::GRAVE,
        "oem4" | "oemopenbrackets" => Key::LEFTBRACKET,
        "oem5" | "oempipe" => Key::BACKSLASH,
        "oem6" | "oemclosebrackets" => Key::RIGHTBRACKET,
        "oem7" | "oemquotes" => Key::APOSTROPHE,
        "oem102" | "oembackslash" => {
            Key(sdl3_sys::scancode::SDL_Scancode::NONUSBACKSLASH.0 as u32 | (1 << 30))
        }
        "multiply" => Key::KP_MULTIPLY,
        "add" => Key::KP_PLUS,
        "separator" => Key::KP_ENTER,
        "subtract" => Key::KP_MINUS,
        "decimal" => Key::KP_PERIOD,
        "divide" => Key::KP_DIVIDE,
        other => {
            if let [c] = other.as_bytes() {
                return c.is_ascii_lowercase().then_some(u32::from(*c));
            }
            if let [b'd', c] = other.as_bytes() {
                return c.is_ascii_digit().then_some(u32::from(*c));
            }
            // Accept "Num1".."Num9" as aliases for the top-row digit keys so
            // profiles written by earlier RTA builds remain functional.
            if let [b'n', b'u', b'm', c @ b'1'..=b'9'] = other.as_bytes() {
                return Some(u32::from(*c));
            }
            if let Some(digit) = other
                .strip_prefix("numpad")
                .and_then(|s| s.parse::<usize>().ok())
            {
                return [
                    Key::KP_0,
                    Key::KP_1,
                    Key::KP_2,
                    Key::KP_3,
                    Key::KP_4,
                    Key::KP_5,
                    Key::KP_6,
                    Key::KP_7,
                    Key::KP_8,
                    Key::KP_9,
                ]
                .get(digit)
                .map(|key| key.0);
            }
            let index = other
                .strip_prefix('f')?
                .parse::<usize>()
                .ok()?
                .checked_sub(1)?;
            return [
                Key::F1,
                Key::F2,
                Key::F3,
                Key::F4,
                Key::F5,
                Key::F6,
                Key::F7,
                Key::F8,
                Key::F9,
                Key::F10,
                Key::F11,
                Key::F12,
                Key::F13,
                Key::F14,
                Key::F15,
                Key::F16,
                Key::F17,
                Key::F18,
                Key::F19,
                Key::F20,
                Key::F21,
                Key::F22,
                Key::F23,
                Key::F24,
            ]
            .get(index)
            .map(|key| key.0);
        }
    };
    Some(key.0)
}

pub(crate) fn international_key(scancode: sdl3_sys::scancode::SDL_Scancode) -> Option<Key> {
    use sdl3_sys::scancode::SDL_Scancode as Scan;
    let key = match scancode {
        Scan::LANG3 | Scan::LANG4 | Scan::INTERNATIONAL2 => Scan::LANG3,
        Scan::INTERNATIONAL1 | Scan::INTERNATIONAL3 => scancode,
        _ => return None,
    };
    Some(Key(key.0 as u32 | (1 << 30)))
}

#[derive(Clone, Debug)]
pub struct GamepadState {
    pub id: u32,
    pub guid: String,
    pub path: String,
    /// A, B, Select, Start, Up, Down, Left, Right, TurboA, TurboB.
    pub nes_buttons: u16,
    pub sdl_buttons: u32,
    pub binding_inputs: u64,
    pub pressed_bindings: u64,
}

impl GamepadState {
    /// Digital buttons and thresholded axes share one binding index space.
    pub fn held(&self) -> u64 {
        self.binding_inputs | u64::from(self.sdl_buttons)
    }

    pub fn nes_buttons_without(&self, blocked: u64) -> u16 {
        if blocked == 0 {
            self.nes_buttons
        } else {
            standard_buttons(self.held() & !blocked)
        }
    }

    /// SNES face and shoulder buttons in B, Y, A, X, L, R order.
    pub fn snes_action_buttons(&self, blocked: u64) -> u8 {
        let buttons = self.held() & !blocked;
        use SDL_GamepadButton as Button;
        [Button::SOUTH, Button::WEST, Button::EAST, Button::NORTH,
            Button::LEFT_SHOULDER, Button::RIGHT_SHOULDER]
            .into_iter().enumerate().fold(0, |bits, (i, button)| {
                bits | (((buttons >> button.0) & 1) as u8) << i
            })
    }
}

const STANDARD_BUTTONS: [SDL_GamepadButton; 10] = [
    SDL_GamepadButton::EAST,
    SDL_GamepadButton::SOUTH,
    SDL_GamepadButton::BACK,
    SDL_GamepadButton::START,
    SDL_GamepadButton::DPAD_UP,
    SDL_GamepadButton::DPAD_DOWN,
    SDL_GamepadButton::DPAD_LEFT,
    SDL_GamepadButton::DPAD_RIGHT,
    SDL_GamepadButton::NORTH,
    SDL_GamepadButton::WEST,
];

pub fn standard_buttons(inputs: u64) -> u16 {
    let mut bits = ((inputs >> FIRST_AXIS_BINDING) as u16 & 0x0f) << 4;
    for (i, button) in STANDARD_BUTTONS.into_iter().enumerate() {
        if inputs & (1 << button.0) != 0 {
            bits |= 1 << i;
        }
    }
    bits
}

pub const DEFAULT_GAMEPAD_BINDING: i64 = -2;
pub const UNBOUND_GAMEPAD_BUTTON: i64 = -1;

// SDL button bindings retain their existing indices. Use the upper bits for axes.
const FIRST_AXIS_BINDING: i64 = 32;
const AXIS_BINDING_NAMES: [&str; 10] = [
    "Left Stick Up",
    "Left Stick Down",
    "Left Stick Left",
    "Left Stick Right",
    "Right Stick Up",
    "Right Stick Down",
    "Right Stick Left",
    "Right Stick Right",
    "L2 / LT",
    "R2 / RT",
];

pub fn gamepad_binding(index: i64) -> Option<u32> {
    (0..FIRST_AXIS_BINDING + AXIS_BINDING_NAMES.len() as i64)
        .contains(&index)
        .then_some(index as u32)
}

/// Format a single key or a chord for display only. Older bindings use commas.
pub fn shortcut_key_label(binding: &str) -> String {
    binding.split(['+', ',']).map(|part| key_label(part.trim())).collect::<Vec<_>>().join("+")
}

fn key_label(name: &str) -> &str {
    match name {
        "Return" => "Enter",
        "Separator" => "NumEnter",
        "ShiftKey" | "LShiftKey" => "LShift",
        "RShiftKey" => "RShift",
        "ControlKey" | "LControlKey" => "LCtrl",
        "RControlKey" => "RCtrl",
        "Menu" | "LMenu" => "LAlt",
        "RMenu" => "RAlt",
        "Control" => "Ctrl",
        "Multiply" => "Num*",
        "Add" => "Num+",
        "Subtract" => "Num-",
        "Divide" => "Num/",
        "Decimal" => "Num.",
        "Prior" => "PageUp",
        "Next" => "PageDown",
        "Capital" => "CapsLock",
        "Snapshot" => "PrintScreen",
        "Oem1" | "OemSemicolon" => ";",
        "OemComma" | "Oemcomma" => ",",
        "Oem2" | "OemQuestion" => "/",
        "Oem4" | "OemOpenBrackets" => "[",
        "Oem5" | "OemPipe" => "\\",
        "Oem6" | "OemCloseBrackets" => "]",
        "Oem7" | "OemQuotes" => "'",
        "Oem102" | "OemBackslash" => "ISO \\",
        "OemYen" => "¥",
        "OemRo" => "ろ",
        digit if matches!(digit.as_bytes(), [b'D', b'0'..=b'9']) => &digit[1..],
        digit if matches!(digit.as_bytes(), [b'N', b'u', b'm', b'1'..=b'9']) => &digit[3..],
        "OemPeriod" => ".",
        "Oemtilde" | "OemTilde" | "Oem3" => "`",
        "OemMinus" => "-",
        "OemPlus" | "Oemplus" => "=",
        "Back" => "Backspace",
        _ => name,
    }
}

pub fn gamepad_button_name(button: i64) -> &'static str {
    use SDL_GamepadButton as Button;
    if (FIRST_AXIS_BINDING..FIRST_AXIS_BINDING + AXIS_BINDING_NAMES.len() as i64).contains(&button) {
        return AXIS_BINDING_NAMES[(button - FIRST_AXIS_BINDING) as usize];
    }
    match i32::try_from(button).map(Button) {
        Ok(Button::SOUTH) => "South",
        Ok(Button::EAST) => "East",
        Ok(Button::WEST) => "West",
        Ok(Button::NORTH) => "North",
        Ok(Button::BACK) => "Back",
        Ok(Button::GUIDE) => "Guide",
        Ok(Button::START) => "Start",
        Ok(Button::LEFT_STICK) => "L3",
        Ok(Button::RIGHT_STICK) => "R3",
        Ok(Button::LEFT_SHOULDER) => "L1 / LB",
        Ok(Button::RIGHT_SHOULDER) => "R1 / RB",
        Ok(Button::DPAD_UP) => "D-Pad Up",
        Ok(Button::DPAD_DOWN) => "D-Pad Down",
        Ok(Button::DPAD_LEFT) => "D-Pad Left",
        Ok(Button::DPAD_RIGHT) => "D-Pad Right",
        Ok(Button::MISC1) => "Extra 1",
        Ok(Button::RIGHT_PADDLE1) => "Right Paddle 1",
        Ok(Button::LEFT_PADDLE1) => "Left Paddle 1",
        Ok(Button::RIGHT_PADDLE2) => "Right Paddle 2",
        Ok(Button::LEFT_PADDLE2) => "Left Paddle 2",
        Ok(Button::TOUCHPAD) => "Touchpad",
        Ok(Button::MISC2) => "Extra 2",
        Ok(Button::MISC3) => "Extra 3",
        Ok(Button::MISC4) => "Extra 4",
        Ok(Button::MISC5) => "Extra 5",
        Ok(Button::MISC6) => "Extra 6",
        _ => "None",
    }
}

pub struct Gamepads(BTreeMap<u32, Pad>);

struct Pad {
    handle: NonNull<SDL_Gamepad>,
    guid: String,
    path: String,
    previous_bindings: u64,
}

impl Gamepads {
    pub fn open() -> Result<Self, String> {
        // The Win32 settings dialog and skin host can take focus from the SDL
        // window. The frontend checks focus when it consumes gamepad input.
        unsafe { SDL_SetHint(SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS, c"1".as_ptr()) };
        if !unsafe { SDL_InitSubSystem(SDL_INIT_GAMEPAD) } {
            return Err("SDL gamepad initialization failed".into());
        }
        Ok(Self(BTreeMap::new()))
    }

    pub fn sample(&mut self, dead_zone: f64) -> Vec<GamepadState> {
        unsafe {
            self.0
                .retain(|_, pad| SDL_GamepadConnected(pad.handle.as_ptr()));
            let mut count = 0;
            let ids = SDL_GetGamepads(&mut count);
            if !ids.is_null() {
                for &id in std::slice::from_raw_parts(ids, count.max(0) as usize) {
                    if let std::collections::btree_map::Entry::Vacant(entry) = self.0.entry(id.0) {
                        if let Some(pad) = Pad::open(id) {
                            entry.insert(pad);
                        }
                    }
                }
                SDL_free(ids.cast());
            }
            self.0
                .iter_mut()
                .map(|(&id, pad)| pad.sample(id, dead_zone))
                .collect()
        }
    }
}

impl Drop for Gamepads {
    fn drop(&mut self) {
        self.0.clear();
        unsafe { SDL_QuitSubSystem(SDL_INIT_GAMEPAD) };
    }
}

impl Pad {
    unsafe fn open(id: SDL_JoystickID) -> Option<Self> {
        let handle = NonNull::new(SDL_OpenGamepad(id))?;
        let guid = SDL_GetGamepadGUIDForID(id).data.iter().fold(
            String::with_capacity(32),
            |mut guid, byte| {
                let _ = write!(guid, "{byte:02x}");
                guid
            },
        );
        let path = SDL_GetGamepadPath(handle.as_ptr());
        let path = if path.is_null() {
            String::new()
        } else {
            CStr::from_ptr(path).to_string_lossy().into_owned()
        };
        Some(Self {
            handle,
            guid,
            path,
            previous_bindings: 0,
        })
    }

    unsafe fn sample(&mut self, id: u32, dead_zone: f64) -> GamepadState {
        use SDL_GamepadButton as Button;
        let handle = self.handle.as_ptr();
        let mut buttons = 0;
        for i in 0..Button::COUNT.0.min(32) {
            if SDL_GetGamepadButton(handle, Button(i)) {
                buttons |= 1u32 << i;
            }
        }
        let cutoff = (dead_zone.clamp(0.0, 0.9) * 32767.0) as i16;
        use SDL_GamepadAxis as Axis;
        let stick_directions = |x, y| {
            let x = SDL_GetGamepadAxis(handle, x);
            let y = SDL_GetGamepadAxis(handle, y);
            u64::from(y < -cutoff)
                | u64::from(y > cutoff) << 1
                | u64::from(x < -cutoff) << 2
                | u64::from(x > cutoff) << 3
        };
        let left_stick = stick_directions(Axis::LEFTX, Axis::LEFTY);
        let right_stick = stick_directions(Axis::RIGHTX, Axis::RIGHTY);
        let left_trigger = u64::from(SDL_GetGamepadAxis(handle, Axis::LEFT_TRIGGER) > cutoff);
        let right_trigger = u64::from(SDL_GetGamepadAxis(handle, Axis::RIGHT_TRIGGER) > cutoff);
        let axes = left_stick | right_stick << 4 | left_trigger << 8 | right_trigger << 9;
        let binding_inputs = u64::from(buttons) | axes << FIRST_AXIS_BINDING;
        let pressed_bindings =
            binding_inputs & !std::mem::replace(&mut self.previous_bindings, binding_inputs);
        GamepadState {
            id,
            guid: self.guid.clone(),
            path: self.path.clone(),
            nes_buttons: standard_buttons(binding_inputs),
            sdl_buttons: buttons,
            binding_inputs,
            pressed_bindings,
        }
    }
}

impl Drop for Pad {
    fn drop(&mut self) {
        unsafe { SDL_CloseGamepad(self.handle.as_ptr()) };
    }
}
pub fn winforms_vk_name(vk: u32) -> Option<String> {
    let key = match vk & 0xffff {
        0x41..=0x5a => return char::from_u32(vk & 0xffff).map(|c| c.to_string()),
        0x30..=0x39 => return Some(format!("D{}", (vk & 0xffff) - 0x30)),
        0x60..=0x69 => return Some(format!("NumPad{}", (vk & 0xffff) - 0x60)),
        0x70..=0x87 => return Some(format!("F{}", (vk & 0xffff) - 0x6f)),
        0x08 => "Back",
        0x09 => "Tab",
        0x0d => "Enter",
        0x10 => "ShiftKey",
        0x11 => "ControlKey",
        0x12 => "Menu",
        0x13 => "Pause",
        0x14 => "Capital",
        0x1b => "Escape",
        0x20 => "Space",
        0x21 => "Prior",
        0x22 => "Next",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x2c => "Snapshot",
        0x2d => "Insert",
        0x2e => "Delete",
        0x5b => "LWin",
        0x5c => "RWin",
        0x5d => "Apps",
        0x6a => "Multiply",
        0x6b => "Add",
        0x6c => "Separator",
        0x6d => "Subtract",
        0x6e => "Decimal",
        0x6f => "Divide",
        0x90 => "NumLock",
        0x91 => "Scroll",
        0xa0 => "LShiftKey",
        0xa1 => "RShiftKey",
        0xa2 => "LControlKey",
        0xa3 => "RControlKey",
        0xa4 => "LMenu",
        0xa5 => "RMenu",
        0xba => "Oem1",
        0xbb => "Oemplus",
        0xbc => "Oemcomma",
        0xbd => "OemMinus",
        0xbe => "OemPeriod",
        0xbf => "Oem2",
        0xc0 => "Oem3",
        0xdb => "Oem4",
        0xdc => "Oem5",
        0xdd => "Oem6",
        0xde => "Oem7",
        0xe2 => "Oem102",
        _ => return None,
    };
    Some(key.to_owned())
}

pub fn key_modifier_group(keycode: u32) -> u8 {
    match Key(keycode) {
        Key::LSHIFT | Key::RSHIFT => 1,
        Key::LCTRL | Key::RCTRL => 2,
        Key::LALT | Key::RALT => 4,
        _ => 0,
    }
}

/// Win32 menu captions only display accelerators. AppKit dispatches its own
/// key equivalents through the native menu instead.
pub fn menu_shortcut(keycode: u32, modifiers: u8) -> Option<&'static str> {
    if !cfg!(windows) {
        return None;
    }
    match (Key(keycode), modifiers) {
        (Key::F12, 0) => Some("Settings"),
        (Key::O, 2) => Some("Open"),
        _ => None,
    }
}
