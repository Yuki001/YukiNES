use super::{
    clock, emulator, keys, read, restore, rom, serial, write, BootConfig, Emulator,
    ExpansionDevice, FrameInput, HostSession, Key, PortDevice,
};
use yukines_bridge::MouseKind;

const SUBOR: u8 = 0x40;
const BBK: u8 = 0x46;
const HALF: u32 = 70;

fn out(device: u8, data: bool, read_data: bool) -> u8 {
    let value = u8::from(data) | (u8::from(read_data) << 2);
    if device == BBK {
        value ^ 5
    } else {
        value
    }
}

fn send(e: &mut Emulator, device: u8, byte: u8, bad_parity: bool) {
    let parity = (byte.count_ones() & 1 == 0) ^ bad_parity;
    let word = 0x400 | (u16::from(parity) << 9) | u16::from(byte) << 1;
    for bit in 0..11 {
        write(e, out(device, word & (1 << bit) != 0, false));
        clock(e, HALF - 1);
        assert_eq!(read(e, 1, 1), 1);
        clock(e, 1);
        assert_eq!(read(e, 1, 1), 0);
        clock(e, HALF);
        assert_eq!(read(e, 1, 1), 1);
    }
    write(e, out(device, true, true));
    assert_eq!(read(e, 1, 1), 1, "device should pull DATA low for ACK");
    clock(e, 2 * HALF);
    assert_eq!(read(e, 1, 1), 0);
}

fn reply_byte(e: &mut Emulator, device: u8, save_bit: Option<usize>) -> u8 {
    clock(e, 2 * HALF);
    let mut word = 0u16;
    for bit in 0..11 {
        write(e, out(device, true, false));
        clock(e, HALF);
        assert_eq!(read(e, 1, 1), 0);
        write(e, out(device, true, true));
        let data = read(e, 1, 1) ^ 1;
        let part = if Some(bit) == save_bit { 23 } else { 0 };
        if part != 0 {
            clock(e, part);
            *e = restore(e, device);
        }
        assert_eq!(read(e, 1, 1), data ^ 1, "reads must not clock the wire");
        word |= u16::from(data) << bit;
        clock(e, HALF - part);
    }
    assert_eq!(word & 0x401, 0x400);
    assert_eq!((word & 0x3fe).count_ones() & 1, 1);
    (word >> 1) as u8
}

fn reply<const N: usize>(e: &mut Emulator, device: u8) -> [u8; N] {
    std::array::from_fn(|_| reply_byte(e, device, None))
}

#[test]
fn automatic_peripherals_follow_the_header_across_reset_and_manual_reconnection() {
    use ExpansionDevice::SuborKeyboard;
    use MouseKind::{BbkPs2, Snes, SuborPs2, Yuxing};
    for (id, ports, keyboard) in [
        (SUBOR, [None, Some(SuborPs2)], Some(SuborKeyboard)),
        (BBK, [None, Some(BbkPs2)], Some(SuborKeyboard)),
        (0x43, [Some(Yuxing), None], None),
        (0x44, [Some(Yuxing), None], Some(SuborKeyboard)),
        (0x48, [None, Some(Snes)], None),
    ] {
        let mut host = HostSession::new();
        host.load_bytes(&rom(id), "serial.nes").unwrap();
        for _ in 0..2 {
            assert!(host.has_mouse());
            assert_eq!(host.keyboard_device(), keyboard);
            assert_eq!(host.mouse_ports(), ports);
            assert!(host.expansion_matches_config());
            host.reset().unwrap();
        }
        let mut manual = BootConfig {
            port1_device: PortDevice::NesController,
            port2_device: PortDevice::SnesController,
            ..BootConfig::default()
        };
        host.set_boot_config(manual.clone());
        host.reconnect_devices();
        assert_eq!(host.mouse_ports(), [None; 2]);
        assert_eq!(host.snes_ports(), [false, true]);
        assert!(!host.has_mouse());
        assert_eq!(host.keyboard_device(), keyboard);

        manual.port1_device = PortDevice::StandardPad;
        manual.port2_device = PortDevice::StandardPad;
        manual.expansion_device = ExpansionDevice::None;
        host.set_boot_config(manual);
        host.reconnect_devices();
        assert!(host.expansion_matches_config());
        assert_eq!(host.mouse_ports(), ports);
        assert!(!host.has_keyboard());
        host.set_boot_config(BootConfig::default());
        host.reconnect_devices();
        assert_eq!(host.keyboard_device(), keyboard);
        assert_eq!(host.mouse_ports(), ports);
    }
}

#[test]
fn ps2_adapters_clock_commands_and_rotate_motion_with_distinct_polarities() {
    for device in [SUBOR, BBK] {
        let mut e = emulator(device);
        send(&mut e, device, 0xff, false);
        assert_eq!(reply(&mut e, device), [0xfa, 0xaa, 0]);
        send(&mut e, device, 0xf0, false);
        assert_eq!(reply(&mut e, device), [0xfa]);
        send(&mut e, device, 0xf2, true);
        assert_eq!(reply(&mut e, device), [0xfe]);
        send(&mut e, device, 0xf2, false);
        assert_eq!(reply(&mut e, device), [0xfa, 0]);

        e.bus_mut().input.set_mouse(7, 11, true, false);
        send(&mut e, device, 0xeb, false);
        let report = if device == BBK {
            [0xfa, 0x2c, 11, 249]
        } else {
            [0xfa, 0x1a, 245, 7]
        };
        for (index, expected) in report.into_iter().enumerate() {
            assert_eq!(reply_byte(&mut e, device, Some(3 + index)), expected);
        }
        e.bus_mut().input.set_mouse(-12, -31, false, true);
        send(&mut e, device, 0xeb, false);
        let report = if device == BBK {
            [0xfa, 0x19, 225, 12]
        } else {
            [0xfa, 0x29, 31, 244]
        };
        assert_eq!(reply(&mut e, device), report);
        send(&mut e, device, 0xeb, false);
        assert_eq!(reply(&mut e, device), [0xfa, 9, 0, 0]);
    }
}

#[test]
fn repeated_read_requests_preserve_motion_until_the_last_byte_is_sent() {
    for device in [SUBOR, BBK] {
        let mut e = emulator(device);
        e.bus_mut().input.set_mouse(300, 0, false, false);
        send(&mut e, device, 0xeb, false);
        // Some drivers transmit a second request instead of receiving the first packet.
        send(&mut e, device, 0xeb, false);
        assert_eq!(reply_byte(&mut e, device, None), 0xfa);
        e.bus_mut().input.set_mouse(5, 0, false, false);
        e = restore(&e, device);
        let packet = if device == BBK {
            [0x28, 0, 1]
        } else {
            [8, 0, 255]
        };
        assert_eq!(reply(&mut e, device), packet);
        send(&mut e, device, 0xeb, false);
        let packet = if device == BBK {
            [0xfa, 0x28, 0, 206]
        } else {
            [0xfa, 8, 0, 50]
        };
        assert_eq!(reply(&mut e, device), packet);
    }
}

#[test]
fn ps2_receive_state_resumes_mid_command_with_keyboard_data_on_neighboring_bits() {
    for device in [SUBOR, BBK] {
        let mut e = emulator(device);
        e.bus_mut().input.set_keyboard(keys(&[Key::Num4]));
        e.bus_mut().input.set_mouse(2, -3, false, false);
        // 0xEB with odd parity. Restore in a low clock half-period.
        for bit in 0..11 {
            let data = 0x7d6 & (1 << bit) != 0;
            write(&mut e, out(device, data, false));
            clock(&mut e, 83);
            if bit == 4 {
                e = restore(&e, device);
            }
            assert_eq!(read(&mut e, 1, 1), 0);
            clock(&mut e, 57);
        }
        clock(&mut e, 2 * HALF);
        assert_eq!(reply_byte(&mut e, device, None), 0xfa);
        write(&mut e, 5);
        assert_eq!(read(&mut e, 1, 0x1e), 0x1c);
        write(&mut e, out(device, true, false));
        let expected = if device == BBK {
            [0x38, 253, 254]
        } else {
            [8, 3, 2]
        };
        assert_eq!(reply(&mut e, device), expected);
    }
}

#[test]
fn second_port_snes_mouse_keeps_primary_pad_and_serial_position() {
    let mut host = HostSession::new();
    host.load_bytes(&rom(0x48), "mouse.nes").unwrap();
    host.apply_input(&FrameInput {
        pad: [1, 0, 0, 0],
        mouse_dx: 4,
        mouse_dy: -5,
        mouse_left: true,
        ..FrameInput::default()
    })
    .unwrap();
    let mut e = emulator(0x48);
    e.load_state(&host.save_state().unwrap()).unwrap();
    write(&mut e, 1);
    clock(&mut e, 2); // Keep the strobe high through the next APU GET cycle.
    write(&mut e, 0);
    assert_eq!(read(&mut e, 0, 1), 1);
    let high = serial(&mut e, 1, 0, 11);
    e = restore(&e, 0x48);
    assert_eq!((high << 21) | serial(&mut e, 1, 0, 21), 0x0041_8504);
    assert_eq!(read(&mut e, 1, 1), 1);
    write(&mut e, 1);
    read(&mut e, 1, 1);
    write(&mut e, 0);
    assert_eq!(serial(&mut e, 1, 0, 16), 0x51);
}

#[test]
fn yuxing_port_one_remains_clocked_with_and_without_the_subor_keyboard() {
    for device in [0x43, 0x44] {
        let mut e = emulator(device);
        e.bus_mut().input.set_keyboard(keys(&[Key::Num4]));
        e.bus_mut().input.set_mouse(3, 4, true, false);
        write(&mut e, 5);
        assert_eq!(read(&mut e, 1, 0x1e), if device == 0x44 { 0x1c } else { 0 });
        let mut packet = 0;
        for i in 0..28 {
            write(&mut e, 0);
            write(&mut e, 1);
            if i == 13 {
                e = restore(&e, device);
            }
            let bit = read(&mut e, 0, 1);
            assert_eq!(bit, read(&mut e, 0, 1));
            packet = (packet << 1) | u32::from(bit);
        }
        let encode = |byte: u8| 0x100 | (u32::from(!byte & 0x7f) << 1);
        assert_eq!(
            packet,
            (encode(0x60) << 19) | (encode(4) << 10) | (encode(3) << 1)
        );
    }
}

#[test]
fn known_database_entries_keep_the_full_device_byte() {
    use yukines_core::rom::header_db::lookup_header;
    for (crc, device) in [
        (0xc043a8df, SUBOR),
        (0x6085fee8, 0x43),
        (0xcb7aa37a, 0x44),
        (0x0149bf3b, BBK),
        (0x30f7ed38, 0x48),
    ] {
        let header = lookup_header(crc).unwrap();
        assert_eq!(header[15], device);
        let mut image = rom(0);
        image[15] = header[15];
        let mut host = HostSession::new();
        host.load_bytes(&image, "header.nes").unwrap();
        assert!(host.has_mouse());
        assert!(host.expansion_matches_config());
    }
}
