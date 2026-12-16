//! NES 2.0 peripheral wiring and continuation from mid-protocol save states.

use yukines_bridge::{BatteryMode, FrameInput, HostSession, LiveConfig, PointerInput};
use yukines_core::input::ControllerMode;
use yukines_core::Emulator;
use yukines_tests::synthetic_rom::{build, Spec};

fn rom(mapper: u16, device: u8) -> Vec<u8> {
    let mut bytes = build(Spec {
        mapper,
        prg_banks16k: if mapper == 188 { 8 } else { 2 },
        nes2: true,
        ..Default::default()
    });
    bytes[15] = device;
    bytes
}

fn emulator(mapper: u16, device: u8) -> Emulator {
    let mut emu = Emulator::new();
    emu.config.auto_save_battery = false;
    emu.config.load_battery_from_disk = false;
    emu.load_rom_from_bytes(&rom(mapper, device), "peripheral.nes").unwrap();
    emu
}

fn strobe(emu: &mut Emulator) {
    emu.bus_mut().cpu_write(0x4016, 1, 0);
    emu.bus_mut().input.process_controller_strobe();
    emu.bus_mut().cpu_write(0x4016, 0, 0);
}

fn read(emu: &mut Emulator, addr: u16, mask: u8) -> u8 {
    emu.bus_mut().cpu_read(addr, 0) & mask
}

fn read_pads(emu: &mut Emulator, addr: u16) -> u8 {
    let data = read(emu, addr, 3);
    for _ in 0..2 {
        emu.bus_mut().input.process_controller_shift();
    }
    data
}

fn restored(source: &Emulator, mapper: u16, device: u8) -> Emulator {
    let mut emu = emulator(mapper, device);
    emu.load_state(&source.save_state().unwrap()).unwrap();
    emu
}

#[test]
fn famicom_four_player_pads_clock_in_parallel_with_independent_ports() {
    for device in [0, 3] {
        let mut emu = emulator(0, device);
        if device == 0 {
            emu.bus_mut().input.controller_mode = ControllerMode::FamicomFourPlayer;
        }
        assert_eq!(emu.bus().input.effective_controller_mode(), ControllerMode::FamicomFourPlayer);
        let pads = [0x55, 0x96, 0xAA, 0x34];
        for (port, buttons) in pads.into_iter().enumerate() {
            emu.bus_mut().input.set_buttons(port, buttons);
        }

        emu.bus_mut().cpu_write(0x4016, 1, 0);
        emu.bus_mut().input.process_controller_strobe();
        for _ in 0..3 {
            assert_eq!(read_pads(&mut emu, 0x4016), 1);
        }
        strobe(&mut emu);
        assert_eq!(read(&mut emu, 0x4016, 3), 1);
        emu.bus_mut().input.process_controller_shift();
        assert_eq!(read(&mut emu, 0x4016, 3), 1, "adjacent reads see the same bits");
        emu = restored(&emu, 0, device);
        for _ in 0..2 {
            emu.bus_mut().input.process_controller_shift();
        }
        for (port, addr) in [0x4016, 0x4017].into_iter().enumerate() {
            let first = usize::from(port == 0);
            for bit in first..8 {
                let expected = (pads[port] >> bit & 1) | (pads[port + 2] >> bit & 1) << 1;
                assert_eq!(read_pads(&mut emu, addr), expected, "port {port} bit {bit}");
            }
            assert_eq!(read_pads(&mut emu, addr), 3);
        }
    }
}

#[test]
fn power_pad_sides_replace_port_two_and_preserve_both_shift_registers() {
    // Buttons 1, 3, 8 and 10, in row-major order from the player's side.
    let buttons = (1 << 0) | (1 << 2) | (1 << 7) | (1 << 9);
    for (device, low, high) in [(0x0B, 0x22, 0xFA), (0x0C, 0x45, 0xF1)] {
        let mut emu = emulator(0, device);
        assert!(emu.bus().input.family_trainer.is_none());
        emu.set_buttons2(1);
        emu.bus_mut().input.set_mat_buttons(buttons);
        emu.bus_mut().cpu_write(0x4016, 1, 0);
        let first = ((low & 1) << 3) | ((high & 1) << 4);
        assert_eq!(read(&mut emu, 0x4017, 0x1F), first);
        assert_eq!(read(&mut emu, 0x4017, 0x1F), first);
        emu.bus_mut().cpu_write(0x4016, 0, 0);
        assert_eq!(read(&mut emu, 0x4017, 0x1F), first);
        emu = restored(&emu, 0, device);

        for bit in 1..8 {
            let expected = ((low >> bit & 1) << 3) | ((high >> bit & 1) << 4);
            assert_eq!(read(&mut emu, 0x4017, 0x1F), expected, "side {device:x}, bit {bit}");
        }
        assert_eq!(read(&mut emu, 0x4017, 0x1F), 0x18);
    }
}

#[test]
fn family_trainer_sides_scan_selected_rows_with_live_columns_and_pad_two() {
    for (device, columns) in [(0x0D, [0x0E, 0x16, 0x1C]), (0x0E, [0x1C, 0x1A, 0x0E])] {
        let mut emu = emulator(0, device);
        assert!(emu.bus().input.power_pad.is_none());
        emu.set_buttons2(1);
        emu.bus_mut().input.set_mat_buttons((1 << 0) | (1 << 5) | (1 << 11));
        strobe(&mut emu);
        for (mask, expected) in [3, 5, 6].into_iter().zip(columns) {
            emu.bus_mut().cpu_write(0x4016, mask, 0);
            assert_eq!(read(&mut emu, 0x4017, 0x1F), expected | 1);
        }
        emu = restored(&emu, 0, device);
        assert_eq!(read(&mut emu, 0x4017, 0x1F), columns[2] | 1);
        emu.bus_mut().cpu_write(0x4016, 7, 0);
        assert_eq!(read(&mut emu, 0x4017, 0x1E), 0x1E);
        emu.bus_mut().cpu_write(0x4016, 0, 0);
        assert_eq!(read(&mut emu, 0x4017, 0x1E), columns[0] & columns[1] & columns[2]);
        emu.bus_mut().input.set_mat_buttons(0);
        assert_eq!(read(&mut emu, 0x4017, 0x1E), 0x1E);
    }
}

fn light_at(emu: &mut Emulator, x: usize, y: usize) {
    emu.bus_mut().ppu.framebuffer[y * 256 + x] = 0xFFFF_FFFF;
    emu.bus_mut().ppu.scanline = (y + 4) as i32;
}

#[test]
fn vs_zapper_latches_light_and_trigger_into_eight_bit_report() {
    let mut emu = emulator(0, 0x07);
    emu.bus_mut().input.set_pointer(0, 40, 50, true);
    light_at(&mut emu, 40, 50);
    emu.bus_mut().cpu_write(0x4016, 1, 0);
    assert_eq!(read(&mut emu, 0x4016, 0x1F), 0);
    assert_eq!(read(&mut emu, 0x4016, 0x1F), 0);
    emu.bus_mut().cpu_write(0x4016, 0, 0);
    for _ in 0..3 {
        assert_eq!(read(&mut emu, 0x4016, 0x1F), 0);
    }
    emu = restored(&emu, 0, 0x07);
    for bit in [0, 1, 0, 1, 1, 0] {
        assert_eq!(read(&mut emu, 0x4016, 0x1F), bit);
    }
    strobe(&mut emu);
    for _ in 0..4 {
        read(&mut emu, 0x4016, 0x1F);
    }
    emu.bus_mut().input.set_pointer(0, -1, -1, false);
    emu.bus_mut().cpu_write(0x4016, 1, 0);
    assert_eq!(read(&mut emu, 0x4016, 0x1F), 0, "held strobe restarts the report");
    emu.bus_mut().cpu_write(0x4016, 0, 0);
    let report = (0..8).fold(0, |bits, bit| bits | (read(&mut emu, 0x4016, 1) << bit));
    assert_eq!(report, 0x10);
}

#[test]
fn famicom_zapper_coexists_with_player_two_and_nes_zapper_replaces_it() {
    let mut emu = emulator(0, 0x08);
    emu.set_buttons2(3);
    emu.bus_mut().input.set_pointer(0, 40, 50, true);
    light_at(&mut emu, 40, 50);
    strobe(&mut emu);
    assert_eq!(read(&mut emu, 0x4017, 0x1F), 0x10);
    emu.bus_mut().input.controller_mode = ControllerMode::Famicom;
    assert_eq!(read(&mut emu, 0x4017, 0x1F), 0x11);
    emu = restored(&emu, 0, 0x08);
    light_at(&mut emu, 40, 50);
    assert_eq!(read(&mut emu, 0x4017, 0x1F), 0x11);
}

#[test]
fn two_zappers_keep_independent_aim_and_trigger_across_ports() {
    let mut emu = emulator(0, 0x09);
    emu.bus_mut().input.set_pointer(0, 40, 50, false);
    emu.bus_mut().input.set_pointer(1, 100, 50, true);
    emu = restored(&emu, 0, 0x09);
    light_at(&mut emu, 40, 50);
    assert_eq!(read(&mut emu, 0x4016, 0x1F), 0);
    assert_eq!(read(&mut emu, 0x4017, 0x1F), 0x18);
    light_at(&mut emu, 100, 50);
    assert_eq!(read(&mut emu, 0x4017, 0x1F), 0x10);
}

#[test]
fn nes_header_arkanoid_uses_unchanged_port_two_protocol() {
    let mut emu = emulator(0, 0x0F);
    emu.bus_mut().input.set_pointer(0, 0, 0, true);
    strobe(&mut emu);
    assert_eq!(read(&mut emu, 0x4017, 0x1F), 0x18);
    emu = restored(&emu, 0, 0x0F);
    let remaining = (0..7).fold(0, |v, _| v << 1 | (read(&mut emu, 0x4017, 0x10) >> 4));
    assert_eq!(remaining, !98u8 & 0x7F);
}

#[test]
fn famicom_vaus_and_double_vaus_keep_button_and_serial_lines_separate() {
    for device in [0x10, 0x11] {
        let mut emu = emulator(0, device);
        emu.bus_mut().input.set_pointer(0, 0, 0, true);
        emu.bus_mut().input.set_pointer(1, 255, 0, true);
        strobe(&mut emu);
        assert_eq!(read(&mut emu, 0x4016, 0x1F), 2);
        assert_eq!(read(&mut emu, 0x4016, 0x1F), 2);
        let first = !156u16 & 0x1FF;
        let second = !484u16 & 0x1FF;
        for bit in (0..9).rev() {
            let expected1 = ((first >> bit & 1) as u8) << 1;
            let expected2 = if device == 0x11 {
                (((second >> bit & 1) as u8) << 4) | 8
            } else {
                0
            };
            assert_eq!(read(&mut emu, 0x4017, 0x1E), expected1 | expected2);
            if bit == 5 {
                emu = restored(&emu, 0, device);
            }
        }
    }
}

#[test]
fn karaoke_microphone_and_buttons_drive_mapper188_without_changing_latch_layout() {
    let mut session = HostSession::new();
    session.load_bytes(&rom(188, 0), "peripheral.nes").unwrap();
    for (pad, mic, expected) in [(0, false, 3), (1, false, 2), (2, true, 5), (3, true, 4)] {
        session.apply_input(&FrameInput {
            pad: [pad, 0, 0, 0],
            mic_active: mic,
            ..FrameInput::default()
        }).unwrap();
        let mut emu = emulator(188, 0);
        emu.load_state(&session.save_state().unwrap()).unwrap();
        emu.bus_mut().open_bus = 0xA8;
        assert_eq!(read(&mut emu, 0x6000, 0xFF), 0xA8 | expected);
        assert_eq!(read(&mut emu, 0x7FFF, 0xFF), 0xA8 | expected);
        emu.bus_mut().cpu_write(0x8000, 0x12, 0);
        let saved = emu.save_state().unwrap();
        let legacy = saved.windows(4).rposition(|bytes| bytes == b"INP1").unwrap();
        let mut old = emulator(188, 0);
        old.load_state(&saved[..legacy]).unwrap();
        let bank_byte = old.cart().data.prg[2 * 16384];
        assert_eq!(old.bus_mut().cpu_read(0x8000, 0), bank_byte);
        assert_eq!(read(&mut old, 0x6000, 7), expected & 3);
    }
}

#[test]
fn bridge_applies_automatic_adapter_and_independent_second_pointer() {
    let mut session = HostSession::new();
    session.load_bytes(&rom(0, 3), "peripheral.nes").unwrap();
    assert_eq!(session.controller_mode(), ControllerMode::FamicomFourPlayer);
    session.load_bytes(&rom(0, 0x09), "peripheral.nes").unwrap();
    assert!(session.has_dual_pointers());
    session.apply_input(&FrameInput {
        pointer2: PointerInput { x: 100, y: 50, trigger: true },
        ..FrameInput::default()
    }).unwrap();
    let mut emu = emulator(0, 0x09);
    emu.load_state(&session.save_state().unwrap()).unwrap();
    light_at(&mut emu, 100, 50);
    assert_eq!(read(&mut emu, 0x4016, 0x1F), 8);
    assert_eq!(read(&mut emu, 0x4017, 0x1F), 0x10);

    session.load_bytes(&rom(0, 0), "peripheral.nes").unwrap();
    session.set_live_config(LiveConfig {
        controller_mode: ControllerMode::FamicomFourPlayer,
        ..LiveConfig::default()
    }).unwrap();
    assert_eq!(session.controller_mode(), ControllerMode::FamicomFourPlayer);
}

#[test]
fn datach_host_transfer_survives_save_and_restore_during_barcode_delivery() {
    let mut session = HostSession::new();
    session.set_battery_mode(BatteryMode::HostManaged);
    assert!(!session.has_barcode_reader());
    assert!(!session.set_barcode("96385074"));
    for mapper in [0, 16] {
        session.load_bytes(&rom(mapper, 0), "peripheral.nes").unwrap();
        assert!(!session.has_barcode_reader());
        assert!(!session.set_barcode("96385074"));
    }
    session.load_bytes(&rom(157, 0), "peripheral.nes").unwrap();
    assert!(session.has_barcode_reader());
    for (code, transfer_bits) in [("96385074", 131), ("4006381333931", 159)] {
        assert!(session.set_barcode(code));
        let state = session.save_state().unwrap();
        for bad in ["", "1234567", "12345678901234", "96385x74", "1234567\0"] {
            assert!(!session.set_barcode(bad));
            assert_eq!(session.save_state().unwrap(), state);
        }
        session.load_state(&state).unwrap();
        let mut emu = emulator(157, 0);
        emu.load_state(&session.save_state().unwrap()).unwrap();
        for bit in 0..=transfer_bits {
            for _ in 0..1000 {
                emu.bus_mut().tick_cart();
            }
            let signal = read(&mut emu, 0x6000, 8);
            match bit {
                0..=31 => assert_eq!(signal, 8, "leading quiet zone, cell {bit}"),
                32 | 34 => assert_eq!(signal, 0, "left guard bar"),
                33 => assert_eq!(signal, 8, "left guard space"),
                end if end == transfer_bits => assert_eq!(signal, 0, "end of transfer"),
                _ => {}
            }
            if bit == 32 {
                let tracked = emu.save_state().unwrap();
                session.load_state(&tracked).unwrap();
                emu = emulator(157, 0);
                emu.load_state(&session.save_state().unwrap()).unwrap();
            }
        }
    }
}

#[test]
fn light_gun_status_follows_wiring_and_explicit_pad_override() {
    use yukines_bridge::{BootConfig, PortDevice};
    let mut host = HostSession::new();
    assert!(!host.has_light_gun());
    for (device, gun) in [(7, true), (8, true), (9, true), (10, true), (0x2f, true),
                          (0x10, false), (0x17, false), (0, false)] {
        host.load_bytes(&rom(0, device), "aim.nes").unwrap();
        assert_eq!(host.has_light_gun(), gun, "device {device:#04x}");
    }
    host.set_boot_config(BootConfig {
        port2_device: PortDevice::NesController,
        ..BootConfig::default()
    });
    host.load_bytes(&rom(0, 8), "aim.nes").unwrap();
    assert!(!host.has_light_gun());
    host.set_boot_config(BootConfig {
        port1_device: PortDevice::Zapper,
        ..BootConfig::default()
    });
    host.load_bytes(&rom(0, 0), "aim.nes").unwrap();
    assert!(host.has_light_gun());
    host.unload();
    assert!(!host.has_light_gun());
}
