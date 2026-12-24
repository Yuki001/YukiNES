use super::{ns, Events};
use crate::macos::controls::LABELS;
use crate::{
    sdl_input::{gamepad_button_name, UNBOUND_GAMEPAD_BUTTON},
    DialogValue,
};
use objc2::rc::Retained;
use objc2_app_kit::{NSButton, NSEvent, NSEventModifierFlags as Flags, NSWindow};
use std::cell::RefCell;

pub(super) struct Capture {
    pub id: u16,
    pub shortcut: bool,
    pub value: RefCell<DialogValue>,
    pub button: Retained<NSButton>,
}

impl Capture {
    pub fn gamepad(&self) -> bool {
        matches!(*self.value.borrow(), DialogValue::Int(_))
    }
    pub fn display(&self, waiting: bool) {
        let title = LABELS.with_borrow(|labels| {
            let value = self.value.borrow();
            if waiting {
                return labels[usize::from(self.gamepad())].clone();
            }
            match &*value {
                DialogValue::Int(UNBOUND_GAMEPAD_BUTTON) => labels[3].clone(),
                DialogValue::Text(s) if self.shortcut && s.eq_ignore_ascii_case("none") => labels[3].clone(),
                DialogValue::Int(code) => gamepad_button_name(*code).to_string(),
                DialogValue::Text(s) if self.shortcut => crate::sdl_input::shortcut_key_label(s).to_owned(),
                DialogValue::Text(s) if !s.is_empty() => s.clone(),
                _ => labels[2].clone(),
            }
        });
        self.button.setTitle(&ns(&title));
    }

    pub fn key(&self, event: &NSEvent, events: &Events, window: &NSWindow) {
        let code = event.keyCode();
        if code == 53 {
            events.stop_capture();
            return;
        }
        let pad = self.gamepad();
        let value = if pad {
            if !matches!(code, 51 | 117) {
                return;
            }
            DialogValue::Int(UNBOUND_GAMEPAD_BUTTON)
        } else {
            let flags = event.modifierFlags();
            let mut name = if event.r#type() == objc2_app_kit::NSEventType::FlagsChanged {
                // Delay modifier-only binding until release to allow chords.
                let (flag, name) = match code {
                    54 => (Flags::Command, "RWin"),
                    55 => (Flags::Command, "LWin"),
                    56 => (Flags::Shift, "LShiftKey"),
                    60 => (Flags::Shift, "RShiftKey"),
                    57 => (Flags::CapsLock, "CapsLock"),
                    58 => (Flags::Option, "LMenu"),
                    61 => (Flags::Option, "RMenu"),
                    59 => (Flags::Control, "LControlKey"),
                    62 => (Flags::Control, "RControlKey"),
                    _ => return,
                };
                if flags.contains(flag) && flag != Flags::CapsLock {
                    return;
                }
                name.to_owned()
            } else {
                let Some(key) = key_name(event) else {
                    return;
                };
                key
            };
            if self.shortcut {
                for (flag, prefix) in [
                    (Flags::Shift, "Shift+"),
                    (Flags::Option, "Alt+"),
                    (Flags::Control, "Ctrl+"),
                ] {
                    if flags.contains(flag) {
                        name.insert_str(0, prefix);
                    }
                }
            }
            DialogValue::Text(name)
        };
        self.value.replace(value.clone());
        events.stop_capture();
        events.value(self.id, value);
        if !pad {
            window.selectNextKeyView(None);
        }
    }
}

// Persist the same names consumed by sdl_input::winforms_key on both hosts.
// Function keys and keypad keys do not have a printable layout character.
fn key_name(event: &NSEvent) -> Option<String> {
    let code = event.keyCode();
    let name = match code {
        36 => "Enter",
        48 => "Tab",
        49 => "Space",
        51 => "Back",
        65 => "Decimal",
        67 => "Multiply",
        69 => "Add",
        71 => "NumLock",
        75 => "Divide",
        76 => "Separator",
        78 => "Subtract",
        82..=89 => return Some(format!("NumPad{}", code - 82)),
        91 | 92 => return Some(format!("NumPad{}", code - 83)),
        93 => "OemYen",
        94 => "OemRo",
        104 => "KanaMode",
        114 => "Insert",
        115 => "Home",
        116 => "PageUp",
        117 => "Delete",
        119 => "End",
        121 => "PageDown",
        123 => "Left",
        124 => "Right",
        125 => "Down",
        126 => "Up",
        _ => {
            let ch = event
                .charactersByApplyingModifiers(Flags::empty())
                .or_else(|| event.charactersIgnoringModifiers())?
                .to_string()
                .chars()
                .next()?;
            match ch {
                '0'..='9' => return Some(format!("D{ch}")),
                'a'..='z' | 'A'..='Z' => return Some(ch.to_ascii_uppercase().to_string()),
                '\u{f704}'..='\u{f71b}' => return Some(format!("F{}", ch as u32 - 0xf703)),
                ';' | ':' => "Oem1",
                '=' | '+' => "OemPlus",
                ',' | '<' => "OemComma",
                '-' | '_' => "OemMinus",
                '.' | '>' => "OemPeriod",
                '/' | '?' => "Oem2",
                '`' | '~' => "Oem3",
                '[' | '{' => "Oem4",
                '\\' | '|' => "Oem5",
                ']' | '}' => "Oem6",
                '\'' | '"' => "Oem7",
                _ => return None,
            }
        }
    };
    Some(name.into())
}
