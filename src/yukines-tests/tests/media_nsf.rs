#![allow(non_snake_case)]

//! NSF/NSFE playback tests.

use yukines_core::{Emulator, Machine};
use yukines_tests::TempDirGuard;

#[path = "media_nsf/nsf2.rs"]
mod nsf2;

/// Minimal 1-song NSF: init enables the APU channels, play increments
/// RAM[$0200] once per call.
fn write_nsf(data: &mut Vec<u8>, region: u8, chips: u8, banks: Option<[u8; 8]>) {
    let mut h = vec![0u8; 0x80];
    h[0] = b'N';
    h[1] = b'E';
    h[2] = b'S';
    h[3] = b'M';
    h[4] = 0x1A;
    h[5] = 1; // version
    h[6] = 1; // total songs
    h[7] = 1; // starting song
    h[8] = 0x00;
    h[9] = 0x80; // load $8000
    h[10] = 0x10;
    h[11] = 0x80; // init $8010
    h[12] = 0x40;
    h[13] = 0x80; // play $8040
    h[110] = 0x0E;
    h[111] = 0x41; // NTSC speed ~16666us
    if let Some(banks) = banks {
        h[112..120].copy_from_slice(&banks);
    }
    h[122] = region;
    h[123] = chips;

    let mut image = vec![0xEAu8; 0x80 + 0x8000]; // NOP filler
    image[..0x80].copy_from_slice(&h);
    let b = 0x80; // loaded at $8000 -> data offset = addr - $8000 + 0x80

    // init @ $8010: enable channels FIRST ($4015) - a disabled channel does not
    // reload its length counter (blargg 1-len_ctr) - then start pulse 1 so
    // ReadStatus reports bit0.
    let mut p = b + 0x10;
    let mut emit = |image: &mut Vec<u8>, bytes: &[u8]| {
        for byte in bytes {
            image[p] = *byte;
            p += 1;
        }
    };
    emit(&mut image, &[0xA9, 0x0F]); // LDA #$0F
    emit(&mut image, &[0x8D, 0x15, 0x40]); // STA $4015 enable all
    emit(&mut image, &[0xA9, 0xFF]); // LDA #$FF
    emit(&mut image, &[0x8D, 0x00, 0x40]); // STA $4000 duty/volume
    emit(&mut image, &[0xA9, 0x08]); // LDA #$08
    emit(&mut image, &[0x8D, 0x02, 0x40]); // STA $4002 period low
    emit(&mut image, &[0xA9, 0x08]); // LDA #$08
    emit(&mut image, &[0x8D, 0x03, 0x40]); // STA $4003 -> loads length
    emit(&mut image, &[0x60]); // RTS

    // play @ $8040: INC $0200; RTS
    image[b + 0x40] = 0xEE;
    image[b + 0x41] = 0x00;
    image[b + 0x42] = 0x02;
    image[b + 0x43] = 0x60;

    data.extend_from_slice(&image);
}

fn nsf_bytes(region: u8, chips: u8, banks: Option<[u8; 8]>) -> Vec<u8> {
    let mut data = Vec::new();
    write_nsf(&mut data, region, chips, banks);
    data
}

#[test]
fn init_enables_apu_play_called_per_frame() {
    let dir = TempDirGuard::new("nsf");
    let path = dir.join("yukines_test.nsf");
    std::fs::write(&path, nsf_bytes(0, 0, None)).unwrap();

    let mut emu = Emulator::new();
    emu.load_nsf(&path.to_string_lossy()).unwrap();
    assert!(emu.is_nsf());

    emu.step_frame(); // init + first play
    emu.step_frame();
    emu.step_frame();

    // play ran once per frame
    assert_eq!(3, emu.bus().ram[0x200]);
    // Once the play routine returns, the CPU must idle at the trampoline
    // rather than execute zero-filled RAM as BRK and consume the stack.
    assert_eq!(0x4113, emu.cpu().pc);
    assert_eq!(0xFD, emu.cpu().s);
    // init started pulse 1 (enabled + length loaded); other channels are
    // enabled but have zero length so they correctly report clear
    assert_eq!(0x01, emu.bus_mut().apu.read_status(0) & 0x01);
}

#[test]
fn region_from_header() {
    let dir = TempDirGuard::new("nsf");
    let path = dir.join("yukines_test.nsf");
    std::fs::write(&path, nsf_bytes(1, 0, None)).unwrap();
    let mut emu = Emulator::new();
    emu.load_nsf(&path.to_string_lossy()).unwrap();
    assert_eq!(Machine::Pal, emu.bus().machine);
}

fn region_manual_override(region_mode: u8, expected: Machine) {
    let dir = TempDirGuard::new("nsf");
    let path = dir.join("yukines_test.nsf");
    std::fs::write(&path, nsf_bytes(0, 0, None)).unwrap();
    let mut emu = Emulator::new();
    emu.config.region_mode = region_mode;
    emu.load_nsf(&path.to_string_lossy()).unwrap();
    assert_eq!(expected, emu.bus().machine);
    // The NSF init ABI receives PAL=1 and NTSC/Dendy=0 in X.
    emu.set_nsf_data_byte(0x10, 0x8E); // STX $0201
    emu.set_nsf_data_byte(0x11, 0x01);
    emu.set_nsf_data_byte(0x12, 0x02);
    emu.set_nsf_data_byte(0x13, 0x60); // RTS
    emu.step_frame();
    assert_eq!(
        if expected == Machine::Pal { 1 } else { 0 },
        emu.bus().ram[0x201]
    );
}

#[test]
fn region_manual_override_applies_to_nsf__regionmode_1_expected_ntsc() {
    region_manual_override(1, Machine::Ntsc);
}

#[test]
fn region_manual_override_applies_to_nsf__regionmode_2_expected_pal() {
    region_manual_override(2, Machine::Pal);
}

#[test]
fn region_manual_override_applies_to_nsf__regionmode_3_expected_dendy() {
    region_manual_override(3, Machine::Dendy);
}

#[test]
fn bankswitched_window_reads() {
    let dir = TempDirGuard::new("nsf");
    let path = dir.join("yukines_test.nsf");
    // banks = {5,0,...}: page at $8000 = ROM page 5 (offset 5*0x1000)
    let mut banks = [0u8; 8];
    banks[0] = 5;
    std::fs::write(&path, nsf_bytes(0, 0, Some(banks))).unwrap();
    let mut emu = Emulator::new();
    emu.load_nsf(&path.to_string_lossy()).unwrap();
    // mark a byte in page 5 of the data image
    emu.set_nsf_data_byte(5 * 0x1000, 0xAB); // $8000 = page-5 base
    let addr = 0x8000u16;
    let cart = &mut emu.bus_mut().cart;
    let ctx = Default::default();
    assert_eq!(0xAB, cart.mapper.cpu_read(&cart.data, addr, &ctx));
}

#[test]
fn vrc6_chip_wired() {
    let dir = TempDirGuard::new("nsf");
    let path = dir.join("yukines_test.nsf");
    std::fs::write(&path, nsf_bytes(0, 0x01, None)).unwrap();
    let mut emu = Emulator::new();
    emu.load_nsf(&path.to_string_lossy()).unwrap();
    assert!(emu.bus().cart.mapper.wants_audio_clock());
    // write a VRC6 register through the bus; must not throw and must produce a
    // non-silent expansion level after enabling the channel
    emu.bus_mut().cpu_write(0x9000, 0xFF, 0); // pulse 1 duty+volume
    emu.bus_mut().cpu_write(0x9001, 0x7F, 0); // period low
    emu.bus_mut().cpu_write(0x9002, 0x80, 0); // period high + enable
    for _ in 0..200 {
        emu.step_cpu(); // clock the chip
    }
    let level = {
        let cart = &emu.bus().cart;
        cart.mapper.expansion_audio_level(&cart.data)
    };
    assert_ne!(0.0f32, level);
}

#[test]
fn save_state_rejected_for_nsf() {
    let dir = TempDirGuard::new("nsf");
    let path = dir.join("yukines_test.nsf");
    std::fs::write(&path, nsf_bytes(0, 0, None)).unwrap();
    let mut emu = Emulator::new();
    emu.load_nsf(&path.to_string_lossy()).unwrap();
    assert!(emu.save_state().is_err());
}

#[test]
fn nsfe_loads_through_emulator() {
    let dir = TempDirGuard::new("nsfe");
    let path = dir.join("yukines_test.nsfe");

    // build NSFE with INFO/BANK/TITLE/plst/DATA chunks reusing the NSF code body
    let mut nsf_code = vec![0u8; 0x100];
    // init @ $8010 (offset 0x10): LDA #$0F; STA $4015; RTS
    nsf_code[0x10] = 0xA9;
    nsf_code[0x11] = 0x0F;
    nsf_code[0x12] = 0x8D;
    nsf_code[0x13] = 0x15;
    nsf_code[0x14] = 0x40;
    nsf_code[0x15] = 0x60;
    // play @ $8040 (offset 0x40): INC $0200; RTS
    nsf_code[0x40] = 0xEE;
    nsf_code[0x41] = 0x00;
    nsf_code[0x42] = 0x02;
    nsf_code[0x43] = 0x60;

    let mut data: Vec<u8> = Vec::new();
    data.extend_from_slice(b"NSFE");
    let chunk = |data: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]| {
        data.extend_from_slice(id);
        let len = payload.len() as u32;
        data.extend_from_slice(&len.to_le_bytes());
        data.extend_from_slice(payload);
    };
    chunk(
        &mut data,
        b"INFO",
        &[0x00, 0x80, 0x10, 0x80, 0x40, 0x80, 0x01, 0x00],
    );
    chunk(&mut data, b"BANK", &[0u8; 8]);
    chunk(&mut data, b"titl", b"Test Song");
    chunk(&mut data, b"plst", &[0u8]);
    chunk(&mut data, b"DATA", &nsf_code);
    chunk(&mut data, b"NEND", &[]);
    std::fs::write(&path, data).unwrap();

    let mut emu = Emulator::new();
    emu.load_nsf(&path.to_string_lossy()).unwrap();
    assert!(emu.is_nsf());
    assert_eq!("Test Song", emu.nsf.as_ref().unwrap().header.title.trim_end_matches('\0'));

    emu.step_frame(); // init + first play call
    emu.step_frame();
    assert_eq!(2, emu.bus().ram[0x200]);
}

#[test]
fn nsfe_plst_sets_total_songs() {
    let dir = TempDirGuard::new("nsfe_plst");
    let path = dir.join("multi_track.nsfe");

    let mut nsf_code = vec![0u8; 0x100];
    nsf_code[0x10] = 0x60; // init: RTS
    nsf_code[0x40] = 0x60; // play: RTS

    let mut data: Vec<u8> = Vec::new();
    data.extend_from_slice(b"NSFE");
    let chunk = |data: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]| {
        data.extend_from_slice(id);
        data.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        data.extend_from_slice(payload);
    };
    chunk(
        &mut data,
        b"INFO",
        &[0x00, 0x80, 0x10, 0x80, 0x40, 0x80, 0x00, 0x00],
    );
    chunk(&mut data, b"titl", b"Playlist Album");
    chunk(&mut data, b"plst", &[0u8, 1, 2, 3, 4]);
    chunk(&mut data, b"DATA", &nsf_code);
    chunk(&mut data, b"NEND", &[]);
    std::fs::write(&path, &data).unwrap();

    let mut emu = Emulator::new();
    emu.load_nsf(&path.to_string_lossy()).unwrap();
    assert!(emu.is_nsf());
    assert_eq!(5, emu.nsf.as_ref().unwrap().header.total_songs);
}

// ---------------- FDS-expansion NSF (the two `FdsTests` cases) ----------------

fn nsf_fds_has_writable_ram_bank_copies_and_audio(banked: bool) {
    let dir = TempDirGuard::new("nsf_fds");
    let path = dir.join("yukines_test.nsf");

    let mut h = vec![0u8; 0x80];
    h[0] = b'N';
    h[1] = b'E';
    h[2] = b'S';
    h[3] = b'M';
    h[4] = 0x1A;
    h[5] = 1;
    h[6] = 1;
    h[7] = 1;
    h[8] = 0x00;
    h[9] = 0x60; // load $6000
    h[10] = 0x10;
    h[11] = 0x80;
    h[12] = 0x40;
    h[13] = 0x80;
    h[112] = 1; // bank 0
    h[118] = 0; // bank 6
    h[122] = 0;
    h[123] = 4; // FDS
    if !banked {
        for b in &mut h[112..120] {
            *b = 0;
        }
    }
    let mut rom = vec![0u8; 8192];
    rom[4096..8192].fill(0x33);
    let mut image = h;
    image.extend_from_slice(&rom);
    std::fs::write(&path, image).unwrap();

    let mut emu = Emulator::new();
    emu.load_nsf(&path.to_string_lossy()).unwrap();

    emu.bus_mut().cpu_write(0x9000, 0x77, 0);
    assert_eq!(0x77, emu.bus_mut().cpu_read(0x9000, 0));
    emu.bus_mut().cpu_write(0x6000, 0x55, 0);
    assert_eq!(0x55, emu.bus_mut().cpu_read(0x6000, 0));
    emu.bus_mut().cpu_write(0x5FF6, 1, 0);
    assert_eq!(0x33, emu.bus_mut().cpu_read(0x6000, 0));
    emu.bus_mut().cpu_write(0x4089, 128, 0);
    emu.bus_mut().cpu_write(0x4040, 63, 0);
    emu.bus_mut().cpu_write(0x4080, 0xA0, 0);
    emu.bus_mut().cpu_write(0x4089, 0, 0);
    {
        let cart = &mut emu.bus_mut().cart;
        cart.mapper.audio_clock(Machine::Ntsc);
        let level = cart.mapper.expansion_audio_level(&cart.data);
        assert!(level > 0.0);
    }
    assert_eq!(32, emu.bus_mut().cpu_read(0x4090, 0) & 63);
    let gains = [0.0f32; yukines_core::audio::AudioChannel::COUNT];
    let mixed = {
        let cart = &emu.bus().cart;
        cart.mapper.mix_expansion_audio(&cart.data, &gains)
    };
    assert_eq!(0.0, mixed);
}

#[test]
fn nsf_fds_has_writable_ram_bank_copies_and_audio__banked_false() {
    nsf_fds_has_writable_ram_bank_copies_and_audio(false);
}

#[test]
fn nsf_fds_has_writable_ram_bank_copies_and_audio__banked_true() {
    nsf_fds_has_writable_ram_bank_copies_and_audio(true);
}

#[test]
fn nsf_switching_tracks_silences_previous_apu_dmc_and_expansion_audio() {
    let dir = TempDirGuard::new("nsf_track_switch_silence");
    let path = dir.join("switch_silence.nsf");

    // 2-song NSF with VRC6 enabled.
    // INIT ($8010): if A == 0, turn on loud Pulse 1 + Noise + DMC ($4011=$7F) + VRC6 Pulse 1.
    // if A != 0, immediately RTS without touching any audio registers.
    // PLAY ($8040): RTS.
    let mut code = vec![0xEAu8; 0x80];
    let init: &[u8] = &[
        0xC9, 0x00, // CMP #$00
        0xD0, 0x26, // BNE rts (offset +38 -> $803A)
        // Pulse 1: constant vol 15, period $080
        0xA9, 0xBF, 0x8D, 0x00, 0x40, // LDA #$BF; STA $4000
        0xA9, 0x80, 0x8D, 0x02, 0x40, // LDA #$80; STA $4002
        0xA9, 0xF8, 0x8D, 0x03, 0x40, // LDA #$F8; STA $4003
        // Noise: constant vol 15
        0xA9, 0x3F, 0x8D, 0x0C, 0x40, // LDA #$3F; STA $400C
        0xA9, 0x04, 0x8D, 0x0E, 0x40, // LDA #$04; STA $400E
        0xA9, 0xF8, 0x8D, 0x0F, 0x40, // LDA #$F8; STA $400F
        // DMC direct load $7F
        0xA9, 0x7F, 0x8D, 0x11, 0x40, // LDA #$7F; STA $4011
        // VRC6 Pulse 1: max vol, enabled
        0xA9, 0x8F, 0x8D, 0x00, 0x90, // LDA #$8F; STA $9000
        0xA9, 0x40, 0x8D, 0x01, 0x90, // LDA #$40; STA $9001
        0xA9, 0x80, 0x8D, 0x02, 0x90, // LDA #$80; STA $9002
        0x60, // RTS ($803A)
    ];
    // Fix exact BNE branch offset to the trailing RTS.
    let mut init_vec = init.to_vec();
    init_vec[3] = (init_vec.len() - 5) as u8;
    code[0x10..0x10 + init_vec.len()].copy_from_slice(&init_vec);
    code[0x40] = 0x60; // PLAY: RTS

    let mut header = vec![0u8; 0x80];
    header[0..5].copy_from_slice(b"NESM\x1A");
    header[5] = 1; // version
    header[6] = 2; // 2 songs
    header[7] = 1; // starting song 1
    header[8] = 0x00;
    header[9] = 0x80; // load $8000
    header[10] = 0x10;
    header[11] = 0x80; // init $8010
    header[12] = 0x40;
    header[13] = 0x80; // play $8040
    header[123] = 0x01; // VRC6
    header.extend_from_slice(&code);
    std::fs::write(&path, &header).unwrap();

    let mut emu = Emulator::new();
    emu.load_nsf(&path.to_string_lossy()).unwrap();

    // Run song 1 and verify loud output + active DMC/VRC6.
    let mut samples = vec![0i16; 4096];
    let mut song1_peak = 0i32;
    for _ in 0..3 {
        emu.step_frame();
        let n = emu.bus_mut().apu.read_samples(&mut samples);
        for &s in &samples[..n] {
            song1_peak = song1_peak.max(i32::from(s).abs());
        }
    }
    assert!(
        song1_peak > 1000,
        "expected loud audio on track 1, got peak {song1_peak}"
    );
    assert_eq!(emu.bus().apu.dmc_counter, 63);

    // Switch to silent song 2. No pop, no residual APU/DMC/VRC6 audio may survive.
    emu.nsf_select_song(2);
    for frame in 0..2 {
        emu.step_frame();
        let n = emu.bus_mut().apu.read_samples(&mut samples);
        assert!(n > 0);
        let peak = samples[..n]
            .iter()
            .map(|&s| i32::from(s).abs())
            .max()
            .unwrap_or(0);
        assert_eq!(
            peak, 0,
            "residual audio or pop leaked into track 2 frame {frame}: peak={peak}"
        );
    }
    assert_eq!(emu.bus().apu.dmc_counter, 0);
    let exp_level = {
        let cart = &emu.bus().cart;
        cart.mapper.expansion_audio_level(&cart.data)
    };
    assert_eq!(exp_level, 0.0);
}
