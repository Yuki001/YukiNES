use std::fs;
use yukines_bridge::BiosConfig;
use yukines_core::audio::ymf288::{Ymf288, ADPCM_ROM_SIZE, CLOCKS_PER_SAMPLE};
use yukines_core::bus::Bus;
use yukines_core::error::EmuError;
use yukines_core::machine::Machine;
use yukines_core::rom::ConsoleKind;
use yukines_core::savestate::{StateReader, StateWriter};
use yukines_core::Emulator;
use yukines_desktop::config::Config;
use yukines_tests::synthetic_rom::{build, Spec};
use yukines_tests::TempDirGuard;

fn rom(epsm: bool, input: u8) -> Vec<u8> {
    let mut image = build(Spec::default());
    if epsm {
        image[7] |= 3;
        image[13] = 4;
    }
    image[15] = input;
    image[16..19].copy_from_slice(&[0x4c, 0x00, 0x80]);
    image[16 + 0x3ffa..16 + 0x4000].copy_from_slice(&[0x00, 0x80, 0x00, 0x80, 0x00, 0x81]);
    image
}

fn emulator(image: &[u8], path: &str) -> Emulator {
    let mut emulator = Emulator::new();
    emulator.config.load_battery_from_disk = false;
    emulator.config.auto_save_battery = false;
    emulator.load_rom_from_bytes(image, path).unwrap();
    emulator
}

fn register(chip: &mut Ymf288, addr: u16, value: u8) {
    let bank = ((addr >> 7) & 2) as u8;
    chip.write(bank, addr as u8);
    chip.write(bank + 1, value);
}

fn bus_register(bus: &mut Bus, addr: u16, value: u8) {
    let port = 0x401c + ((addr >> 7) & 2);
    bus.cpu_write(port, addr as u8, 0);
    bus.cpu_write(port + 1, value, 0);
}

fn tick(bus: &mut Bus, cycles: usize) {
    for _ in 0..cycles {
        bus.tick_apu();
    }
}

fn fm_note(mut write: impl FnMut(u16, u8), channel: u8, algorithm: u8, pan: u8) {
    let offset = u16::from(channel % 3) + if channel >= 3 { 0x100 } else { 0 };
    if channel >= 3 {
        write(0x29, 0x83);
    }
    for slot in [0, 4, 8, 12] {
        write(0x30 + offset + slot, 1 + slot as u8 / 4);
        write(0x40 + offset + slot, slot as u8 * 2);
        write(0x50 + offset + slot, 0x1f);
        write(0x80 + offset + slot, 0x0f);
    }
    write(0xa4 + offset, 0x22);
    write(0xa0 + offset, 0x69);
    write(0xb0 + offset, algorithm);
    write(0xb4 + offset, pan);
    write(
        0x28,
        0xf0 | (offset as u8) | if channel >= 3 { 4 } else { 0 },
    );
}

fn ssg_note(mut write: impl FnMut(u16, u8), volume: u8) {
    write(0, 9);
    write(7, 0x3e);
    write(8, volume);
}

fn rhythm(mut write: impl FnMut(u16, u8)) {
    write(0x11, 0x3f);
    write(0x18, 0x9f);
    write(0x10, 1);
}

fn drain(bus: &mut Bus) -> Vec<i16> {
    let mut samples = vec![0; bus.apu.available()];
    assert_eq!(bus.apu.read_samples(&mut samples), samples.len());
    samples
}

fn epsm_payload_offset(state: &[u8]) -> usize {
    state
        .windows(4)
        .rposition(|bytes| bytes == b"EPSM")
        .unwrap()
        + 4
}

#[test]
fn nes2_attachment_adds_only_the_optional_epsm_block() {
    for input in [0, 0x2b] {
        let plain = emulator(&rom(false, input), "plain.nes");
        let mut epsm = emulator(&rom(true, input), "epsm.nes");
        assert_eq!(epsm.bus().cart.data.console_kind, ConsoleKind::Epsm);
        assert!(epsm.bus().epsm.is_some());
        assert!(plain.bus().epsm.is_none());

        let normal = plain.save_state().unwrap();
        let extended = epsm.save_state().unwrap();
        assert!(extended.starts_with(&normal));
        assert_eq!(&extended[normal.len()..normal.len() + 4], b"EPSM");
        assert!(!normal.windows(4).any(|tag| tag == b"EPSM"));
        if input != 0 {
            for tag in [b"INP1", b"INP2", b"INP3"] {
                assert!(normal.windows(4).any(|bytes| bytes == tag));
            }
        }

        bus_register(epsm.bus_mut(), 8, 15);
        epsm.load_state(&normal).unwrap();
        let chip = &mut epsm.bus_mut().epsm.as_mut().unwrap().chip;
        chip.write(0, 8);
        assert_eq!(chip.read(1), 0);
    }
}

#[test]
fn out1_commits_on_put_using_the_latest_external_bus_value() {
    let mut epsm = emulator(&rom(true, 0), "epsm.nes");
    let bus = epsm.bus_mut();

    // The rising edge selects port 1 via D3 of the intervening GET read.
    bus_register(bus, 8, 0);
    bus.apu.put_cycle = true;
    bus.cpu_write(0x4016, 0x02, 0);
    bus.tick_apu();
    assert!(!bus.apu.put_cycle);
    bus.ram[0x10] = 0xa8;
    assert_eq!(bus.cpu_read(0x10, 0), 0xa8);
    bus.tick_apu();
    assert!(bus.apu.put_cycle);

    // Repeating a high output must not replace the address or high nibble.
    bus.cpu_write(0x4016, 0x02, 0);
    bus.tick_apu();
    bus.ram[0x10] = 0x04;
    bus.cpu_read(0x10, 0);
    bus.tick_apu();

    // The falling edge is queued on PUT and must wait for the next PUT.
    bus.cpu_write(0x4016, 0x00, 0);
    bus.tick_apu();
    assert_eq!(bus.epsm.as_mut().unwrap().chip.read(1), 0);
    bus.ram[0x10] = 0x50;
    bus.cpu_read(0x10, 0);
    bus.tick_apu();
    assert_eq!(bus.epsm.as_mut().unwrap().chip.read(1), 0xa5);

    // A write on GET uses that write's bus data at the transition to PUT.
    bus.tick_apu();
    assert!(!bus.apu.put_cycle);
    bus.cpu_write(0x4016, 0x0a, 0);
    bus.tick_apu();
    bus.tick_apu();
    bus.cpu_write(0x4016, 0xe0, 0);
    bus.tick_apu();
    assert_eq!(bus.epsm.as_mut().unwrap().chip.read(1), 0x0e);
}

#[test]
fn direct_ports_address_both_banks_and_leave_cpu_reads_on_open_bus() {
    let mut epsm = emulator(&rom(true, 0), "epsm.nes");
    let bus = epsm.bus_mut();
    bus_register(bus, 0x08, 0x0c);
    assert_eq!(bus.epsm.as_mut().unwrap().chip.read(1), 0x0c);
    bus_register(bus, 0x20, 2);
    bus_register(bus, 0x1b4, 0x40);
    assert_eq!(bus.epsm.as_mut().unwrap().chip.read(1), 0x40);
    bus.cpu_write(0x401d, 0xff, 0); // wrong data bank
    assert_eq!(bus.epsm.as_mut().unwrap().chip.read(1), 0x40);
    assert_eq!(bus.cpu_read(0x401f, 0), 0xff);
}

#[test]
fn fm_four_operator_algorithms_pan_in_both_banks() {
    for algorithm in 0..8 {
        for (channel, pan) in [(0, 0x80), (3, 0x40), (2, 0xc0)] {
            let mut chip = Ymf288::default();
            fm_note(
                |addr, val| register(&mut chip, addr, val),
                channel,
                algorithm,
                pan,
            );
            let mut active = [false; 2];
            for _ in 0..512 {
                let [left, right, ssg] = chip.generate();
                active[0] |= left != 0;
                active[1] |= right != 0;
                assert_eq!(ssg, 0);
                if pan == 0xc0 {
                    assert_eq!(left, right);
                }
            }
            assert_eq!(active, [pan & 0x80 != 0, pan & 0x40 != 0]);
        }
    }
}

#[test]
fn ssg_tone_period_and_envelope_follow_the_medium_fidelity_ratio() {
    let mut chip = Ymf288::default();
    ssg_note(|addr, val| register(&mut chip, addr, val), 15);
    // A period of nine SSG clocks toggles every two output samples.
    let fixed: Vec<_> = (0..12).map(|_| chip.generate()).collect();
    assert_eq!(fixed[0], [0, 0, 0]);
    assert_eq!(fixed[1][2], 2426);
    assert_eq!(fixed[2][2], 10921);
    assert_eq!(fixed[3][2], 8494);
    assert_eq!(&fixed[0..4], &fixed[4..8]);

    let mut chip = Ymf288::default();
    ssg_note(|addr, val| register(&mut chip, addr, val), 16);
    register(&mut chip, 7, 0x3f); // envelope on a constant tone and noise input
    register(&mut chip, 11, 9);
    register(&mut chip, 13, 0x0c); // repeating rising ramp
    let envelope: Vec<_> = (0..128).map(|_| chip.generate()[2]).collect();
    assert!(envelope[24] > envelope[8]);
    assert!(envelope[62] > envelope[64]);
    assert_eq!(&envelope[..64], &envelope[64..]);
}

#[test]
fn rhythm_rom_is_decoded_and_missing_firmware_is_zero_filled() {
    let mut actual = Ymf288::new(Some(&[0x77; ADPCM_ROM_SIZE]));
    let mut missing = Ymf288::default();
    let mut zeros = Ymf288::new(Some(&[0; ADPCM_ROM_SIZE]));
    for chip in [&mut actual, &mut missing, &mut zeros] {
        rhythm(|addr, val| register(chip, addr, val));
    }
    let mut peak = 0;
    for _ in 0..3000 {
        let [left, right, ssg] = actual.generate();
        peak = peak.max(left.abs());
        assert_eq!([right, ssg], [0, 0]);
        assert_eq!(missing.generate(), zeros.generate());
    }
    assert!(peak > 1000);
    assert_eq!(actual.generate(), [0; 3]);
}

#[test]
fn timers_busy_and_irq_mask_have_independent_clocking() {
    let mut chip = Ymf288::default();
    register(&mut chip, 0x24, 0xff);
    register(&mut chip, 0x25, 3);
    register(&mut chip, 0x26, 0xff);
    register(&mut chip, 0x27, 0x0f);
    assert_eq!(chip.read(0), 0x80);
    chip.clock(CLOCKS_PER_SAMPLE - 1);
    assert!(!chip.irq_pending());
    chip.clock(1);
    assert!(chip.irq_pending());
    assert_eq!(chip.read(0), 0x81);
    chip.clock(15 * CLOCKS_PER_SAMPLE);
    assert_eq!(chip.read(0), 3);
    register(&mut chip, 0x27, 0x10); // stop both and clear only A
    assert_eq!(chip.read(0) & 3, 2);
    assert!(chip.irq_pending());
    register(&mut chip, 0x110, 2);
    assert!(!chip.irq_pending());
    assert_eq!(chip.read(0) & 3, 2);
    assert_eq!(chip.read(2) & 3, 0);
    register(&mut chip, 0x110, 0x80);
    assert_eq!(chip.read(0) & 3, 0);
    register(&mut chip, 0x20, 2);
    chip.write(0, 0xff);
    assert_eq!(chip.read(1), 2);
    chip.clock(15);
    assert_eq!(chip.read(0), 0x80);
    chip.clock(1);
    assert_eq!(chip.read(0), 0);
}

#[test]
fn epsm_irq_reaches_the_cpu_and_acknowledges_in_the_handler() {
    let mut image = rom(true, 0);
    let program = [
        0x58, // CLI
        0xa9, 0x24, // LDA #$24
        0x8d, 0x1c, 0x40, // STA $401C
        0xa9, 0xff, 0x8d, 0x1d, 0x40, 0xa9, 0x25, 0x8d, 0x1c, 0x40, 0xa9, 0x03, 0x8d, 0x1d, 0x40,
        0xa9, 0x27, 0x8d, 0x1c, 0x40, 0xa9, 0x05, 0x8d, 0x1d, 0x40, 0x4c, 0x1f,
        0x80, // JMP $801F
    ];
    image[16..16 + program.len()].copy_from_slice(&program);
    image[16 + 0x100..16 + 0x108].copy_from_slice(&[
        0xe6, 0, // INC $00
        0xa9, 0x10, // LDA #$10 (stop and acknowledge Timer A)
        0x8d, 0x1d, 0x40, // STA $401D
        0x40, // RTI
    ]);
    let mut emu = emulator(&image, "irq.nes");
    for _ in 0..100 {
        emu.step_cpu();
    }
    assert_eq!(emu.bus().ram[0], 1);
    assert!(!emu.bus().irq_line());
}

#[test]
fn soft_reset_clears_epsm_irq_audio_and_pending_out1() {
    let mut emu = emulator(&rom(true, 0), "reset.nes");
    let bus = emu.bus_mut();
    fm_note(|addr, val| bus_register(bus, addr, val), 0, 7, 0xc0);
    ssg_note(|addr, val| bus_register(bus, addr, val), 15);
    bus_register(bus, 0x24, 0xff);
    bus_register(bus, 0x25, 3);
    bus_register(bus, 0x26, 0xff);
    bus_register(bus, 0x27, 0x0f);
    tick(bus, 1024);
    assert!(bus.irq_line());
    assert_eq!(bus.epsm.as_mut().unwrap().chip.read(0) & 3, 3);
    assert!(drain(bus).iter().any(|&sample| sample != 0));
    tick(bus, 128); // Leave pre-reset audio queued in the mixer.
    assert!(bus.apu.available() > 0);

    bus.cpu_write(0x4016, 0x0a, 0);
    let queued = emu.save_state().unwrap();
    let offset = epsm_payload_offset(&queued);
    assert_eq!(&queued[offset..offset + 3], &[1, 0x0a, 0]);

    emu.soft_reset();
    assert!(!emu.bus().irq_line());
    let reset = emu.save_state().unwrap();
    let offset = epsm_payload_offset(&reset);
    assert_eq!(&reset[offset..offset + 3], &[0; 3]);

    let bus = emu.bus_mut();
    let chip = &mut bus.epsm.as_mut().unwrap().chip;
    chip.write(0, 8);
    assert_eq!(chip.read(1), 0); // SSG volume
    register(chip, 0x20, 2);
    chip.write(0, 0xa0);
    assert_eq!(chip.read(1), 0); // FM pitch
    tick(bus, 1024);
    assert!(!bus.irq_line());
    assert!(drain(bus).iter().all(|&sample| sample == 0));
}

#[test]
fn chip_state_roundtrips_mid_playback_with_both_timers_and_rhythm() {
    let firmware = [0x78; ADPCM_ROM_SIZE];
    let mut original = Ymf288::new(Some(&firmware));
    fm_note(|addr, val| register(&mut original, addr, val), 2, 5, 0xf7);
    register(&mut original, 0x22, 0x0f);
    rhythm(|addr, val| register(&mut original, addr, val));
    ssg_note(|addr, val| register(&mut original, addr, val), 16);
    register(&mut original, 13, 0x0e);
    register(&mut original, 0x24, 0xff);
    register(&mut original, 0x25, 0x02);
    register(&mut original, 0x26, 0xf8);
    register(&mut original, 0x27, 0x4f);
    for _ in 0..103 {
        original.clock(CLOCKS_PER_SAMPLE);
        original.generate();
    }
    original.clock(17);
    assert!(original.irq_pending());

    let mut state = StateWriter::new();
    original.save_state(&mut state);
    let mut restored = Ymf288::new(Some(&firmware));
    restored
        .load_state(&mut StateReader::new(state.as_bytes()))
        .unwrap();
    for step in 0..512 {
        if step == 137 {
            register(&mut original, 0x27, 0x70);
            register(&mut restored, 0x27, 0x70);
        }
        original.clock(CLOCKS_PER_SAMPLE);
        restored.clock(CLOCKS_PER_SAMPLE);
        assert_eq!(original.generate(), restored.generate());
        assert_eq!(original.read(0), restored.read(0));
        assert_eq!(original.irq_pending(), restored.irq_pending());
    }
    assert!(!restored.irq_pending());
}

#[test]
fn apu_preserves_epsm_panning_and_restores_mixer_history() {
    let image = rom(true, 0);
    let mut first = emulator(&image, "stereo.nes");
    let mut second = emulator(&image, "stereo.nes");
    for bus in [first.bus_mut(), second.bus_mut()] {
        bus.apu.stereo = true;
        bus.apu.stereo_delay_ms = 2;
        bus.apu.clear_samples();
    }
    let bus = first.bus_mut();
    fm_note(|addr, val| bus_register(bus, addr, val), 0, 2, 0x80);
    tick(bus, 4097);
    let audio = drain(bus);
    assert!(audio.chunks_exact(2).any(|frame| frame[0] != 0));
    assert!(audio.chunks_exact(2).all(|frame| frame[1] == 0));

    bus_register(bus, 0xb4, 0x40);
    tick(bus, 4097);
    let audio = drain(bus);
    assert!(audio.chunks_exact(2).any(|frame| frame[1] != 0));

    // Include a queued OUT1 write and chip/output phases in the snapshot.
    bus.cpu_write(0x4016, 2, 0);
    let state = first.save_state().unwrap();
    second.load_state(&state).unwrap();
    tick(first.bus_mut(), 6791);
    tick(second.bus_mut(), 6791);
    assert_eq!(drain(first.bus_mut()), drain(second.bus_mut()));

    // Muting the expansion mix leaves the oscillator and timers running.
    first.bus_mut().apu.enable_expansion = false;
    tick(first.bus_mut(), 40000);
    tick(second.bus_mut(), 40000);
    let muted = drain(first.bus_mut());
    assert!(muted.iter().rev().take(64).all(|sample| sample.abs() <= 1));
    assert!(drain(second.bus_mut()).iter().any(|&sample| sample != 0));
    assert_eq!(
        first.bus().epsm.as_ref().unwrap().irq_pending(),
        second.bus().epsm.as_ref().unwrap().irq_pending()
    );
}

#[test]
fn mono_mix_folds_both_epsm_sides_and_respects_gain() {
    let image = rom(true, 0);
    let samples = |pan, volume| {
        let mut emu = emulator(&image, "mono.nes");
        let bus = emu.bus_mut();
        bus.apu.clear_samples();
        bus.apu.epsm_volume = volume;
        fm_note(|addr, val| bus_register(bus, addr, val), 0, 3, pan);
        tick(bus, 5000);
        drain(bus)
    };
    let left = samples(0x80, 100);
    let right = samples(0x40, 100);
    let both = samples(0xc0, 100);
    let half_gain = samples(0xc0, 50);
    assert!(left.iter().any(|&sample| sample != 0));
    assert_eq!(left, right);
    assert_eq!(left, half_gain);
    for (mono, left) in both.into_iter().zip(left) {
        assert!((i32::from(mono) - 2 * i32::from(left)).abs() <= 1);
    }
}

#[test]
fn epsm_clock_tracks_each_cpu_region() {
    for region in [Machine::Ntsc, Machine::Pal, Machine::Dendy] {
        let mut emu = emulator(&rom(true, 0), "clock.nes");
        let bus = emu.bus_mut();
        bus.set_machine(region);
        bus_register(bus, 0x24, 0xff);
        bus_register(bus, 0x25, 3);
        bus_register(bus, 0x27, 5);
        let cycles =
            (f64::from(CLOCKS_PER_SAMPLE) * region.cpu_rate() / 8_000_000.0).ceil() as usize;
        tick(bus, cycles - 1);
        assert!(!bus.irq_line());
        tick(bus, 1);
        assert!(bus.irq_line());
    }
}

#[test]
fn epsm_ntsc_state_loads_in_pal_with_a_wrapped_cpu_phase() {
    let mut emu = emulator(&rom(true, 0), "region.nes");
    assert_eq!(emu.bus().machine, Machine::Ntsc);
    // Seven CPU reset cycles plus ten ticks put the fractional phase above the PAL divisor.
    tick(emu.bus_mut(), 10);
    let mut ntsc_state = emu.save_state().unwrap();
    let phase_range = |state: &[u8]| {
        let start = epsm_payload_offset(state) + 5; // OUT1 latch and pending write
        start..start + 4
    };
    let phase = |state: &[u8]| u32::from_le_bytes(state[phase_range(state)].try_into().unwrap());
    let pal_divisor = (Machine::Pal.cpu_rate() * 2.0) as u32;
    let ntsc_divisor = (Machine::Ntsc.cpu_rate() * 2.0) as u32;
    let ntsc_phase = phase(&ntsc_state);
    assert!((pal_divisor..ntsc_divisor).contains(&ntsc_phase));

    emu.bus_mut().set_machine(Machine::Pal);
    emu.load_state(&ntsc_state).unwrap();
    assert_eq!(emu.bus().machine, Machine::Pal);
    let pal_state = emu.save_state().unwrap();
    assert_eq!(phase(&pal_state), ntsc_phase % pal_divisor);
    emu.load_state(&pal_state).unwrap();
    assert_eq!(emu.save_state().unwrap(), pal_state);

    let range = phase_range(&ntsc_state);
    ntsc_state[range].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        emu.load_state(&ntsc_state),
        Err(EmuError::CorruptState(_))
    ));
}

#[test]
fn desktop_boot_prefers_explicit_epsm_rom_then_bios_directory() {
    let dir = TempDirGuard::new("desktop_epsm_bios");
    let primary = dir.join("ymf288_adpcm_rom.bin");
    let alternate = dir.join("ym2608_adpcm_rom.bin");
    let firmware = [0x77; ADPCM_ROM_SIZE];
    let mut config = Config::default();
    let resolved = |config: &Config| config.boot(dir.path()).bios.epsm_adpcm_rom_path;
    assert!(resolved(&config).is_empty());

    config.set("EpsmAdpcmRomPath", " \t ");
    fs::create_dir(&primary).unwrap();
    assert!(resolved(&config).is_empty());
    fs::write(&alternate, firmware).unwrap();
    assert_eq!(resolved(&config), alternate.to_string_lossy());

    fs::remove_dir(&primary).unwrap();
    fs::write(&primary, firmware).unwrap();
    assert_eq!(resolved(&config), primary.to_string_lossy());
    let explicit = dir.join("custom rhythm.rom");
    config.set("EpsmAdpcmRomPath", explicit.to_string_lossy());
    assert_eq!(resolved(&config), explicit.to_string_lossy());
}

#[test]
fn bios_resolution_and_sidecar_loading_use_both_rhythm_rom_names() {
    let dir = TempDirGuard::new("epsm_rom");
    let primary = dir.join("ymf288_adpcm_rom.bin");
    let alternate = dir.join("ym2608_adpcm_rom.bin");
    let firmware = [0x77; ADPCM_ROM_SIZE];
    let mut bios = BiosConfig {
        system_dir: dir.path().to_string_lossy().into_owned(),
        ..BiosConfig::default()
    };
    assert_eq!(bios.resolved_epsm_adpcm_path(), "");
    fs::write(&alternate, firmware).unwrap();
    assert_eq!(bios.resolved_epsm_adpcm_path(), alternate.to_string_lossy());
    fs::write(&primary, firmware).unwrap();
    assert_eq!(bios.resolved_epsm_adpcm_path(), primary.to_string_lossy());
    bios.epsm_adpcm_rom_path = alternate.to_string_lossy().into_owned();
    assert_eq!(bios.resolved_epsm_adpcm_path(), alternate.to_string_lossy());

    let image = rom(true, 0);
    let rom_path = dir.join("game.nes");
    let mut explicit = Emulator::new();
    explicit.config.epsm_adpcm_rom_path = bios.resolved_epsm_adpcm_path();
    explicit.load_rom_from_bytes(&image, "outside.nes").unwrap();
    let mut sidecar = emulator(&image, rom_path.to_str().unwrap());
    let mut missing = emulator(&image, "absent/game.nes");
    let play = |emu: &mut Emulator| {
        let chip = &mut emu.bus_mut().epsm.as_mut().unwrap().chip;
        rhythm(|addr, val| register(chip, addr, val));
        (0..128).map(|_| chip.generate()[0]).collect::<Vec<_>>()
    };
    let expected = play(&mut explicit);
    assert_eq!(expected, play(&mut sidecar));
    assert_ne!(expected, play(&mut missing));
    assert!(yukines_bridge::tools::read_epsm_adpcm_rom(&dir.join("missing.bin")).is_err());
    fs::write(&primary, [0; 16]).unwrap();
    assert!(yukines_bridge::tools::read_epsm_adpcm_rom(&primary).is_err());
    let mut fallback = emulator(&image, rom_path.to_str().unwrap());
    assert_eq!(expected, play(&mut fallback));
}

#[test]
fn opn3l_raw_mix_retains_samples_outside_the_i16_range() {
    let mut chip = Ymf288::default();
    register(&mut chip, 0x29, 0x83);
    for channel in 0..6 {
        let offset = channel % 3 + if channel < 3 { 0 } else { 0x100 };
        for slot in [0, 4, 8, 12] {
            register(&mut chip, 0x30 + offset + slot, 1);
            register(&mut chip, 0x50 + offset + slot, 31);
        }
        register(&mut chip, 0xa4 + offset, 0x22);
        register(&mut chip, 0xa0 + offset, 0x69);
        register(&mut chip, 0xb0 + offset, 7);
        let key = (channel % 3) as u8 | if channel < 3 { 0 } else { 4 };
        register(&mut chip, 0x28, 0xf0 | key);
    }
    // Raw medium-fidelity ymfm samples, before any host PCM conversion.
    let samples: Vec<_> = (0..118).map(|_| chip.generate()).collect();
    assert_eq!(samples[11], [33_912, 33_912, 0]);
    assert_eq!(samples[117], [-33_288, -33_288, 0]);
}

#[test]
fn medium_fidelity_samples_match_ymfm_reference_vectors() {
    // Generated from the MesenCE ymfm YMF288 at OPN_FIDELITY_MED.
    // Each digest covers all three outputs through key-on, register changes,
    // key-off and rhythm stop, including channel 3 split frequencies.
    let expected = [
        0x159a251b25e1c30b,
        0x2c5baaa1281eb3fa,
        0x3cee8bf8626da465,
        0x9ecd182438c091f6,
        0x20386fe71dbd8ae5,
        0xc8c56e9a20dd1f01,
        0x5bad112b0596eedd,
        0x06c78b1f9a4969f8,
    ];
    let firmware: [u8; ADPCM_ROM_SIZE] = std::array::from_fn(|addr| (addr * 37 + 53) as u8);
    for (algorithm, expected) in expected.into_iter().enumerate() {
        let mut chip = Ymf288::new(Some(&firmware));
        let mut write = |addr, val| register(&mut chip, addr, val);
        write(0x29, 0x83);
        write(0x22, 0x0d);
        write(0x27, 0x40);
        for channel in [2, 0x101] {
            for slot in [0, 4, 8, 12] {
                write(0x30 + channel + slot, 0x51 + slot as u8 / 4);
                write(0x40 + channel + slot, slot as u8 * 2);
                write(0x50 + channel + slot, 0x5d);
                write(0x60 + channel + slot, 0x90);
                write(0x70 + channel + slot, 0x10 + slot as u8 / 4);
                write(0x80 + channel + slot, 0x3f);
                write(0x90 + channel + slot, 0x08 + slot as u8 / 4);
            }
            write(0xa4 + channel, 0x22);
            write(0xa0 + channel, 0x69);
            write(0xb0 + channel, 0x38 | algorithm as u8);
            write(0xb4 + channel, if channel == 2 { 0xf7 } else { 0x6e });
        }
        for slot in 0..3 {
            write(0xac + slot, 0x20 + slot as u8);
            write(0xa8 + slot, 0x36 + 0x15 * slot as u8);
        }
        for (addr, value) in [
            (0x28, 0xf2),
            (0x28, 0xf5),
            (0, 9),
            (2, 11),
            (4, 15),
            (6, 7),
            (7, 0x30),
            (8, 0x0f),
            (9, 0x10),
            (10, 0x0b),
            (11, 37),
            (13, 0x0e),
            (0x11, 0x3a),
            (0x18, 0x9f),
            (0x1a, 0xcc),
            (0x10, 0x35),
        ] {
            write(addr, value);
        }

        let mut hash = 14_695_981_039_346_656_037u64;
        for sample in 0..1859 {
            if sample == 1139 {
                register(&mut chip, 0x27, 0);
                register(&mut chip, 0x28, 2);
                register(&mut chip, 0x10, 0x81);
                register(&mut chip, 13, 0x0d);
            }
            for component in chip.generate() {
                hash = (hash ^ u64::from(component as u32)).wrapping_mul(1_099_511_628_211);
            }
        }
        assert_eq!(hash, expected, "algorithm {algorithm}");
    }
}
