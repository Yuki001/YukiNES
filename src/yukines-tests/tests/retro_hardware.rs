//! End-to-end synthetic cartridge, peripheral and pass-through probes.
use yukines_core::{ppu::Palette, rom::ConsoleKind, vt::vt1682::Adpcm, Emulator};
use yukines_tests::{
    synthetic_rom::{build, Spec},
    TempDirGuard,
};

fn image(mapper: u16, device: u8) -> Vec<u8> {
    let mut rom = build(Spec {
        mapper,
        prg_banks16k: 2,
        chr_banks8k: 0,
        ..Spec::default()
    });
    rom[15] = device;
    rom[16..19].copy_from_slice(&[0x4c, 0, 0x80]);
    rom[16 + 32762..].copy_from_slice(&[0, 128, 0, 128, 0, 128]);
    rom
}
fn load(rom: &[u8]) -> Emulator {
    let mut e = Emulator::new();
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.load_rom_from_bytes(rom, "retro.nes").unwrap();
    e
}
fn write(e: &mut Emulator, a: u16, v: u8) {
    e.bus_mut().cpu_write(a, v, 0);
}
fn read(e: &mut Emulator, a: u16) -> u8 {
    e.bus_mut().cpu_read(a, 0)
}
fn ppu_addr(e: &mut Emulator, a: u16) {
    for v in a.to_be_bytes() {
        write(e, 0x2006, v);
    }
    e.bus_mut().ppu.commit_pending_v();
}
fn vram(e: &mut Emulator, a: u16, bytes: &[u8]) {
    ppu_addr(e, a);
    for &v in bytes {
        write(e, 0x2007, v);
    }
}
fn latch(e: &mut Emulator) {
    write(e, 0x4016, 1);
    write(e, 0x4016, 0);
}
fn bits(e: &mut Emulator, a: u16, n: u8) -> u16 {
    (0..n).fold(0, |v, i| v | (u16::from(read(e, a) & 1) << i))
}

#[test]
fn mapper405_declarative_banking() {
    yukines_tests::nes2_spec::assert_case_passes(
        "extended/um6578.json",
        "m405_independent_4k_prg_and_extra_ram",
    );
}

#[test]
fn um6578_pad_dma_does_not_cancel_lag() {
    let mut e = load(&image(405, 0));
    e.set_buttons1(1);
    e.bus_mut().input.controller1.latch_shift();
    for (i, v) in [0x16, 0x40, 0, 0x50, 1, 0].into_iter().enumerate() {
        write(&mut e, 0x404a + i as u16, v);
    }
    write(&mut e, 0x4048, 0xe0);
    e.bus_mut().tick_cart();
    e.bus_mut().tick_cart();
    assert_eq!(read(&mut e, 0x5000) & 1, 1);
    assert_eq!(read(&mut e, 0x5001) & 1, 0);
    e.step_frame();
    assert_eq!(e.lag_count(), 1);
}

#[test]
fn um6578_timer_dma_and_upper_ram_resume_in_fresh_machine() {
    let rom = image(405, 0);
    let mut e = load(&rom);
    assert_eq!(e.cart().data.console_kind, ConsoleKind::Um6578);
    assert_eq!(e.bus().ram_len(), 8192);
    write(&mut e, 0x1ffe, 0x42);
    write(&mut e, 0x1fff, 0x99);
    assert_ne!(read(&mut e, 0x7fe), 0x42);
    for (i, v) in [0xfe, 0x1f, 0, 0x50, 1, 0].into_iter().enumerate() {
        write(&mut e, 0x404a + i as u16, v);
    }
    write(&mut e, 0x4048, 0xe0);
    write(&mut e, 0x4032, 0);
    write(&mut e, 0x4035, 1);
    write(&mut e, 0x4034, 0x80);
    e.bus_mut().tick_cart();
    assert_eq!(read(&mut e, 0x5000), 0x42);
    assert_eq!(read(&mut e, 0x4048), 0xe0);
    assert!(!e.cart().irq_line());
    let mut next = load(&rom);
    next.load_state(&e.save_state().unwrap()).unwrap();
    next.bus_mut().tick_cart();
    assert_eq!(read(&mut next, 0x5001), 0x99);
    assert_eq!(read(&mut next, 0x4048), 0x60);
    assert_eq!(read(&mut next, 0x404a), 0xfe);
    assert!(next.cart().irq_line());
    write(&mut next, 0x4032, 128);
    assert!(!next.cart().irq_line());
}

#[test]
fn um6578_fetches_plane_three_from_external_memory_and_uses_word_palette() {
    let mut rom = image(405, 0);
    rom[7] |= 3;
    rom[13] = 11;
    let mut e = load(&rom);
    write(&mut e, 0x4031, 0x65);
    write(&mut e, 0x4031, 0x76);
    write(&mut e, 0x2008, 0x81);
    write(&mut e, 0x2078, 0x2a);
    vram(&mut e, 0x2000, &[1, 0xc8].repeat(1024));
    vram(&mut e, 0x8018, &[255; 8]);
    ppu_addr(&mut e, 0);
    write(&mut e, 0x2001, 0x0a);
    e.step_frame();
    e.step_frame();
    assert_eq!(e.bus().ppu.raw_pixels[256 * 10 + 20], 0x2a);
    let state = e.save_state().unwrap();
    let mut other = load(&rom);
    other.load_state(&state).unwrap();
    other.step_frame();
    assert_eq!(other.bus().ppu.raw_pixels[256 * 10 + 20], 0x2a);
}

#[test]
fn vt1682_packed_stream_has_independent_saturating_predictors() {
    let mut a = Adpcm::default();
    assert_eq!(a.decode(3), 4);
    assert_eq!(a.state(), (4, 4));
    assert_eq!(a.decode(7), -6);
    let (s, i) = a.state();
    let mut b = Adpcm::from_state(s, i);
    let packet = [0x1b, 0x89, 0x0c, 0x52, 0x19, 0x7a, 0x12, 0xff];
    for (i, sample) in b.decode_packet(packet).into_iter().enumerate() {
        assert_eq!(
            sample,
            a.decode((u64::from_le_bytes(packet) >> (i * 3)) as u8)
        );
    }
    assert_eq!(Adpcm::from_state(127, 255).decode(3), 127);
    assert_eq!(Adpcm::from_state(128, 20).decode(7), -128);
}

#[test]
fn playchoice_freezes_without_credit_and_restores_time_and_rgb() {
    let mut rom = image(0, 0);
    rom[7] |= 2;
    let mut e = load(&rom);
    let frame = e.frame_count();
    let pc = e.save_state().unwrap();
    e.step_cpu();
    e.step_frame();
    assert_eq!(e.frame_count(), frame);
    assert_eq!(e.save_state().unwrap(), pc);
    e.set_buttons2(4);
    e.set_buttons2(4);
    vram(&mut e, 0x3f00, &[0x16]);
    ppu_addr(&mut e, 0);
    e.step_frame();
    e.step_frame();
    assert_eq!(e.playchoice_seconds(), Some(180));
    assert_eq!(e.framebuffer()[1024], Palette::lookup_vs(0x16, 0, 0));
    let state = e.save_state().unwrap();
    e.insert_vs_coin(0);
    assert_eq!(e.playchoice_seconds(), Some(360));
    e.load_state(&state).unwrap();
    assert_eq!(e.playchoice_seconds(), Some(180));

    // Resume just before credit expires with the coin switch still held.
    let mut last = state;
    let pos = last.windows(4).rposition(|b| b == b"PC10").unwrap() + 4;
    last[pos..pos + 4].copy_from_slice(&1u32.to_le_bytes());
    e.load_state(&last).unwrap();
    for _ in 0..12000 {
        e.step_cpu();
    }
    assert_eq!(e.playchoice_seconds(), Some(0));
    let end = e.frame_count();
    e.step_frame();
    assert_eq!(e.frame_count(), end);
    assert_eq!(e.playchoice_seconds(), Some(0));
}

#[test]
fn famicom_shutter_pairs_by_out1_and_discards_stale_fields() {
    let rom = image(0, 0x1d);
    let mut e = load(&rom);
    vram(&mut e, 0x3f00, &[0x30]);
    ppu_addr(&mut e, 0);
    e.step_frame();
    let state = e.save_state().unwrap();
    let mut other = load(&rom);
    other.load_state(&state).unwrap();
    for emu in [&mut e, &mut other] {
        write(emu, 0x4016, 2);
        vram(emu, 0x3f00, &[0x0f]);
        ppu_addr(emu, 0);
        emu.step_frame();
        assert!(emu.framebuffer()[1000] & 0xffffff > 0xe00000);
        assert_eq!(emu.framebuffer()[1000] & 0xffff, 0);
        emu.step_frame();
        assert_eq!(emu.framebuffer()[1000], 0xff000000);
    }
}

#[test]
fn serial_controllers_keep_signature_tail_and_partial_report() {
    let mut e = Emulator::new();
    e.config.port1_device = "VirtualBoyController".into();
    e.load_rom_from_bytes(&image(0, 0), "vb.nes").unwrap();
    e.set_buttons1(0x89);
    e.bus_mut().input.set_snes_buttons([0x15, 0]);
    latch(&mut e);
    assert_eq!(bits(&mut e, 0x4016, 8), 0x89);
    let state = e.save_state().unwrap();
    assert_eq!(bits(&mut e, 0x4016, 8), 0x65);
    e.load_state(&state).unwrap();
    assert_eq!(bits(&mut e, 0x4016, 8), 0x65);
    let mut e = load(&image(0, 0x32));
    e.set_buttons1(0x19);
    e.set_buttons2(0x24);
    latch(&mut e);
    assert_eq!(bits(&mut e, 0x4016, 9), 0x1a1);
    assert_eq!(bits(&mut e, 0x4017, 9), 0x10c);
}

#[test]
fn golden_nugget_separates_serial_inputs_from_active_low_iop3() {
    let mut rom = image(256, 0x34);
    rom[7] |= 3;
    rom[13] = 7;
    let mut e = load(&rom);
    e.set_buttons1(0xff);
    e.set_buttons2(3);
    latch(&mut e);
    assert_eq!(bits(&mut e, 0x4016, 10), 0xfb);
    assert_eq!(bits(&mut e, 0x4017, 8), 0);
    write(&mut e, 0x410d, 0x80);
    assert_eq!(read(&mut e, 0x410f), 0x6f);
}

fn plug(dir: &TempDirGuard, name: &str, size: usize) -> Emulator {
    let mut bytes = vec![0x7b; size * 1024];
    bytes[0x1ffa] = 0xab;
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    let mut e = Emulator::new();
    e.config.enable_game_genie = true;
    e.config.game_genie_bios_path = path.to_string_lossy().into_owned();
    e.load_rom_from_bytes(&image(0, 0), "plug.nes").unwrap();
    e
}

#[test]
fn action_replay_vector_toggles_only_on_reads_and_ram_survives_reset() {
    let dir = TempDirGuard::new("par");
    let mut e = plug(&dir, "PAR12B.BIN", 40);
    assert_eq!(e.bus().peek(0xfffa), 0x7b);
    assert_eq!(read(&mut e, 0xfffa), 0);
    assert_eq!(read(&mut e, 0x8000), 0x4c);
    write(&mut e, 0x5055, 42);
    let state = e.save_state().unwrap();
    assert_eq!(read(&mut e, 0xfffa), 0x7b);
    e.soft_reset();
    assert_eq!(read(&mut e, 0x5055), 42);
    e.load_state(&state).unwrap();
    assert_eq!(read(&mut e, 0x8000), 0x4c);
    assert!(load(&image(0, 0)).load_state(&state).is_err());
}

#[test]
fn copier_bios_load_and_game_banking_round_trip() {
    let dir = TempDirGuard::new("copiers");
    for (name, size) in [
        ("BGD1M.BIN", 8),
        ("VTGD4.BIN", 8),
        ("VTGD6.BIN", 8),
        ("FFESMC.BIN", 16),
        ("DRPCJR.BIN", 32),
    ] {
        let mut e = plug(&dir, name, size);
        if name == "BGD1M.BIN" {
            assert_eq!(read(&mut e, 0x8000), 0x4c);
            write(&mut e, 0x4fff, 0);
        }
        assert_eq!(read(&mut e, 0xf000), 0x7b);
        if name == "FFESMC.BIN" {
            write(&mut e, 0x42fc, 0);
            write(&mut e, 0x43fc, 0);
        }
        if name == "DRPCJR.BIN" {
            write(&mut e, 0x4181, 0x10);
        }
        write(&mut e, 0x8012, 0x5a);
        write(&mut e, 0x42ff, 0);
        if name == "FFESMC.BIN" {
            write(&mut e, 0x4500, 0x40);
        }
        assert_eq!(read(&mut e, 0x8012), 0x5a, "{name}");
        let state = e.save_state().unwrap();
        e.reset();
        e.load_state(&state).unwrap();
        assert_eq!(read(&mut e, 0x8012), 0x5a, "{name}");
    }
}

#[test]
fn copier_irq_acknowledge_and_resume() {
    let dir = TempDirGuard::new("copier-irq");
    for (name, size, ack) in [("FFESMC.BIN", 16, 0x4501), ("VTGD4.BIN", 8, 0x440c)] {
        let mut e = plug(&dir, name, size);
        if name == "FFESMC.BIN" {
            write(&mut e, 0x4502, 254);
            write(&mut e, 0x4503, 255);
        } else {
            write(&mut e, 0x440c, 0);
            write(&mut e, 0x440d, 1);
            write(&mut e, 0x440c, 0x80);
        }
        e.bus_mut().tick_cart();
        assert!(!e.bus().irq_line());
        let state = e.save_state().unwrap();
        for _ in 0..2 {
            e.bus_mut().tick_cart();
            assert!(e.bus().irq_line(), "{name}");
            write(&mut e, ack, 0);
            assert!(!e.bus().irq_line());
            e.load_state(&state).unwrap();
        }
    }
}

#[test]
fn power_cycle_selects_current_bios_and_rejects_mismatched_state() {
    let dir = TempDirGuard::new("plug-reset");
    let mut e = plug(&dir, "PAR12B.BIN", 40);
    let state = e.save_state().unwrap();
    std::fs::write(dir.join("PAR12B.BIN"), vec![0x33; 40960]).unwrap();
    e.reset();
    assert_eq!(e.bus().peek(0xfffa), 0x33);
    assert!(e.load_state(&state).is_err());
    e.config.enable_game_genie = false;
    e.reset();
    assert_eq!(read(&mut e, 0xfffa), 0);
}

#[test]
fn desktop_virtual_boy_right_pad_and_triggers_reach_both_ports() {
    use yukines_bridge::HostSession;
    use yukines_desktop::{config::Config, input::InputRouter, native_ui::sdl_input::winforms_key};
    let mut cfg = Config::default();
    cfg.set("Port1Device", "VirtualBoyController");
    cfg.set("Port2Device", "VirtualBoyController");
    let mut host = HostSession::new();
    host.set_boot_config(cfg.boot(std::path::Path::new(".")));
    let rom = image(0, 0);
    host.load_bytes(&rom, "virtual-boy.nes").unwrap();
    assert_eq!(host.snes_ports(), [true; 2]);
    let mut router = InputRouter::default();
    router.set_peripherals(host.expansion_device(), host.snes_ports());
    for key in [
        "Q", "W", "A", "S", "D", "F", "I", "O", "Decimal", "Add", "Subtract", "Multiply",
    ] {
        router.key(winforms_key(key).unwrap(), 0, true);
    }
    let (buttons, _) = router.update(&cfg, [None; 4], true);
    assert_eq!(buttons.snes_extra, [63; 2]);
    host.apply_input(&buttons.frame(0)).unwrap();
    let mut e = load(&rom);
    e.load_state(&host.save_state().unwrap()).unwrap();
    latch(&mut e);
    for addr in [0x4016, 0x4017] {
        assert_eq!(bits(&mut e, addr, 16) & 0xcf03, 0x4f03);
    }
}

#[test]
fn um6578_scanline_timer_and_rom_to_vram_dma() {
    let rom = image(405, 0);
    let mut e = load(&rom);
    for (i, v) in [0, 0x80, 0xff, 0x20, 0, 0].into_iter().enumerate() {
        write(&mut e, 0x404a + i as u16, v);
    }
    write(&mut e, 0x4048, 0x80);
    e.bus_mut().tick_cart();
    assert_eq!(read(&mut e, 0x4048), 0x80);
    e.bus_mut().tick_cart();
    assert_eq!(e.bus().peek_nametable(0xff), 0x4c);
    write(&mut e, 0x4032, 0);
    write(&mut e, 0x4035, 1);
    write(&mut e, 0x4034, 0xa0);
    for _ in 0..700 {
        e.bus_mut().tick_cart();
    }
    assert!(!e.cart().irq_line());
    for _ in 0..700 {
        e.bus_mut().tick_ppu();
    }
    assert!(e.cart().irq_line());
}

#[test]
fn um6578_parallel_buttons_and_serial_battery_are_independent() {
    let mut rom = image(405, 0);
    rom[6] |= 2;
    rom[10] = 0x20;
    let mut e = load(&rom);
    write(&mut e, 0x4026, 0xff);
    write(&mut e, 0x4016, 0xfe);
    for (button, line) in [(1, 8), (2, 4), (16, 128), (32, 32), (64, 64), (128, 16)] {
        e.set_buttons1(button);
        assert_eq!(read(&mut e, 0x4026), !line);
    }
    // Reading $4026 in Bandai parallel-pad mode marks the frame as input-polled.
    e.step_frame();
    assert_eq!(e.lag_count(), 0);
    assert!(!e.last_frame_lagged());
    // START, device select, word address, data, STOP on the 24C02.
    for v in [3, 2] {
        write(&mut e, 0x4026, v);
    }
    for byte in [0xa0u8, 42, 0xb7] {
        for bit in (0..8).rev() {
            let data = byte >> bit & 1;
            write(&mut e, 0x4026, data);
            write(&mut e, 0x4026, data | 2);
        }
        write(&mut e, 0x4026, 1);
        write(&mut e, 0x4026, 3);
        assert_eq!(read(&mut e, 0x4026), 0);
    }
    // EEPROM reads on $4026 must not falsely cancel lag frames.
    e.step_frame();
    assert_eq!(e.lag_count(), 1);
    assert!(e.last_frame_lagged());
    for v in [0, 2, 3] {
        write(&mut e, 0x4026, v);
    }
    let payload = e.cart().battery_bytes();
    assert_eq!(payload[payload.len() - 256 + 42], 0xb7);
    let mut other = load(&rom);
    other.bus_mut().cart.load_battery_bytes(&payload).unwrap();
    other.soft_reset();
    assert_eq!(other.cart().battery_bytes(), payload);
}

fn keyboard_input(e: &mut Emulator, keys: &[yukines_bridge::Key]) {
    let mut state = yukines_bridge::KeyboardState::default();
    for &key in keys {
        state.set(key, true);
    }
    e.bus_mut().input.set_keyboard(state);
}

fn tick_m2(e: &mut Emulator, n: usize) {
    for _ in 0..n {
        e.bus_mut().tick_cart();
    }
}

fn keyboard_byte(e: &mut Emulator) -> u8 {
    for _ in 0..1700 {
        e.bus_mut().tick_cart();
        if e.bus().peek(0x4033) & 0x20 != 0 {
            assert!(e.bus().irq_line());
            let expected = e.bus().peek_cpu(0x4020, 0);
            let byte = read(e, 0x4020);
            assert_eq!(byte, expected);
            assert_eq!(read(e, 0x4020), 0xff);
            assert_eq!(read(e, 0x4033) & 0x20, 0x20);
            write(e, 0x4032, 0xff);
            write(e, 0x4032, 0xdf);
            return byte;
        }
    }
    panic!("Missing AT byte");
}

#[test]
fn um6578_keyboard_stops_on_clock_low_and_restores_mid_extended_key() {
    use yukines_bridge::{ExpansionDevice, Key::*};
    let rom = image(405, 0x41);
    let mut e = load(&rom);
    assert_eq!(
        e.bus().input.keyboard_device(),
        Some(ExpansionDevice::Um6578Keyboard)
    );
    write(&mut e, 0x4032, 0xdf);
    write(&mut e, 0x4022, 0);
    keyboard_input(&mut e, &[RightCtrl, Up]);
    tick_m2(&mut e, 4000);
    assert!(!e.bus().irq_line());
    write(&mut e, 0x4022, 0x80);
    assert_eq!(keyboard_byte(&mut e), 0xe0);
    tick_m2(&mut e, 1000);
    let state = e.save_state().unwrap();
    let mut other = load(&rom);
    other.load_state(&state).unwrap();
    for m in [&mut e, &mut other] {
        keyboard_input(m, &[RightCtrl, Up]);
        tick_m2(m, 575);
        assert_eq!(read(m, 0x4033), 0x20);
        assert_eq!(read(m, 0x4020), 0x14);
        write(m, 0x4032, 0xff);
        write(m, 0x4032, 0xdf);
        keyboard_input(m, &[]);
        for v in [0xe0, 0x75, 0xe0, 0xf0, 0x75, 0xe0, 0xf0, 0x14] {
            assert_eq!(keyboard_byte(m), v);
        }
        tick_m2(m, 2000);
        assert!(!m.bus().irq_line());
    }
}

#[test]
fn um6578_keyboard_send_complete_and_ps2_commands() {
    use yukines_bridge::Key;
    fn send(e: &mut Emulator, v: u8, notify: bool) {
        let control = if notify { 5 } else { 1 };
        write(e, 0x4021, v);
        write(e, 0x4022, control);
        write(e, 0x4022, control | 0x80);
        tick_m2(e, 1600);
        assert_eq!(e.bus().irq_line(), notify);
        assert_eq!(read(e, 0x4022), control | 128);
        write(e, 0x4032, 0xff);
        write(e, 0x4032, 0xdf);
        write(e, 0x4022, 0x80);
    }
    let mut e = load(&image(405, 0x41));
    write(&mut e, 0x4032, 0xdf);
    for (cmd, response) in [
        (0xff, &[0xfa, 0xaa][..]),
        (0xf2, &[0xfa, 0xab, 0x83]),
        (0xee, &[0xee]),
        (0xfe, &[0xee]),
        (0xf0, &[0xfa]),
        (0, &[0xfa, 2]),
        (0xed, &[0xfa]),
        (7, &[0xfa]),
        (0xf5, &[0xfa]),
    ] {
        send(&mut e, cmd, true);
        for &v in response {
            assert_eq!(keyboard_byte(&mut e), v);
        }
    }
    keyboard_input(&mut e, &[Key::A]);
    tick_m2(&mut e, 2000);
    assert!(!e.bus().irq_line());
    send(&mut e, 0xf4, false);
    assert_eq!(keyboard_byte(&mut e), 0xfa);
    keyboard_input(&mut e, &[Key::A]);
    assert_eq!(keyboard_byte(&mut e), 0x1c);
    e.soft_reset();
    assert_eq!(read(&mut e, 0x4032), 0xff);
    assert_eq!(read(&mut e, 0x4020), 0xff);
    assert!(!e.bus().irq_line());
}

#[test]
fn mapper405_keyboard_and_timer_have_independent_irq_latches() {
    use yukines_bridge::Key;
    let mut e = load(&image(405, 0x41));
    keyboard_input(&mut e, &[Key::B]);
    tick_m2(&mut e, 1600);
    assert_eq!(read(&mut e, 0x4033), 0);
    assert_eq!(read(&mut e, 0x4020), 0x32);
    keyboard_input(&mut e, &[]);
    write(&mut e, 0x4032, 0x5f);
    write(&mut e, 0x4035, 0);
    write(&mut e, 0x4034, 0x80);
    tick_m2(&mut e, 1600);
    assert_eq!(read(&mut e, 0x4033), 0xa0);
    write(&mut e, 0x4032, 0x7f);
    assert_eq!(read(&mut e, 0x4033), 0x80);
    assert!(e.bus().irq_line());
    write(&mut e, 0x4032, 0xdf);
    assert!(!e.bus().irq_line());
    assert_eq!(read(&mut e, 0x4020), 0xf0);
    assert_eq!(keyboard_byte(&mut e), 0x32);
}

#[test]
fn desktop_keyboard_passthrough_executes_real_mapper405_irq_handler() {
    use yukines_bridge::{ExpansionDevice, HostSession};
    use yukines_desktop::{config::Config, input::InputRouter, native_ui::sdl_input::winforms_key};
    let mut rom = image(405, 0x41);
    // Inhibit the APU frame interrupt before enabling the keyboard IRQ.
    rom[16..30].copy_from_slice(&[
        0xa9, 0x40, 0x8d, 0x17, 0x40, 0xa9, 0xdf, 0x8d, 0x32, 0x40, 0x58, 0x4c, 0x0b, 0x80,
    ]);
    let irq = [
        0xad, 0x20, 0x40, 0x85, 0x42, 0xe6, 0x43, 0xa9, 0xff, 0x8d, 0x32, 0x40, 0xa9, 0xdf, 0x8d,
        0x32, 0x40, 0x40,
    ];
    rom[32..32 + irq.len()].copy_from_slice(&irq);
    rom[16 + 32766] = 0x10;
    let cfg = Config::default();
    let mut host = HostSession::new();
    host.set_boot_config(cfg.boot(std::path::Path::new(".")));
    host.load_bytes(&rom, "learning.nes").unwrap();
    assert_eq!(
        host.keyboard_device(),
        Some(ExpansionDevice::Um6578Keyboard)
    );
    assert!(host.expansion_matches_config());
    let mut router = InputRouter::default();
    router.set_keyboard_connected(host.has_keyboard());
    router.key(winforms_key("P").unwrap(), 0, true);
    let (state, actions) = router.update(&cfg, [None; 4], true);
    assert!(actions.is_empty());
    host.apply_input(&state.frame(0)).unwrap();
    host.step_frame().unwrap();
    let mut e = load(&rom);
    e.load_state(&host.save_state().unwrap()).unwrap();
    assert_eq!(read(&mut e, 0x42), 0x4d);
    assert_eq!(read(&mut e, 0x43), 1);
    let (state, _) = router.update(&cfg, [None; 4], false);
    host.apply_input(&state.frame(1)).unwrap();
    host.step_frame().unwrap();
    e.load_state(&host.save_state().unwrap()).unwrap();
    assert_eq!(read(&mut e, 0x42), 0x4d);
    assert_eq!(read(&mut e, 0x43), 3);
}

#[test]
fn um6578_keyboard_is_selectable_without_intercepting_ordinary_pads() {
    use yukines_bridge::{ExpansionDevice, Key};
    use yukines_desktop::config::Config;
    let mut cfg = Config::default();
    cfg.set("ExpansionDevice", "Um6578Keyboard");
    let mut e = load(&image(405, 0x38));
    assert!(!e.bus().input.has_keyboard());
    e.config.expansion_device = cfg.boot(std::path::Path::new(".")).expansion_device;
    e.reconnect_devices();
    assert!(e.bus().input.has_keyboard());
    write(&mut e, 0x4032, 0xdf);
    keyboard_input(&mut e, &[Key::Space]);
    assert_eq!(keyboard_byte(&mut e), 0x29);
    e.config.expansion_device = ExpansionDevice::None;
    e.reconnect_devices();
    assert!(!e.bus().input.has_keyboard());
    assert_eq!(read(&mut e, 0x4020), 0xff);
    assert!(!load(&image(0, 0x41)).bus().input.has_keyboard());
}

#[test]
fn mapper405_prescaler_and_reload_boundaries() {
    yukines_tests::nes2_spec::assert_case_passes(
        "extended/um6578.json",
        "m405_timer_reload_and_mask",
    );
}

#[test]
fn mapper405_program_banks_prg_and_uploads_a_four_plane_pattern() {
    for mapper in [405, 600, 601, 602] {
        check_um6578_frame(mapper);
    }
}
fn check_um6578_frame(mapper: u16) {
    let mut rom = image(mapper, 0);
    let size = match mapper {
        600 | 601 => 2097152,
        602 => 524288,
        _ => 65536,
    };
    rom.resize(16 + size, 0);
    rom[4] = (size / 16384) as u8;
    rom[7] |= 3;
    rom[13] = 0x0b;
    rom[11] = 9;
    rom[16 + 0xb000] = 0x30;
    // Page 1 supplies a word nametable and one tile with only plane 3 set.
    for word in rom[16 + 0x8800..16 + 0x9000].chunks_exact_mut(2) {
        word.copy_from_slice(&[0, 8]);
    }
    rom[16 + 0x8018..16 + 0x8020].fill(0xaa);
    let mut code = vec![
        0x78, 0xa9, 0x65, 0xa2, 0x76, 0x8d, 0x31, 0x40, 0x8e, 0x31, 0x40,
    ];
    let store = |code: &mut Vec<u8>, addr: u16, v: u8| {
        let [lo, hi] = addr.to_le_bytes();
        code.extend([0xa9, v, 0x8d, lo, hi]);
    };
    store(&mut code, 0x2001, 0);
    store(&mut code, 0x2008, 0x81);
    store(&mut code, 0x2040, 0x0f);
    if mapper == 600 {
        store(&mut code, 0x4016, 2);
    }
    if mapper == 601 {
        store(&mut code, 0x4026, 128);
    }
    let bank = if mapper == 602 { 128 } else { 11 };
    store(&mut code, 0x4041, bank);
    if mapper == 602 {
        store(&mut code, 0x9000, 0x30);
    }
    // The new $9000 window supplies the bright palette entry.
    code.extend([0xad, 0x00, 0x90, 0x8d, 0x48, 0x20]);
    store(&mut code, 0x4020, 0x80);
    store(&mut code, 0x4049, 1);
    for (src, dst, len) in [(0x8800u16, 0x2000u16, 2048u16), (0x8000, 0x8000, 32)] {
        let params = [
            src.to_le_bytes(),
            dst.to_le_bytes(),
            (len - 1).to_le_bytes(),
        ];
        for (i, v) in params.into_iter().flatten().enumerate() {
            store(&mut code, 0x404a + i as u16, v);
        }
        store(&mut code, 0x4048, 0xc0);
        code.extend([0xad, 0x48, 0x40, 0x30, 0xfb]); // poll busy
    }
    store(&mut code, 0x2006, 0);
    store(&mut code, 0x2006, 0);
    store(&mut code, 0x2001, 0x0a);
    let [lo, hi] = (0x8000 + code.len() as u16).to_le_bytes();
    code.extend([0x4c, lo, hi]);
    rom[16..16 + code.len()].copy_from_slice(&code);
    if matches!(mapper, 600 | 601) {
        rom.copy_within(16..16 + 65536, 16 + 0x100000);
        rom[16 + 0xb000] = 0;
        rom[16 + 0x8018..16 + 0x8020].fill(0);
    }
    let mut e = load(&rom);
    for _ in 0..30 {
        e.step_frame();
    }
    if let Some(path) = std::env::var_os("UM6578_CAPTURE_DIR") {
        let path = std::path::PathBuf::from(path);
        std::fs::write(path.join(format!("m{mapper}.nes")), rom).unwrap();
        let pixels: Vec<u8> = e
            .framebuffer()
            .iter()
            .flat_map(|p| p.to_le_bytes())
            .collect();
        std::fs::write(path.join(format!("m{mapper}.rgba")), pixels).unwrap();
    }
    assert_eq!(read(&mut e, 0x4041), bank);
    assert_eq!(e.bus().peek(0x2048), 0x30);
    for (i, &pixel) in e.bus().ppu.raw_pixels.iter().enumerate() {
        assert_eq!(pixel, if i % 2 == 0 { 0x30 } else { 0x0f }, "pixel {i}");
    }
}

#[test]
fn mapper405_masked_timer_clocks_pcm_and_restores_pending_dac() {
    let rom = image(405, 0);
    let mut e = load(&rom);
    let level = |e: &Emulator| e.cart().mapper.expansion_audio_level(&e.cart().data);
    write(&mut e, 0x4027, 0x40);
    write(&mut e, 0x4035, 2);
    write(&mut e, 0x4034, 0xc0);
    write(&mut e, 0x4027, 0x80);
    tick_m2(&mut e, 2);
    let state = e.save_state().unwrap();
    let mut other = load(&rom);
    other.load_state(&state).unwrap();
    for m in [&mut e, &mut other] {
        assert_eq!(read(m, 0x4027), 0x80);
        assert_eq!(level(m), 0.25);
        tick_m2(m, 1);
        assert_eq!(level(m), 0.5);
        assert_eq!(read(m, 0x4033), 0);
        assert!(!m.bus().irq_line());
    }
}

#[test]
fn mapper405_outer_address_lines_apply_to_prg_and_dma() {
    for (submapper, register, high) in [(0, 0x4016, 2), (1, 0x4026, 0x80)] {
        let mut rom = image(405, 0);
        rom.resize(16 + 0x200000, 0);
        rom[4] = 128;
        rom[8] |= submapper << 4;
        rom[16 + 0x101000] = 0xab;
        let mut e = load(&rom);
        write(&mut e, register, 0);
        let low = read(&mut e, 0x9000);
        write(&mut e, register, high);
        assert_eq!(read(&mut e, 0x9000), 0xab);
        assert_eq!(read(&mut e, 0x4049), 32);
        write(&mut e, 0x404b, 0x90);
        write(&mut e, 0x404d, 0x50);
        write(&mut e, 0x4048, 0xe0);
        tick_m2(&mut e, 1);
        assert_eq!(read(&mut e, 0x5000), 0xab);
        write(&mut e, register, 0);
        assert_eq!(read(&mut e, 0x9000), low);
        assert_ne!(low, 0xab);
    }
}

#[test]
fn mapper405_optional_wram_and_vram_dma_bus_arbitration() {
    let mut rom = image(405, 0x41);
    rom[10] = 0x20;
    let mut e = load(&rom);
    write(&mut e, 0x6000, 0x53);
    e.bus_mut().open_bus = 0x47;
    assert_eq!(read(&mut e, 0x6000), 0x47);
    rom[10] = 0x27;
    let mut e = load(&rom);
    write(&mut e, 0x6000, 0x53);
    e.bus_mut().open_bus = 0x47;
    assert_eq!(read(&mut e, 0x6000), 0x53);
    write(&mut e, 0x404b, 0x60);
    write(&mut e, 0x404d, 0x20);
    write(&mut e, 0x4020, 0);
    write(&mut e, 0x4048, 0xe0);
    assert_eq!(read(&mut e, 0x4048), 0x80);
    e.bus_mut().ppu.scanline = 120;
    write(&mut e, 0x2001, 0x08);
    tick_m2(&mut e, 4);
    assert_eq!(read(&mut e, 0x4048), 0x80);
    e.bus_mut().ppu.scanline = 241;
    tick_m2(&mut e, 2);
    assert_eq!(e.bus().peek_nametable(0), 0x53);
    write(&mut e, 0x4020, 0x80);
    write(&mut e, 0x404d, 0x50);
    write(&mut e, 0x4048, 0xe0);
    e.bus_mut().ppu.scanline = 100;
    tick_m2(&mut e, 1);
    assert_eq!(read(&mut e, 0x5000), 0x53);
}

#[test]
fn um6578_keyboard_repeat_disconnect_and_legacy_state() {
    use yukines_bridge::{ExpansionDevice, Key};
    let rom = image(405, 0x41);
    let mut e = load(&rom);
    write(&mut e, 0x4032, 0xdf);
    let mut old = e.save_state().unwrap();
    let end = old.windows(4).rposition(|bytes| bytes == b"UIO1").unwrap();
    old.truncate(end);
    keyboard_input(&mut e, &[Key::NumpadEnter]);
    assert_eq!(keyboard_byte(&mut e), 0xe0);
    e.load_state(&old).unwrap();
    tick_m2(&mut e, 2000);
    assert!(!e.bus().irq_line());
    keyboard_input(&mut e, &[Key::B]);
    assert_eq!(keyboard_byte(&mut e), 0x32);
    tick_m2(&mut e, 893500);
    assert!(!e.bus().irq_line());
    assert_eq!(keyboard_byte(&mut e), 0x32);
    keyboard_input(&mut e, &[]);
    tick_m2(&mut e, 1600);
    assert!(e.bus().irq_line());
    e.config.expansion_device = ExpansionDevice::None;
    e.reconnect_devices();
    assert!(!e.bus().irq_line());
}
