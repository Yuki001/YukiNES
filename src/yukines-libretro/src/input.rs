use yukines_bridge::{ExpansionDevice, FrameInput, MediaKind, PointerInput};

use crate::core::{format_fds_side, format_nsf_osd, LibretroCore};
use crate::sys::*;

pub fn is_snes_port(core: &LibretroCore, port: usize) -> bool {
    if port >= 2 {
        return false;
    }
    if core.loaded {
        core.session.snes_ports()[port]
    } else {
        core.ports[port] == RETRO_DEVICE_SNES_JOYPAD
    }
}

pub fn poll(core: &mut LibretroCore) -> FrameInput {
    let callbacks = core.callbacks;
    if let Some(poll) = callbacks.input_poll {
        unsafe { poll() };
    }
    let mut input = FrameInput::default();
    if core.session.keyboard_device().is_some() {
        input.keyboard = keyboard(callbacks.input_state);
    }
    if core.session.has_mouse() {
        let mouse = |id| state(callbacks.input_state, 0, RETRO_DEVICE_MOUSE, 0, id);
        input.mouse_dx = i32::from(mouse(0));
        input.mouse_dy = i32::from(mouse(1));
        input.mouse_left = mouse(2) != 0;
        input.mouse_right = mouse(3) != 0;
    }
    let is_nsf = core.session.media_kind() == MediaKind::Nsf;
    if is_nsf {
        handle_nsf_shortcuts(core, callbacks.input_state);
        core.frame_counter = core.frame_counter.wrapping_add(1);
        return input;
    }

    for port in 0..4u32 {
        let idx = port as usize;
        if is_snes_port(core, idx) {
            let (pad, extra) = snes_joypad(core, port);
            input.pad[idx] = pad;
            input.snes_extra[idx] = extra;
        } else {
            input.pad[idx] = joypad(core, port);
        }
    }

    let primary_port = if core.session.has_dual_pointers() {
        input.pointer2 = pointer(core, 1);
        Some(0)
    } else {
        core.ports
            .iter()
            .position(|&device| device == RETRO_DEVICE_LIGHTGUN)
            .or_else(|| core.ports.iter().position(|&device| device == RETRO_DEVICE_POINTER))
    };
    if let Some(port) = primary_port {
        let primary = pointer(core, port);
        input.pointer_x = primary.x;
        input.pointer_y = primary.y;
        input.pointer_trigger = primary.trigger;
        if core.ports[port] == RETRO_DEVICE_LIGHTGUN
            && core.session.expansion_device() == Some(ExpansionDevice::CityPatrolmanLightgun)
        {
            input.mouse_right = state(
                callbacks.input_state,
                port as u32,
                RETRO_DEVICE_LIGHTGUN,
                0,
                RETRO_DEVICE_ID_LIGHTGUN_RELOAD,
            ) != 0;
        }
    }

    let p1_snes = is_snes_port(core, 0);
    input.mic_active = pressed(callbacks.input_state, 0, RETRO_DEVICE_ID_JOYPAD_L3);
    if !p1_snes && pressed(callbacks.input_state, 0, RETRO_DEVICE_ID_JOYPAD_R3) {
        input.pad[0] |= 0x04;
    }
    if !p1_snes {
        handle_media_shortcuts(core, callbacks.input_state);
    } else {
        core.fds_shortcuts = 0;
    }
    core.frame_counter = core.frame_counter.wrapping_add(1);
    input
}

/// RETROK uses ASCII for printable keys and contiguous groups for the keypad,
/// navigation keys, function keys and modifiers.
#[rustfmt::skip]
fn keyboard(input: retro_input_state_t) -> yukines_bridge::KeyboardState {
    use yukines_bridge::Key::*;
    let mut keys = yukines_bridge::KeyboardState::default();
    let mut poll = |id, key| keys.set(key, state(input, 0, RETRO_DEVICE_KEYBOARD, 0, id) != 0);
    for (id, key) in [
        (8, Backspace), (9, Tab), (13, Enter), (19, Pause), (27, Esc), (32, Space),
        (39, Apostrophe), (44, Comma), (45, Minus), (46, Dot), (47, Slash),
        (59, Semicolon), (61, Equal), (91, LeftBracket), (92, Backslash),
        (93, RightBracket), (96, Grave), (127, Delete), (300, NumLock), (301, CapsLock),
        (302, ScrollLock), (311, LeftMeta), (312, RightMeta), (316, PrintScreen), (319, Menu),
    ] {
        poll(id, key);
    }
    let groups: &[(u32, &[yukines_bridge::Key])] = &[
        (48, &[Num0, Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9]),
        (97, &[A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z]),
        (256, &[Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6,
            Numpad7, Numpad8, Numpad9, NumpadDot, NumpadDivide, NumpadMultiply,
            NumpadMinus, NumpadPlus, NumpadEnter]),
        (273, &[Up, Down, Right, Left, Insert, Home, End, PageUp, PageDown]),
        (282, &[F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12]),
        (303, &[RightShift, LeftShift, RightCtrl, LeftCtrl, RightAlt, LeftAlt]),
    ];
    for &(base, group) in groups {
        for (index, &key) in group.iter().enumerate() {
            poll(base + index as u32, key);
        }
    }
    keys
}

fn pointer(core: &LibretroCore, port: usize) -> PointerInput {
    let device = core.ports[port];
    let input = core.callbacks.input_state;
    let port = port as u32;
    let mut pointer = PointerInput::default();
    if device == RETRO_DEVICE_LIGHTGUN {
        let offscreen = state(
            input,
            port,
            RETRO_DEVICE_LIGHTGUN,
            0,
            RETRO_DEVICE_ID_LIGHTGUN_IS_OFFSCREEN,
        ) != 0;
        if !offscreen {
            let x = state(
                input,
                port,
                RETRO_DEVICE_LIGHTGUN,
                0,
                RETRO_DEVICE_ID_LIGHTGUN_SCREEN_X,
            );
            let y = state(
                input,
                port,
                RETRO_DEVICE_LIGHTGUN,
                0,
                RETRO_DEVICE_ID_LIGHTGUN_SCREEN_Y,
            );
            if x != i16::MIN && y != i16::MIN {
                // Zapper samples the PPU's 256×240 coordinate space in both modes.
                let (left, right, top, bottom) = core.overscan_edges(256, 240);
                pointer.x = normalize(x, 256 - left - right) + left as i32;
                pointer.y = normalize(y, 240 - top - bottom) + top as i32;
            }
        }
        pointer.trigger = state(
            input,
            port,
            RETRO_DEVICE_LIGHTGUN,
            0,
            RETRO_DEVICE_ID_LIGHTGUN_TRIGGER,
        ) != 0;
    } else if device == RETRO_DEVICE_POINTER {
        let x = state(
            input,
            port,
            RETRO_DEVICE_POINTER,
            0,
            RETRO_DEVICE_ID_POINTER_X,
        );
        pointer.x = normalize(x, 256);
        pointer.y = 0;
        pointer.trigger = state(
            input,
            port,
            RETRO_DEVICE_POINTER,
            0,
            RETRO_DEVICE_ID_POINTER_PRESSED,
        ) != 0;
    }

    pointer
}

fn joypad(core: &LibretroCore, port: u32) -> u8 {
    let input = core.callbacks.input_state;
    let mut buttons = 0u8;
    for (retro_id, nes_bit) in [
        (RETRO_DEVICE_ID_JOYPAD_A, 0x01),
        (RETRO_DEVICE_ID_JOYPAD_B, 0x02),
        (RETRO_DEVICE_ID_JOYPAD_SELECT, 0x04),
        (RETRO_DEVICE_ID_JOYPAD_START, 0x08),
        (RETRO_DEVICE_ID_JOYPAD_UP, 0x10),
        (RETRO_DEVICE_ID_JOYPAD_DOWN, 0x20),
        (RETRO_DEVICE_ID_JOYPAD_LEFT, 0x40),
        (RETRO_DEVICE_ID_JOYPAD_RIGHT, 0x80),
    ] {
        if pressed(input, port, retro_id) {
            buttons |= nes_bit;
        }
    }
    let turbo_active =
        core.frame_counter % (core.options.turbo_period * 2) < core.options.turbo_period;
    if turbo_active && pressed(input, port, RETRO_DEVICE_ID_JOYPAD_X) {
        buttons |= 0x01;
    }
    if turbo_active && pressed(input, port, RETRO_DEVICE_ID_JOYPAD_Y) {
        buttons |= 0x02;
    }
    if !core.options.allow_opposite_directions {
        for mask in [0x30u8, 0xC0u8] {
            if buttons & mask == mask {
                buttons &= !mask;
            }
        }
    }
    buttons
}

fn snes_joypad(core: &LibretroCore, port: u32) -> (u8, u8) {
    let input = core.callbacks.input_state;
    let mut buttons = 0u8;
    // SNES low byte shift order: B, Y, Select, Start, Up, Down, Left, Right.
    for (retro_id, bit) in [
        (RETRO_DEVICE_ID_JOYPAD_B, 0x01),
        (RETRO_DEVICE_ID_JOYPAD_Y, 0x02),
        (RETRO_DEVICE_ID_JOYPAD_SELECT, 0x04),
        (RETRO_DEVICE_ID_JOYPAD_START, 0x08),
        (RETRO_DEVICE_ID_JOYPAD_UP, 0x10),
        (RETRO_DEVICE_ID_JOYPAD_DOWN, 0x20),
        (RETRO_DEVICE_ID_JOYPAD_LEFT, 0x40),
        (RETRO_DEVICE_ID_JOYPAD_RIGHT, 0x80),
    ] {
        if pressed(input, port, retro_id) {
            buttons |= bit;
        }
    }
    if !core.options.allow_opposite_directions {
        for mask in [0x30u8, 0xC0u8] {
            if buttons & mask == mask {
                buttons &= !mask;
            }
        }
    }
    // SNES high nibble shift order: A, X, L, R.
    let mut extra = 0u8;
    for (retro_id, bit) in [
        (RETRO_DEVICE_ID_JOYPAD_A, 0x01),
        (RETRO_DEVICE_ID_JOYPAD_X, 0x02),
        (RETRO_DEVICE_ID_JOYPAD_L, 0x04),
        (RETRO_DEVICE_ID_JOYPAD_R, 0x08),
    ] {
        if pressed(input, port, retro_id) {
            extra |= bit;
        }
    }
    (buttons, extra)
}

fn handle_nsf_shortcuts(core: &mut LibretroCore, input: retro_input_state_t) {
    let mut current = 0u8;
    if pressed(input, 0, RETRO_DEVICE_ID_JOYPAD_L) || pressed(input, 0, RETRO_DEVICE_ID_JOYPAD_LEFT)
    {
        current |= 1;
    }
    if pressed(input, 0, RETRO_DEVICE_ID_JOYPAD_R)
        || pressed(input, 0, RETRO_DEVICE_ID_JOYPAD_RIGHT)
    {
        current |= 2;
    }
    if pressed(input, 0, RETRO_DEVICE_ID_JOYPAD_START) {
        current |= 4;
    }
    let newly_pressed = current & !core.nsf_shortcuts;
    core.nsf_shortcuts = current;
    if newly_pressed == 0 {
        return;
    }
    let Some(info) = core.session.nsf_info() else {
        return;
    };
    let total = info.total_songs.max(1);
    let target = if newly_pressed & 4 != 0 {
        info.current_song
    } else if newly_pressed & 2 != 0 {
        if info.current_song >= total {
            1
        } else {
            info.current_song + 1
        }
    } else if newly_pressed & 1 != 0 {
        if info.current_song <= 1 {
            total
        } else {
            info.current_song - 1
        }
    } else {
        return;
    };
    if core.session.nsf_select_song(target).is_ok() {
        if let Some(updated) = core.session.nsf_info() {
            core.queue_info(format_nsf_osd(&updated));
        }
    }
}

fn handle_media_shortcuts(core: &mut LibretroCore, input: retro_input_state_t) {
    let mut current = 0u8;
    let is_fds = core.session.fds_status().is_some();
    let is_vs = core.session.is_vs_system();
    let is_pc10 = core.session.playchoice_seconds().is_some();
    if is_fds {
        if pressed(input, 0, RETRO_DEVICE_ID_JOYPAD_L) {
            current |= 1;
        }
        if pressed(input, 0, RETRO_DEVICE_ID_JOYPAD_R) {
            current |= 2;
        }
        if pressed(input, 0, RETRO_DEVICE_ID_JOYPAD_L2) {
            current |= 4;
        }
    } else if is_vs || is_pc10 {
        if pressed(input, 0, RETRO_DEVICE_ID_JOYPAD_L) {
            current |= 8;
        }
        if pressed(input, 0, RETRO_DEVICE_ID_JOYPAD_R) {
            current |= 16;
        }
        if pressed(input, 0, RETRO_DEVICE_ID_JOYPAD_R2) {
            current |= 32;
        }
    }
    let newly_pressed = current & !core.fds_shortcuts;
    core.fds_shortcuts = current;
    if newly_pressed == 0 {
        return;
    }

    if let Some(status) = core.session.fds_status() {
        let active_side = if status.pending_side >= 0 {
            status.pending_side as usize
        } else {
            status.current_side.max(0) as usize
        };
        if newly_pressed & 1 != 0 {
            let side = (active_side + 1) % status.side_count.max(1);
            if core.session.fds_change_disk(side as i32).is_ok() {
                core.selected_disk = Some(side as u32);
                core.disk_ejected = false;
                core.queue_info(format_fds_side(side));
            }
        }
        if newly_pressed & 2 != 0 {
            let side =
                (active_side + status.side_count.saturating_sub(1)) % status.side_count.max(1);
            if core.session.fds_change_disk(side as i32).is_ok() {
                core.selected_disk = Some(side as u32);
                core.disk_ejected = false;
                core.queue_info(format_fds_side(side));
            }
        }
        if newly_pressed & 4 != 0 {
            let ejected = crate::disk::is_ejected(core);
            if ejected && core.selected_disk.is_none() {
                core.selected_disk = Some(0);
            }
            if crate::disk::apply_eject_state(core, !ejected) {
                let msg = if !ejected {
                    "FDS: Disk Ejected".to_string()
                } else {
                    format_fds_side(core.selected_disk.unwrap_or(0) as usize)
                };
                core.queue_info(msg);
            }
        }
    } else if is_vs || is_pc10 {
        if newly_pressed & 8 != 0 {
            core.session.insert_vs_coin(0);
        }
        if newly_pressed & 16 != 0 && is_vs {
            core.session.insert_vs_coin(1);
        }
        if newly_pressed & 32 != 0 && is_vs {
            core.session.press_vs_service_button();
        }
    }
}

fn pressed(input: retro_input_state_t, port: u32, id: u32) -> bool {
    state(input, port, RETRO_DEVICE_JOYPAD, 0, id) != 0
}

fn state(input: retro_input_state_t, port: u32, device: u32, index: u32, id: u32) -> i16 {
    input.map_or(0, |input| unsafe { input(port, device, index, id) })
}

fn normalize(value: i16, size: u32) -> i32 {
    ((i32::from(value) + 32768) * (size.saturating_sub(1) as i32) / 65535)
        .clamp(0, size.saturating_sub(1) as i32)
}
