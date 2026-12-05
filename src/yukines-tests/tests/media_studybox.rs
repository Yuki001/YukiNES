#![allow(non_snake_case)]

//! Study Box cassette tests.

use yukines_core::mappers::CpuBusCtx;
use yukines_core::media::studybox::StudyBoxTape;
use yukines_core::ppu::Mirroring;
use yukines_core::{EmuError, Emulator, Machine};
use yukines_tests::TempDirGuard;

fn tape_bytes(audio_type: u32, bits: u32, channels: u16, offset: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"STBX");
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&0x100u32.to_le_bytes());
    for page in 0..2u8 {
        out.extend_from_slice(b"PAGE");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&(u32::from(page) * 100).to_le_bytes());
        out.extend_from_slice(&(offset + u32::from(page) * 100).to_le_bytes());
        out.extend_from_slice(&[0xC5, 0xAA, 0x10, 0x20, 0x30, page, 0x55, 0x66]);
    }

    let bytes = (bits / 8) as usize;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + 2000 * bytes as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&44100u32.to_le_bytes());
    wav.extend_from_slice(&(44100 * bytes as u32).to_le_bytes());
    wav.extend_from_slice(&(bytes as u16).to_le_bytes());
    wav.extend_from_slice(&(bits as u16).to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(2000 * bytes as u32).to_le_bytes());
    // Constant half-scale mono signal for timing/mute verification.
    for _ in 0..2000 {
        for b in 0..bytes {
            let value = if b == bytes - 1 {
                if bits == 8 {
                    192
                } else {
                    64
                }
            } else {
                0
            };
            wav.push(value);
        }
    }

    out.extend_from_slice(b"AUDI");
    out.extend_from_slice(&(4 + wav.len() as u32).to_le_bytes());
    out.extend_from_slice(&audio_type.to_le_bytes());
    out.extend_from_slice(&wav);
    out
}

fn sample_tape() -> Vec<u8> {
    tape_bytes(0, 16, 1, 1)
}

/// Builds a mapper-186 BIOS-like ROM and loads it into an emulator.
fn machine(irq_firmware: bool) -> Emulator {
    let mut rom = vec![0u8; 16 + 262144];
    rom[0..8].copy_from_slice(&[0x4E, 0x45, 0x53, 0x1A, 16, 0, 0xA0, 0xB0]);
    for bank in 0..16 {
        for i in 0..16384 {
            rom[16 + bank * 16384 + i] = bank as u8;
        }
    }
    if irq_firmware {
        // CLI; JMP $8001. IRQ handler captures every decoded byte in CPU RAM.
        rom[16..20].copy_from_slice(&[0x58, 0x4C, 1, 0x80]);
        let handler = [0xAD, 0x00, 0x42, 0xA6, 1, 0x9D, 0, 2, 0xE6, 1, 0x40];
        rom[16 + 0x100..16 + 0x100 + handler.len()].copy_from_slice(&handler);
        rom[16 + 0x3FFC] = 0;
        rom[16 + 0x3FFD] = 0x80;
        rom[16 + 0x3FFE] = 0;
        rom[16 + 0x3FFF] = 0x81;
    }
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&rom, "studybox-test.nes").unwrap();
    emu
}

fn device(tape: bool) -> Emulator {
    let mut emu = machine(false);
    if tape {
        emu.bus_mut()
            .cart
            .mapper
            .insert_study_box_tape(Some(StudyBoxTape::parse(&sample_tape(), "").unwrap()));
    }
    emu
}

fn clock(emu: &mut Emulator, cycles: usize) {
    for _ in 0..cycles {
        let ctx = CpuBusCtx::default();
        let cart = &mut emu.bus_mut().cart;
        cart.mapper.cpu_tick(&mut cart.data, &ctx);
    }
}

fn exp_write(emu: &mut Emulator, addr: u16, value: u8) {
    let ctx = CpuBusCtx::default();
    let cart = &mut emu.bus_mut().cart;
    cart.mapper.cpu_write_exp(&mut cart.data, addr, value, &ctx);
}

fn exp_read(emu: &mut Emulator, addr: u16) -> u8 {
    let ctx = CpuBusCtx::default();
    let cart = &mut emu.bus_mut().cart;
    cart.mapper.cpu_read_exp(&cart.data, addr, &ctx)
}

fn irq(emu: &Emulator) -> bool {
    emu.bus().cart.mapper.irq_line()
}

fn audio_level(emu: &Emulator) -> f32 {
    let cart = &emu.bus().cart;
    cart.mapper.expansion_audio_level(&cart.data)
}

fn command(emu: &mut Emulator, cmd: u8, control: u8) {
    for bit in (0..8).rev() {
        let value = control | (((cmd >> bit) & 1) << 7);
        exp_write(emu, 0x4202, value | 0x10);
        clock(emu, 100);
        exp_write(emu, 0x4202, value);
    }
}

fn save(emu: &Emulator) -> Vec<u8> {
    let mut w = yukines_core::savestate::StateWriter::new();
    emu.bus().cart.mapper.save_state(&mut w);
    w.into_bytes()
}

fn restore(emu: &mut Emulator, state: &[u8], version: i32) -> Result<(), EmuError> {
    let mut r = yukines_core::savestate::StateReader::new(state);
    let cart = &mut emu.bus_mut().cart;
    cart.mapper.load_state(&mut cart.data, &mut r, version)
}

fn parser_case(bits: u32) {
    let tape = StudyBoxTape::parse(&tape_bytes(0, bits, 1, 1), "").unwrap();
    assert_eq!(2, tape.pages.len());
    assert_eq!(1, tape.pages[0].audio_offset);
    assert_eq!(1, tape.pages[1].data[5]);
    assert_eq!(44100, tape.sample_rate);
    assert_eq!(2000, tape.audio.len());
    assert_eq!(0.5f32, tape.audio[0]);
    assert_eq!(
        tape.fingerprint,
        StudyBoxTape::parse(&tape_bytes(0, bits, 1, 1), "")
            .unwrap()
            .fingerprint
    );
}

#[test]
fn parser_reads_decoded_pages_and_mono_pcm__bits_8() {
    parser_case(8);
}

#[test]
fn parser_reads_decoded_pages_and_mono_pcm__bits_16() {
    parser_case(16);
}

#[test]
fn parser_reads_decoded_pages_and_mono_pcm__bits_24() {
    parser_case(24);
}

#[test]
fn parser_reads_decoded_pages_and_mono_pcm__bits_32() {
    parser_case(32);
}

#[test]
fn parser_rejects_truncation_and_out_of_range_offsets() {
    let data = sample_tape();
    for length in [0usize, 11, 13, 19, data.len() - 1] {
        assert!(StudyBoxTape::parse(&data[..length], "").is_err());
    }
    assert!(StudyBoxTape::parse(&tape_bytes(0, 16, 1, 5000), "").is_err());
    let mut bad = data.clone();
    bad[8] = 2;
    assert!(StudyBoxTape::parse(&bad, "").is_err());
}

#[test]
fn parser_reports_unsupported_audio_rather_than_silently_losing_timing() {
    let err = StudyBoxTape::parse(&tape_bytes(1, 16, 1, 1), "").unwrap_err();
    assert!(matches!(err, EmuError::Unsupported(_)), "got {err:?}");
    let err = StudyBoxTape::parse(&tape_bytes(0, 16, 2, 1), "").unwrap_err();
    assert!(matches!(err, EmuError::Unsupported(_)), "got {err:?}");
}

#[test]
fn ram_banks_are_independent_and_fixed_window_aliases_second_chip_bank_zero() {
    let mut emu = machine(false);
    for bank in 0..8u8 {
        emu.bus_mut().cpu_write(0x4200, bank, 0);
        emu.bus_mut().cpu_write(0x5400, bank + 1, 0);
    }
    for bank in 0..8u8 {
        emu.bus_mut().cpu_write(0x4200, bank, 0);
        assert_eq!(bank + 1, emu.bus_mut().cpu_read(0x5400, 0));
    }
    assert_eq!(1, emu.bus_mut().cpu_read(0x4400, 0));
    for bank in 0..4u8 {
        emu.bus_mut().cpu_write(0x4200, bank << 6, 0);
        emu.bus_mut().cpu_write(0x6400, bank + 9, 0);
    }
    for bank in 0..4u8 {
        emu.bus_mut().cpu_write(0x4200, bank << 6, 0);
        assert_eq!(bank + 9, emu.bus_mut().cpu_read(0x6400, 0));
    }
    assert_eq!(1, emu.bus_mut().cpu_read(0x4400, 0));
    exp_write(&mut emu, 0x4201, 7);
    assert_eq!(7, emu.bus_mut().cpu_read(0x8000, 0));
    assert_eq!(0, emu.bus_mut().cpu_read(0xC000, 0));
    assert_eq!(Mirroring::FourScreen, emu.bus().cart.data.mirroring);
}

#[test]
fn bit_handshake_takes_one_hundred_cycles_and_controller_reset_drops_partial_command() {
    let mut emu = device(true);
    exp_write(&mut emu, 0x4202, 0x10);
    clock(&mut emu, 99);
    assert_eq!(0, exp_read(&mut emu, 0x4202));
    clock(&mut emu, 1);
    assert_eq!(0x40, exp_read(&mut emu, 0x4202));
    exp_write(&mut emu, 0x4202, 0x80); // One partial command bit.
    exp_write(&mut emu, 0x4202, 0x20);
    exp_write(&mut emu, 0x4202, 0);
    assert_eq!(0x40, exp_read(&mut emu, 0x4202));
    command(&mut emu, 1, 3);
    clock(&mut emu, 3000000 + 40 + 7820);
    assert_eq!(0xC5, exp_read(&mut emu, 0x4200));
}

#[test]
fn seek_lead_in_data_and_irq_acknowledgements_follow_tape_timing() {
    let mut emu = device(true);
    command(&mut emu, 1, 3);
    clock(&mut emu, 2999999);
    assert_eq!(0x80, exp_read(&mut emu, 0x4201));
    assert!(!irq(&emu));
    clock(&mut emu, 1);
    assert_eq!(0xC0, exp_read(&mut emu, 0x4201));
    assert_eq!(0x80, exp_read(&mut emu, 0x4201));
    clock(&mut emu, 39);
    assert!(!irq(&emu));
    clock(&mut emu, 1);
    assert!(irq(&emu));
    assert_eq!(0xAA, exp_read(&mut emu, 0x4200));
    assert!(!irq(&emu));
    clock(&mut emu, 7819);
    assert!(!irq(&emu));
    clock(&mut emu, 1);
    assert!(irq(&emu));
    assert_eq!(0xC5, exp_read(&mut emu, 0x4200));
    assert!(!irq(&emu));
    clock(&mut emu, 3355);
    assert_eq!(0xAA, exp_read(&mut emu, 0x4200));
    clock(&mut emu, 3355);
    assert_eq!(0x10, exp_read(&mut emu, 0x4200));
    clock(&mut emu, 3355 * 6);
    assert_eq!(0x80, exp_read(&mut emu, 0x4201));
    assert_eq!(0xAA, exp_read(&mut emu, 0x4200));
    assert_eq!(0.0, audio_level(&emu));
}

#[test]
fn decoder_status_and_byte_irq_enable_are_independent_of_lead_in_irq() {
    let mut emu = device(true);
    command(&mut emu, 1, 0);
    clock(&mut emu, 3000040);
    assert!(irq(&emu));
    exp_read(&mut emu, 0x4200);
    clock(&mut emu, 7820);
    assert!(!irq(&emu));
    assert_eq!(0xC5, exp_read(&mut emu, 0x4200));
    exp_write(&mut emu, 0x4202, 3);
    assert_eq!(0xE0, exp_read(&mut emu, 0x4201));
    clock(&mut emu, 3355);
    assert!(irq(&emu));
    exp_write(&mut emu, 0x4202, 3);
    assert!(!irq(&emu));
}

#[test]
fn tape_audio_follows_playback_mute_and_motor() {
    let mut emu = device(true);
    assert_eq!(0.0, audio_level(&emu));
    command(&mut emu, 1, 3);
    clock(&mut emu, 3000040);
    assert!((0.174..=0.176).contains(&audio_level(&emu)));
    exp_write(&mut emu, 0x4202, 7);
    clock(&mut emu, 20);
    assert_eq!(0.0, audio_level(&emu));
    exp_write(&mut emu, 0x4202, 3);
    assert!((0.174..=0.176).contains(&audio_level(&emu)));
    command(&mut emu, 1, 3);
    assert_eq!(0.0, audio_level(&emu));
}

#[test]
fn next_segment_zero_lead_in_and_rewind_resume_at_expected_headers() {
    let mut emu = device(false);
    emu.bus_mut()
        .cart
        .mapper
        .insert_study_box_tape(Some(StudyBoxTape::parse(&tape_bytes(0, 16, 1, 0), "").unwrap()));
    command(&mut emu, 1, 3);
    clock(&mut emu, 3000001);
    assert!(irq(&emu));
    clock(&mut emu, 7820);
    assert_eq!(0xC5, exp_read(&mut emu, 0x4200));
    command(&mut emu, 0x86, 3);
    assert_eq!(0xAA, exp_read(&mut emu, 0x4200));
    clock(&mut emu, 1);
    assert!(irq(&emu));
    exp_read(&mut emu, 0x4200);
    clock(&mut emu, 7820 + 5 * 3355);
    assert_eq!(1, exp_read(&mut emu, 0x4200));
    command(&mut emu, 0, 3);
    clock(&mut emu, 3000001 + 7820 + 5 * 3355);
    assert_eq!(0, exp_read(&mut emu, 0x4200));
}

#[test]
fn empty_or_missing_tape_page_does_not_crash_or_return_fabricated_page() {
    let mut emu = device(false);
    command(&mut emu, 1, 3);
    clock(&mut emu, 3000040);
    assert!(!irq(&emu));
    assert_eq!(0xAA, exp_read(&mut emu, 0x4200));
    emu.bus_mut()
        .cart
        .mapper
        .insert_study_box_tape(Some(StudyBoxTape::parse(&sample_tape(), "").unwrap()));
    command(&mut emu, 3, 3);
    clock(&mut emu, 9000100);
    assert_eq!(0x80, exp_read(&mut emu, 0x4201));
    assert_eq!(0xAA, exp_read(&mut emu, 0x4200));
    command(&mut emu, 0x7F, 3);
    clock(&mut emu, 9000000);
    assert_eq!(0xAA, exp_read(&mut emu, 0x4200));
}

#[test]
fn save_state_restores_partial_command_timers_ram_irq_and_audio() {
    let mut emu = device(true);
    command(&mut emu, 1, 3);
    clock(&mut emu, 3000040 + 7820);
    exp_write(&mut emu, 0x5500, 0xAB);
    let state = save(&emu);
    exp_read(&mut emu, 0x4200);
    clock(&mut emu, 1234);
    exp_write(&mut emu, 0x5500, 0);
    restore(&mut emu, &state, 11).unwrap();
    assert!(irq(&emu));
    assert_eq!(0xAB, exp_read(&mut emu, 0x5500));
    assert_eq!(state, save(&emu));
    let mut other = device(true);
    other.bus_mut().cart.mapper.insert_study_box_tape(Some(
        StudyBoxTape::parse(&tape_bytes(0, 16, 1, 2), "").unwrap(),
    ));
    assert!(restore(&mut other, &state, 11).is_err());
    emu.reset();
    exp_write(&mut emu, 0x4202, 0x90);
    clock(&mut emu, 47);
    let partial = save(&emu);
    clock(&mut emu, 53);
    let expected = save(&emu);
    restore(&mut emu, &partial, 11).unwrap();
    clock(&mut emu, 53);
    assert_eq!(expected, save(&emu));
}

#[test]
fn legacy_mapper_state_preserves_both_old_ram_regions_and_bank_registers() {
    let mut emu = device(true);
    let mut legacy = vec![0u8; 3072 + 4 + 32768];
    legacy[0] = 0x42;
    legacy[3072] = 0xC0;
    legacy[3073] = 7;
    legacy[3076 + 24576] = 0x63;
    restore(&mut emu, &legacy, 10).unwrap();
    assert_eq!(0x42, exp_read(&mut emu, 0x4400));
    let wram = {
        let ctx = CpuBusCtx::default();
        let cart = &mut emu.bus_mut().cart;
        cart.mapper.cpu_read_wram(&cart.data, 0x6000, &ctx)
    };
    assert_eq!(0x63, wram);
    assert_eq!(7, emu.bus_mut().cpu_read(0x8000, 0));
    assert!(!irq(&emu));
}

#[test]
fn whole_machine_state_and_power_cycle_preserve_mounted_tape() {
    let mut emu = machine(false);
    emu.bus_mut()
        .cart
        .mapper
        .insert_study_box_tape(Some(StudyBoxTape::parse(&sample_tape(), "").unwrap()));
    command(&mut emu, 1, 3);
    clock(&mut emu, 3000040 + 1000);
    let state = emu.save_state().unwrap();
    emu.reset();
    assert!(emu.bus().cart.mapper.study_box_tape().is_some());
    assert_eq!(0.0, audio_level(&emu));
    emu.load_state(&state).unwrap();
    assert_eq!(state, emu.save_state().unwrap());
    exp_write(&mut emu, 0x5500, 0xAB);
    emu.soft_reset();
    assert_eq!(0xAB, exp_read(&mut emu, 0x5500));
    emu.reset();
    assert_eq!(0, exp_read(&mut emu, 0x5500));
    emu.eject_study_box_tape();
    assert!(emu.bus().cart.mapper.study_box_tape().is_none());
}

fn bios_file_bytes() -> Vec<u8> {
    let emu = machine(true);
    let prg = emu.bus().cart.data.prg.clone();
    let mut image = vec![0u8; 16 + prg.len()];
    image[0..8].copy_from_slice(&[0x4E, 0x45, 0x53, 0x1A, 16, 0, 0xA0, 0xB0]);
    image[16..].copy_from_slice(&prg);
    image
}

fn opening_cassette(extension: &str) {
    let dir = TempDirGuard::new("studybox-open");
    let bios = dir.join("bios.nes");
    let cassette = dir.join(&format!("lesson{extension}"));
    std::fs::write(&bios, bios_file_bytes()).unwrap();
    std::fs::write(&cassette, sample_tape()).unwrap();

    let mut emu = Emulator::new();
    emu.config.study_box_bios_path = bios.to_string_lossy().to_string();
    emu.config.region_mode = 2;
    emu.config.initial_ram_mode = 1;
    emu.load_rom(&cassette.to_string_lossy()).unwrap();
    assert!(emu.is_study_box());
    let expected_fp = StudyBoxTape::parse(&sample_tape(), "").unwrap().fingerprint;
    assert_eq!(
        expected_fp,
        emu.bus().cart.mapper.study_box_tape().unwrap().fingerprint
    );
    assert_eq!(cassette.to_string_lossy(), emu.cart().data.rom_path);
    assert_eq!(0x8000, emu.cpu().pc);
    assert_eq!(Machine::Pal, emu.bus().machine);
    assert!(emu.bus().ram[..0x800].iter().all(|v| *v == 0xFF));
    let state = emu.save_state().unwrap();
    emu.reset();
    emu.load_state(&state).unwrap();
    assert_eq!(state, emu.save_state().unwrap());
    assert!(emu.bus().cart.mapper.study_box_tape().is_some());
    emu.eject_study_box_tape();
    assert!(emu.bus().cart.mapper.study_box_tape().is_none());
    emu.load_study_box_tape(&cassette.to_string_lossy()).unwrap();
    assert!(emu.bus().cart.mapper.study_box_tape().is_some());
}

#[test]
fn opening_cassette_loads_configured_bios_and_keeps_media_identity__extension_studybox() {
    opening_cassette(".studybox");
}

#[test]
fn opening_cassette_loads_configured_bios_and_keeps_media_identity__extension_studybox_upper() {
    opening_cassette(".STUDYBOX");
}

#[test]
fn invalid_bios_or_cassette_opening_preserves_running_machine() {
    let dir = TempDirGuard::new("studybox-bad-open");
    let cassette = dir.join("lesson.studybox");
    let bios = dir.join("wrong.nes");
    std::fs::write(&cassette, sample_tape()).unwrap();
    let mut rom = bios_file_bytes();
    rom[6] = 0;
    rom[7] = 0;
    std::fs::write(&bios, rom).unwrap();

    let mut emu = machine(false);
    let state = emu.save_state().unwrap();
    // No BIOS configured yet.
    assert!(emu.load_rom(&cassette.to_string_lossy()).is_err());
    emu.config.study_box_bios_path = dir.join("missing.nes").to_string_lossy().to_string();
    assert!(emu.load_rom(&cassette.to_string_lossy()).is_err());
    emu.config.study_box_bios_path = bios.to_string_lossy().to_string();
    assert!(emu.load_rom(&cassette.to_string_lossy()).is_err());
    std::fs::write(&bios, bios_file_bytes()).unwrap();
    std::fs::write(&cassette, [1u8, 2, 3]).unwrap();
    assert!(emu.load_rom(&cassette.to_string_lossy()).is_err());
    assert_eq!(state, emu.save_state().unwrap());
}

#[test]
fn cpu_receives_and_acknowledges_cassette_irqs_without_manual_device_ticks() {
    let mut emu = machine(true);
    emu.bus_mut().cpu_write(0x4017, 0x40, 0); // Isolate cassette IRQs from the APU frame IRQ.
    emu.bus_mut()
        .cart
        .mapper
        .insert_study_box_tape(Some(StudyBoxTape::parse(&sample_tape(), "").unwrap()));
    command(&mut emu, 1, 3);
    for _ in 0..110 {
        emu.step_frame();
    }
    assert_eq!(10, emu.bus().ram[1]); // Lead-in, eight data bytes, end-of-page.
    assert_eq!(
        &[0xAA, 0xC5, 0xAA, 0x10, 0x20, 0x30, 0, 0x55, 0x66, 0xAA],
        &emu.bus().ram[0x200..0x20A]
    );
    assert!(!irq(&emu));
}

#[test]
fn malformed_mount_preserves_existing_tape_and_machine_state() {
    let dir = TempDirGuard::new("studybox-bad-mount");
    let file = dir.join("bad.studybox");
    let mut emu = machine(false);
    emu.bus_mut()
        .cart
        .mapper
        .insert_study_box_tape(Some(StudyBoxTape::parse(&sample_tape(), "").unwrap()));
    command(&mut emu, 1, 3);
    clock(&mut emu, 1500);
    let state = emu.save_state().unwrap();
    std::fs::write(&file, [1u8, 2, 3]).unwrap();
    assert!(emu.load_study_box_tape(&file.to_string_lossy()).is_err());
    assert_eq!(state, emu.save_state().unwrap());
}
