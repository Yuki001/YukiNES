//! Integration tests for composite NTSC/PAL video synthesis, VS System & DIP
//! switches, FDS QuickDisk / auto-insert / load detection, and Run-Ahead.

use yukines_bridge::{CompositeVideoMode, FrameInput, HostSession, LiveConfig};
use yukines_core::ppu::{
    CompositeDecoder, COMPOSITE_HEIGHT, COMPOSITE_WIDTH, FB_HEIGHT, FB_WIDTH,
};
use yukines_core::rom::fds::{self, BIOS_SIZE, QD_SIDE_SIZE};
use yukines_core::{Emulator, Machine};

fn rgb_channels(argb: u32) -> (u8, u8, u8) {
    (
        ((argb >> 16) & 0xFF) as u8,
        ((argb >> 8) & 0xFF) as u8,
        (argb & 0xFF) as u8,
    )
}

fn fill_raw_screen(color: u8) -> Box<[u16; FB_WIDTH * FB_HEIGHT]> {
    Box::new([u16::from(color & 0x3F); FB_WIDTH * FB_HEIGHT])
}

/// Builds a minimal 16 KiB NROM-128 iNES 2.0 ROM executing `prg_code` at `$8000`.
fn build_nrom(prg_code: &[u8], flags7: u8, byte13: u8) -> Vec<u8> {
    let mut rom = vec![0u8; 16 + 16384 + 8192];
    rom[0..4].copy_from_slice(b"NES\x1a");
    rom[4] = 1; // 16 KiB PRG
    rom[5] = 1; // 8 KiB CHR
    rom[6] = 0;
    rom[7] = flags7 | 0x08; // NES 2.0 identifier
    rom[13] = byte13;
    let prg = &mut rom[16..16 + 16384];
    prg[..prg_code.len()].copy_from_slice(prg_code);
    // Reset vector -> $8000, NMI -> $8000 (or overridden by caller in prg_code)
    prg[0x3FFC] = 0x00;
    prg[0x3FFD] = 0x80;
    prg[0x3FFA] = 0x00;
    prg[0x3FFB] = 0x80;
    rom
}

#[test]
fn composite_ntsc_svideo_and_pal_color_accuracy() {
    let mut decoder = CompositeDecoder::new();

    for (mode, machine) in [
        (CompositeVideoMode::NtscComposite, Machine::Ntsc),
        (CompositeVideoMode::NtscSVideo, Machine::Ntsc),
        (CompositeVideoMode::PalComposite, Machine::Pal),
    ] {
        // Black ($0F)
        let raw = fill_raw_screen(0x0F);
        decoder.decode(&raw, mode, machine, 0, 0, false);
        assert_eq!(decoder.pixels().len(), COMPOSITE_WIDTH * COMPOSITE_HEIGHT);
        let (r, g, b) = rgb_channels(decoder.pixels()[120 * COMPOSITE_WIDTH + 256]);
        assert!(r < 12 && g < 12 && b < 12, "{mode:?} black got ({r},{g},{b})");

        // White ($20)
        let raw = fill_raw_screen(0x20);
        decoder.decode(&raw, mode, machine, 0, 0, false);
        let (r, g, b) = rgb_channels(decoder.pixels()[120 * COMPOSITE_WIDTH + 256]);
        assert!(r > 235 && g > 235 && b > 235, "{mode:?} white got ({r},{g},{b})");

        // Red ($16)
        let raw = fill_raw_screen(0x16);
        decoder.decode(&raw, mode, machine, 0, 0, false);
        let (r, g, b) = rgb_channels(decoder.pixels()[120 * COMPOSITE_WIDTH + 256]);
        assert!(r > g.saturating_add(40) && r > b.saturating_add(40), "{mode:?} red got ({r},{g},{b})");

        // Green ($1A)
        let raw = fill_raw_screen(0x1A);
        decoder.decode(&raw, mode, machine, 0, 0, false);
        let (r, g, b) = rgb_channels(decoder.pixels()[120 * COMPOSITE_WIDTH + 256]);
        assert!(g > r.saturating_add(30) && g > b.saturating_add(30), "{mode:?} green got ({r},{g},{b})");

        // Blue ($12)
        let raw = fill_raw_screen(0x12);
        decoder.decode(&raw, mode, machine, 0, 0, false);
        let (r, g, b) = rgb_channels(decoder.pixels()[120 * COMPOSITE_WIDTH + 256]);
        assert!(b > r.saturating_add(40) && b > g.saturating_add(40), "{mode:?} blue got ({r},{g},{b})");

        // Yellow ($28)
        let raw = fill_raw_screen(0x28);
        decoder.decode(&raw, mode, machine, 0, 0, false);
        let (r, g, b) = rgb_channels(decoder.pixels()[120 * COMPOSITE_WIDTH + 256]);
        assert!(r > b.saturating_add(50) && g > b.saturating_add(40), "{mode:?} yellow got ({r},{g},{b})");
    }
}

#[test]
fn composite_ntsc_artifact_crosstalk_vs_svideo_and_merge_fields() {
    // Alternating 1-pixel white/black vertical stripes create strong NTSC chroma
    // artifacts in composite mode, but remain neutral gray in S-Video.
    let mut raw = Box::new([0x0Fu16; FB_WIDTH * FB_HEIGHT]);
    for y in 0..FB_HEIGHT {
        for x in 0..FB_WIDTH {
            raw[y * FB_WIDTH + x] = if (x & 1) == 0 { 0x20 } else { 0x0F };
        }
    }
    let mut decoder = CompositeDecoder::new();

    decoder.decode(&raw, CompositeVideoMode::NtscComposite, Machine::Ntsc, 0, 0, false);
    let f0: Vec<u32> = decoder.pixels()[120 * COMPOSITE_WIDTH + 100..120 * COMPOSITE_WIDTH + 200].to_vec();
    let max_chroma_comp = f0
        .iter()
        .map(|&px| {
            let (r, g, b) = rgb_channels(px);
            r.max(g).max(b) - r.min(g).min(b)
        })
        .max()
        .unwrap_or(0);
    assert!(
        max_chroma_comp > 25,
        "expected NTSC composite artifact colors on 1px stripes, max delta={max_chroma_comp}"
    );

    // Dot crawl shifts the decoded waveform between consecutive phases.
    decoder.decode(&raw, CompositeVideoMode::NtscComposite, Machine::Ntsc, 4, 0, false);
    let f1: Vec<u32> = decoder.pixels()[120 * COMPOSITE_WIDTH + 100..120 * COMPOSITE_WIDTH + 200].to_vec();
    assert_ne!(f0, f1, "NTSC composite phase should advance across frames");

    // S-Video separates luma from chroma so pure B/W stripes stay achromatic.
    decoder.decode(&raw, CompositeVideoMode::NtscSVideo, Machine::Ntsc, 0, 0, false);
    let max_chroma_svideo = decoder.pixels()[120 * COMPOSITE_WIDTH + 100..120 * COMPOSITE_WIDTH + 200]
        .iter()
        .map(|&px| {
            let (r, g, b) = rgb_channels(px);
            r.max(g).max(b) - r.min(g).min(b)
        })
        .max()
        .unwrap_or(0);
    assert!(
        max_chroma_svideo <= 2,
        "S-Video should not introduce chroma crosstalk on B/W stripes, max delta={max_chroma_svideo}"
    );

    // The initial field falls back to phase 4, which is also its dot-skip partner.
    decoder.decode(&raw, CompositeVideoMode::NtscComposite, Machine::Ntsc, 0, 0, true);
    let merged_even: Vec<u32> = decoder.pixels()[120 * COMPOSITE_WIDTH + 100..120 * COMPOSITE_WIDTH + 200].to_vec();
    decoder.decode(&raw, CompositeVideoMode::NtscComposite, Machine::Ntsc, 4, 0, true);
    let merged_odd: Vec<u32> = decoder.pixels()[120 * COMPOSITE_WIDTH + 100..120 * COMPOSITE_WIDTH + 200].to_vec();
    assert_ne!(f0, merged_even);
    assert_eq!(merged_even, merged_odd, "merged static NTSC frames must be parity-invariant");

    // Without a dot skip, the next frame starts at phase 8 and must blend with 4.
    let ntsc = CompositeVideoMode::NtscComposite;
    let row = 120 * COMPOSITE_WIDTH..121 * COMPOSITE_WIDTH;
    decoder.decode(&raw, ntsc, Machine::Ntsc, 8, 4, true);
    let merged_no_skip = decoder.pixels()[row.clone()].to_vec();
    decoder.decode(&raw, ntsc, Machine::Ntsc, 4, 8, true);
    assert_eq!(decoder.pixels()[row.clone()], merged_no_skip);
    decoder.decode(&raw, ntsc, Machine::Ntsc, 8, 0, true);
    assert_ne!(decoder.pixels()[row], merged_no_skip);
}

#[test]
fn ntsc_composite_phase_history_survives_run_ahead() {
    let mut emu = Emulator::new();
    let rom = build_nrom(&[0x4C, 0x00, 0x80], 0, 0);
    emu.load_rom_from_bytes(&rom, "phase_history.nes").unwrap();
    emu.set_composite_video(CompositeVideoMode::NtscComposite, true);
    for _ in 0..3 {
        emu.step_frame();
    }
    let real_pixels = emu.frame_view().pixels.to_vec();
    let mut state = Vec::new();
    let mut predicted = Vec::new();
    assert!(emu
        .speculate_run_ahead(1, &mut state, &mut predicted)
        .unwrap()
        .is_some());
    let ppu = &emu.bus_mut().ppu;
    assert_eq!((ppu.composite_phase, ppu.prev_composite_phase), (8, 4));
    assert_eq!(emu.frame_view().pixels, real_pixels);
}

#[test]
fn composite_run_ahead_matches_every_predicted_frame_and_restores_live_output() {
    // Change the backdrop on each NMI so a stale frame cannot pass.
    let code = [
        0xa9, 0x80, 0x8d, 0, 0x20, // enable NMI
        0x4c, 5, 0x80, // wait
        0xe6, 0, // NMI at $8008, increment the color index
        0xa9, 0x3f, 0x8d, 6, 0x20, 0xa9, 0, 0x8d, 6, 0x20, // point at $3f00
        0xa5, 0, 0x29, 0x0f, 0x09, 0x10, 0x8d, 7, 0x20, // write the backdrop
        0xa9, 0, 0x8d, 6, 0x20, 0x8d, 6, 0x20, 0x40, // restore v and return
    ];
    let mut rom = build_nrom(&code, 0, 0);
    rom[16 + 0x3ffa] = 8;

    for (region, mode, merge, bleed) in [
        (0, CompositeVideoMode::NtscComposite, true, 0),
        (0, CompositeVideoMode::NtscSVideo, false, 37),
        (1, CompositeVideoMode::Auto, true, -48),
        (3, CompositeVideoMode::PalComposite, false, 0),
    ] {
        rom[12] = region;
        let mut emu = Emulator::new();
        emu.load_rom_from_bytes(&rom, "predicted.nes").unwrap();
        emu.set_composite_video(mode, merge);
        emu.set_color_settings(yukines_core::VideoColorSettings {
            bleed,
            ..Default::default()
        });
        let mut samples = [0; 4096];
        let step = |emu: &mut Emulator, pcm: &mut [i16]| {
            emu.step_frame();
            emu.bus_mut().apu.read_samples(pcm);
        };
        for _ in 0..3 {
            step(&mut emu, &mut samples);
        }
        let mut scratch = Vec::new();
        let mut predicted = Vec::new();
        for count in 1..=4 {
            let live = emu.frame_view().pixels.to_vec();
            let phase = emu.composite_phases();
            let state = emu.save_state().unwrap();
            let dims = emu.speculate_run_ahead(count, &mut scratch, &mut predicted).unwrap();
            assert_eq!(dims, Some((COMPOSITE_WIDTH as u32, COMPOSITE_HEIGHT as u32)));
            assert_eq!(emu.composite_phases(), phase);
            assert!(emu.frame_view().pixels == live);
            assert!(emu.save_state().unwrap() == state);
            for _ in 0..count {
                step(&mut emu, &mut samples);
            }
            assert!(predicted != live, "{mode:?} {count}");
            assert!(emu.frame_view().pixels == predicted, "{mode:?} {count}");
        }
    }
}

#[test]
fn composite_pal_delay_line_blends_adjacent_rows_and_preserves_solid_hue() {
    let mut decoder = CompositeDecoder::new();
    // Verify U-axis symmetry across ALL 12 hues and ALL 8 emphasis combinations:
    // even and odd PAL scanlines must match after V-alternation & 1H delay line.
    for hue in 1..=12u16 {
        let raw = Box::new([0x10u16 | hue; FB_WIDTH * FB_HEIGHT]);
        decoder.decode(&raw, CompositeVideoMode::PalComposite, Machine::Pal, 0, 0, false);
        let even_px = rgb_channels(decoder.pixels()[40 * COMPOSITE_WIDTH + 256]);
        let odd_px = rgb_channels(decoder.pixels()[41 * COMPOSITE_WIDTH + 256]);
        assert!(
            even_px.0.abs_diff(odd_px.0) <= 2
                && even_px.1.abs_diff(odd_px.1) <= 2
                && even_px.2.abs_diff(odd_px.2) <= 2,
            "PAL hue {hue} even/odd mismatch: even={even_px:?} odd={odd_px:?}"
        );
    }
    for emph in 1..=7u16 {
        let raw = Box::new([0x20u16 | (emph << 6); FB_WIDTH * FB_HEIGHT]);
        decoder.decode(&raw, CompositeVideoMode::PalComposite, Machine::Pal, 0, 0, false);
        let even_px = rgb_channels(decoder.pixels()[40 * COMPOSITE_WIDTH + 256]);
        let odd_px = rgb_channels(decoder.pixels()[41 * COMPOSITE_WIDTH + 256]);
        assert!(
            even_px.0.abs_diff(odd_px.0) <= 2
                && even_px.1.abs_diff(odd_px.1) <= 2
                && even_px.2.abs_diff(odd_px.2) <= 2,
            "PAL emphasis {emph} even/odd mismatch: even={even_px:?} odd={odd_px:?}"
        );
    }

    // Put a green row right below a red row; the 1H delay line blends their chroma.
    let mut raw = Box::new([0x16u16; FB_WIDTH * FB_HEIGHT]);
    for x in 0..FB_WIDTH {
        raw[40 * FB_WIDTH + x] = 0x16; // red
        raw[41 * FB_WIDTH + x] = 0x1A; // green
        raw[42 * FB_WIDTH + x] = 0x1A; // green
    }
    decoder.decode(&raw, CompositeVideoMode::PalComposite, Machine::Pal, 0, 0, false);
    let blended = rgb_channels(decoder.pixels()[41 * COMPOSITE_WIDTH + 256]);
    let pure_green = rgb_channels(decoder.pixels()[42 * COMPOSITE_WIDTH + 256]);
    assert!(
        blended.0 > pure_green.0 + 10,
        "PAL 1H delay line should blend previous red row chroma into row 41: blended={blended:?} pure={pure_green:?}"
    );

    // PAL white ($20) with single emphasis must retain a visible chromatic tint
    // after 1H delay-line averaging (not cancel out on alternating odd lines).
    let emph_white = Box::new([0x20u16 | (1 << 6); FB_WIDTH * FB_HEIGHT]);
    decoder.decode(&emph_white, CompositeVideoMode::PalComposite, Machine::Pal, 0, 0, false);
    let (r, g, b) = rgb_channels(decoder.pixels()[41 * COMPOSITE_WIDTH + 256]);
    let chroma_span = r.max(g).max(b) - r.min(g).min(b);
    assert!(
        chroma_span >= 8,
        "PAL emphasis chroma should survive 1H delay line: got ({r},{g},{b})"
    );
}

#[test]
fn vs_system_dip_switches_coins_service_and_protection() {
    // Simple infinite loop ROM configured as VS System (console_type = 1) with
    // RBI Baseball protection (vs_hardware_type = 1 in high nibble of byte 13).
    let code = [0x4C, 0x00, 0x80]; // JMP $8000
    let rom = build_nrom(&code, 0x01, 0x10); // flags7=1 (VS), byte13=0x10 (hw=1 RBI)

    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&rom, "vs_rbi_test.nes").unwrap();
    assert!(emu.is_vs_system());
    assert!(emu.set_dip_switch(0xA5)); // bits 0,2,5,7 -> $4016 D3=1,D4=0; $4017 = 0xA4
    assert_eq!(emu.dip_switch(), 0xA5);

    emu.insert_vs_coin(0);
    emu.insert_vs_coin(1);
    emu.press_vs_service_button();

    let v4016 = emu.bus_mut().cpu_read(0x4016, 0);
    let v4017 = emu.bus_mut().cpu_read(0x4017, 0);
    assert_eq!(v4016 & 0x7C, 0x04 | 0x08 | 0x20 | 0x40, "got $4016={v4016:#04X}");
    assert_eq!(v4017 & 0xFC, 0xA4, "got $4017={v4017:#04X}");

    // RBI Baseball protection table: $5E00 and mirror $5600 reset counter;
    // $5E01 and mirror $5601 yield 0,0,0,0,0xB4...
    let _ = emu.bus_mut().cpu_read(0x5E00, 0);
    let seq: Vec<u8> = (0..5).map(|_| emu.bus_mut().cpu_read(0x5E01, 0)).collect();
    assert_eq!(seq, vec![0x00, 0x00, 0x00, 0x00, 0xB4]);
    let _ = emu.bus_mut().cpu_read(0x5600, 0);
    let mirror_seq: Vec<u8> = (0..5).map(|_| emu.bus_mut().cpu_read(0x5601, 0)).collect();
    assert_eq!(mirror_seq, vec![0x00, 0x00, 0x00, 0x00, 0xB4]);

    // Four Score and FamicomFourPlayer must not hide VS DIP/coin/service lines
    // or inject D1 onto VS `$4016`.
    emu.bus_mut().input.controller_mode = yukines_core::input::ControllerMode::FourScore;
    let fs_4016 = emu.bus_mut().cpu_read(0x4016, 0);
    let fs_4017 = emu.bus_mut().cpu_read(0x4017, 0);
    assert_eq!(fs_4016 & 0x7C, 0x04 | 0x08 | 0x20 | 0x40);
    assert_eq!(fs_4017 & 0xFC, 0xA4);

    emu.bus_mut().input.controller_mode = yukines_core::input::ControllerMode::FamicomFourPlayer;
    emu.bus_mut().input.controller3.set_buttons(0xFF);
    emu.bus_mut().cpu_write(0x4016, 1, 0);
    emu.bus_mut().cpu_write(0x4016, 0, 0);
    let fc_4016 = emu.bus_mut().cpu_read(0x4016, 0);
    assert_eq!(fc_4016 & 0x02, 0, "VS $4016 D1 must stay 0 even in FamicomFourPlayer mode");

    // Coin/service pulses expire after 4 frames.
    for _ in 0..4 {
        emu.step_frame();
    }
    let after = emu.bus_mut().cpu_read(0x4016, 0);
    assert_eq!(after & 0x64, 0, "coin/service pulses should clear after 4 frames");

    // Verify TKO Boxing (hw=2) and Super Xevious (hw=3) address-decoded protection
    // AND save-state round-trip of mid-sequence protection progress.
    let rom_tko = build_nrom(&code, 0x01, 0x20);
    emu.load_rom_from_bytes(&rom_tko, "vs_tko_test.nes").unwrap();
    let _ = emu.bus_mut().cpu_read(0x5E00, 0);
    assert_eq!(emu.bus_mut().cpu_read(0x5E01, 0), 0xFF);
    let tko_mid_state = emu.save_state().unwrap();
    assert_eq!(emu.bus_mut().cpu_read(0x5E01, 0), 0xBF);
    assert_eq!(emu.bus_mut().cpu_read(0x5E01, 0), 0xB7);
    emu.load_state(&tko_mid_state).unwrap();
    assert_eq!(
        emu.bus_mut().cpu_read(0x5E01, 0),
        0xBF,
        "TKO protection counter must survive save_state/load_state"
    );

    let rom_xev = build_nrom(&code, 0x01, 0x30);
    emu.load_rom_from_bytes(&rom_xev, "vs_xev_test.nes").unwrap();
    assert_eq!(emu.bus_mut().cpu_read(0x54FF, 0), 0x05);
    assert_eq!(emu.bus_mut().cpu_read(0x54FF, 0), 0x05);
    assert_eq!(emu.bus_mut().cpu_read(0x5678, 0), 0x01);
    assert_eq!(emu.bus_mut().cpu_read(0x578F, 0), 0x89);
    assert_eq!(emu.bus_mut().cpu_read(0x5567, 0), 0x37); // toggles latch on
    let xev_latched_state = emu.save_state().unwrap();
    assert_eq!(emu.bus_mut().cpu_read(0x5678, 0), 0x00);
    assert_eq!(emu.bus_mut().cpu_read(0x578F, 0), 0xD1);
    assert_eq!(emu.bus_mut().cpu_read(0x5567, 0), 0x3E); // toggles latch off
    emu.load_state(&xev_latched_state).unwrap();
    assert_eq!(
        emu.bus_mut().cpu_read(0x5678, 0),
        0x00,
        "Super Xevious latch must survive save_state/load_state"
    );
    assert_eq!(emu.bus_mut().cpu_read(0x578F, 0), 0xD1);

    // HostSession DIP switch survives hard reset.
    let mut session = HostSession::new();
    session.load_bytes(&rom, "vs_rbi_test.nes").unwrap();
    assert!(session.is_vs_system());
    assert!(session.set_dip_switch(0x5A));
    session.reset().unwrap();
    assert_eq!(session.dip_switch(), 0x5A);
}

fn build_qd_side(side_number: u8) -> Vec<u8> {
    let mut side = vec![0u8; QD_SIDE_SIZE];
    // Block 1 (56 bytes): 0x01 + "*NINTENDO-HVC*" + metadata
    let mut pos = 0usize;
    let mut push_block = |block: &[u8]| {
        side[pos..pos + block.len()].copy_from_slice(block);
        let mut c = fds::crc(0, 0x80);
        for &b in block {
            c = fds::crc(c, b);
        }
        side[pos + block.len()] = c as u8;
        side[pos + block.len() + 1] = (c >> 8) as u8;
        pos += block.len() + 2;
    };
    let mut b1 = [0u8; 56];
    b1[0] = 0x01;
    b1[1..15].copy_from_slice(b"*NINTENDO-HVC*");
    b1[15] = 0x01; // manufacturer
    b1[16..19].copy_from_slice(b"TST");
    b1[21] = side_number; // side A=0, B=1
    push_block(&b1);
    // Block 2 (2 bytes): file count = 1
    push_block(&[0x02, 0x01]);
    // Block 3 (16 bytes): file header, size = 4 bytes
    let mut b3 = [0u8; 16];
    b3[0] = 0x03;
    b3[13] = 0x04;
    b3[14] = 0x00;
    push_block(&b3);
    // Block 4 (1 + 4 bytes): file data
    push_block(&[0x04, 0xEA, 0xEA, 0xEA, 0x60]);
    side
}

fn dummy_fds_bios() -> Vec<u8> {
    let mut bios = vec![0xEA; BIOS_SIZE];
    // Reset vector at $FFFC -> $E000
    bios[0x1FFC] = 0x00;
    bios[0x1FFD] = 0xE0;
    // JMP $E000 at $E000
    bios[0] = 0x4C;
    bios[1] = 0x00;
    bios[2] = 0xE0;
    bios
}

#[test]
fn fds_quickdisk_qd_auto_insert_and_loading_state() {
    let mut qd = build_qd_side(0);
    qd.extend_from_slice(&build_qd_side(1));
    assert!(fds::is_qd(&qd));
    assert!(fds::is_fds(&qd));

    let bios = dummy_fds_bios();
    let parsed = fds::parse(&qd, &bios).expect("QD image should parse cleanly");
    assert_eq!(parsed.sides.len(), 2);

    // Load through Emulator via temp BIOS path.
    let dir = yukines_tests::TempDirGuard::new("qd_bios");
    let tmp = dir.join("bios.rom");
    std::fs::write(&tmp, &bios).unwrap();

    let mut emu = Emulator::new();
    emu.config.fds_bios_path = tmp.to_string_lossy().into_owned();
    emu.config.load_battery_from_disk = false;
    emu.config.auto_save_battery = false;
    emu.load_rom_from_bytes(&qd, "demo.qd").unwrap();

    assert!(emu.is_fds());
    assert_eq!(emu.fds_info().map(|(n, c, _, _)| (n, c)), Some((2, 0)));

    // The boot logo polls for an inserted disk before starting the motor.
    emu.set_fds_auto_insert(true);
    for _ in 0..120 {
        emu.step_frame();
        assert_eq!(emu.bus_mut().cpu_read(0x4032, 0) & 1, 0);
    }
    emu.bus_mut().cpu_write(0x4023, 1, 0);
    emu.bus_mut().cpu_write(0x4025, 0x45, 0);
    for _ in 0..24 {
        emu.step_frame();
    }
    assert_eq!(emu.bus_mut().cpu_read(0x4032, 0) & 3, 0);
    emu.bus_mut().cpu_write(0x4025, 4, 0);
    emu.step_frame();
    // The side-change prompt can leave the motor on with transfers held
    // in reset. This is still idle, unlike the scan above.
    emu.bus_mut().cpu_write(0x4025, 0x47, 0);
    for _ in 0..76 {
        assert_eq!(emu.bus_mut().cpu_read(0x4032, 0) & 1, 0);
        emu.step_frame();
    }

    // Restore with 20 distinct status polls already counted and the last frame
    // still marked as polled. Only the first poll on the next frame may eject.
    for _ in 0..20 {
        emu.step_frame();
        assert_eq!(emu.bus_mut().cpu_read(0x4032, 0) & 1, 0);
    }
    let state = emu.save_state().unwrap();
    emu.step_frame();
    assert_eq!(emu.bus_mut().cpu_read(0x4032, 0) & 1, 1);
    emu.load_state(&state).unwrap();
    assert_eq!(emu.bus_mut().cpu_read(0x4032, 0) & 1, 0);
    emu.step_frame();
    assert_eq!(emu.bus_mut().cpu_read(0x4032, 0) & 1, 1);

    // Disabling automatic swaps must finish the insertion already in progress.
    emu.set_fds_auto_insert(false);
    assert!(emu.is_fds_loading());
    for _ in 0..77 {
        emu.step_frame();
    }
    assert!(!emu.is_fds_loading());
    assert_eq!(emu.fds_info().map(|(_, side, _, _)| side), Some(0));
    for _ in 0..21 {
        emu.step_frame();
        assert_eq!(emu.bus_mut().cpu_read(0x4032, 0) & 1, 0);
    }
    emu.set_fds_auto_insert(true);

    // Configure `($00)` to expect Side B.
    {
        let bus = emu.bus_mut();
        bus.ram[0x00] = 0x00;
        bus.ram[0x01] = 0x02;
        for i in 0..10 {
            bus.ram[0x0200 + i] = 0xFF;
        }
        bus.ram[0x0200 + 6] = 1; // offset 6 corresponds to byte 21 (side_number)
        // Ordinary data read of $E445 must NOT trigger side switching.
        let _ = bus.cpu_read(0xE445, 0);
    }
    assert_eq!(
        emu.fds_info().map(|(_, c, _, _)| c),
        Some(0),
        "ordinary data read of $E445 must not trigger FDS auto-insert"
    );

    // Executing an instruction at PC = $E445 DOES trigger side switching to Side B.
    emu.machine.as_mut().unwrap().cpu.pc = 0xE445;
    emu.step_cpu();
    assert_eq!(
        emu.fds_info().map(|(_, c, _, _)| c),
        Some(1),
        "auto-insert should switch to matching side B on BIOS $E445 opcode fetch"
    );

    // Manual eject must be honored across $E445 and across save_state/load_state.
    emu.eject_fds_disk();
    let ejected_state = emu.save_state().unwrap();
    emu.machine.as_mut().unwrap().cpu.pc = 0xE445;
    emu.step_cpu();
    assert_eq!(
        emu.fds_info().map(|(_, c, _, _)| c),
        Some(-1),
        "manual eject must prevent $E445 from auto-inserting"
    );
    emu.insert_fds_disk(0).unwrap();
    emu.load_state(&ejected_state).unwrap();
    emu.step_frame();
    emu.machine.as_mut().unwrap().cpu.pc = 0xE445;
    emu.step_cpu();
    assert_eq!(
        emu.fds_info().map(|(_, c, _, _)| c),
        Some(-1),
        "manual-eject intent must survive save_state/load_state"
    );
    emu.insert_fds_disk(1).unwrap();

    // Enabling FDS disk motor activates loading state.
    emu.bus_mut().cpu_write(0x4023, 0x01, 0);
    emu.bus_mut().cpu_write(0x4025, 0x01, 0);
    emu.step_frame();
    assert!(emu.is_fds_loading());

    // Switch next side cycles back to side 0 (pending).
    let next = emu.switch_next_fds_side().unwrap();
    assert_eq!(next, 0);
}

#[test]
fn run_ahead_shows_future_frame_without_mutating_real_state() {
    // Program: waits for NMI; each NMI reads controller 1 A button ($4016 bit 0).
    // When A is pressed, increments $0010; once $0010 >= 2, switches universal
    // backdrop palette ($3F00) from black ($0F) to bright green ($1A).
    let mut prg = vec![0xEAu8; 16384];
    // Reset ($8000): disable IRQ, set stack, init $10=0, set palette $3F00=$0F, enable NMI.
    let reset_code: &[u8] = &[
        0x78, // 00: SEI
        0xA2, 0xFF, 0x9A, // 01..03: LDX #$FF; TXS
        0xA9, 0x00, 0x85, 0x10, // 04..07: LDA #0; STA $10
        0xAD, 0x02, 0x20, // 08..0A: LDA $2002
        0xA9, 0x3F, 0x8D, 0x06, 0x20, // 0B..0F: LDA #$3F; STA $2006
        0xA9, 0x00, 0x8D, 0x06, 0x20, // 10..14: LDA #$00; STA $2006
        0xA9, 0x0F, 0x8D, 0x07, 0x20, // 15..19: LDA #$0F; STA $2007
        0xA9, 0x00, 0x8D, 0x06, 0x20, // 1A..1E: reset PPU addr out of $3F00
        0x8D, 0x06, 0x20, // 1F..21: STA $2006
        0xA9, 0x80, 0x8D, 0x00, 0x20, // 22..26: PPUCTRL = NMI on
        0x4C, 0x27, 0x80, // 27..29: JMP $8027
    ];
    prg[..reset_code.len()].copy_from_slice(reset_code);

    // NMI ($8100): strobe $4016, read A button; if pressed, inc $10; if $10 >= 2 write $1A to $3F00.
    let nmi_code: &[u8] = &[
        0xA9, 0x01, 0x8D, 0x16, 0x40, // 00..04: LDA #1; STA $4016
        0xA9, 0x00, 0x8D, 0x16, 0x40, // 05..09: LDA #0; STA $4016
        0xAD, 0x16, 0x40, // 0A..0C: LDA $4016 (A button in bit 0)
        0x29, 0x01, // 0D..0E: AND #1
        0xF0, 0x20, // 0F..10: BEQ done (+0x20 -> 0x31)
        0xE6, 0x10, // 11..12: INC $10
        0xA5, 0x10, // 13..14: LDA $10
        0xC9, 0x02, // 15..16: CMP #2
        0x90, 0x18, // 17..18: BCC done (+0x18 -> 0x31)
        0xAD, 0x02, 0x20, // 19..1B: LDA $2002
        0xA9, 0x3F, 0x8D, 0x06, 0x20, // 1C..20: LDA #$3F; STA $2006
        0xA9, 0x00, 0x8D, 0x06, 0x20, // 21..25: LDA #$00; STA $2006
        0xA9, 0x1A, 0x8D, 0x07, 0x20, // 26..2A: universal backdrop = green ($1A)
        0xA9, 0x00, 0x8D, 0x06, 0x20, // 2B..2F: reset PPU addr
        0x8D, 0x06, 0x20, // 30..32 -> wait: let's target 0x33!
        0x40, // 33: RTI
    ];
    let mut nmi_fixed = nmi_code.to_vec();
    nmi_fixed[0x10] = 0x22; // 0x11 + 0x22 = 0x33
    nmi_fixed[0x18] = 0x1A; // 0x19 + 0x1A = 0x33
    prg[0x0100..0x0100 + nmi_fixed.len()].copy_from_slice(&nmi_fixed);
    prg[0x3FFA] = 0x00;
    prg[0x3FFB] = 0x81; // NMI -> $8100
    prg[0x3FFC] = 0x00;
    prg[0x3FFD] = 0x80; // RESET -> $8000

    let mut rom = vec![0u8; 16 + 16384 + 8192];
    rom[0..4].copy_from_slice(b"NES\x1a");
    rom[4] = 1;
    rom[5] = 1;
    rom[16..16 + 16384].copy_from_slice(&prg);

    let mut baseline = HostSession::new();
    baseline.load_bytes(&rom, "run_ahead_test.nes").unwrap();
    let mut ahead = HostSession::new();
    ahead.load_bytes(&rom, "run_ahead_test.nes").unwrap();
    ahead
        .set_live_config(LiveConfig {
            run_ahead_frames: 2,
            ..LiveConfig::default()
        })
        .unwrap();

    // Warm up past initial PPU boot frames.
    let idle = FrameInput::default();
    for _ in 0..4 {
        baseline.apply_input(&idle).unwrap();
        baseline.step_frame().unwrap();
        ahead.apply_input(&idle).unwrap();
        ahead.step_frame().unwrap();
        let _ = ahead.compute_run_ahead(true).unwrap();
    }

    // Press A on this frame: real state has $10 == 1 (still black on real frame),
    // but 2-frame run-ahead previews the green frame immediately!
    let press_a = FrameInput {
        pad: [0x01, 0, 0, 0],
        ..FrameInput::default()
    };
    baseline.apply_input(&press_a).unwrap();
    baseline.step_frame().unwrap();

    ahead.apply_input(&press_a).unwrap();
    ahead.step_frame().unwrap();
    let mut audio_buf = [0i16; 4096];
    let _ = ahead.read_audio_i16(&mut audio_buf).unwrap();
    assert!(ahead.compute_run_ahead(true).unwrap());

    let base_px = rgb_channels(baseline.frame_view().unwrap().pixels[120 * 256 + 128]);
    let ahead_px = rgb_channels(ahead.frame_view().unwrap().pixels[120 * 256 + 128]);
    assert!(base_px.1 < 20, "baseline frame 1 should still be dark: {base_px:?}");
    assert!(
        ahead_px.1 > ahead_px.0 + 40 && ahead_px.1 > 80,
        "run-ahead preview should already show green response: {ahead_px:?}"
    );

    // Crucial invariant: underlying emulated state after run-ahead rollback must
    // match the baseline session byte-for-byte, AND real PPU framebuffers must
    // still contain the real (dark) frame rather than leaked speculative pixels.
    let paused_view_check = {
        let mut live = ahead.live_config().clone();
        live.composite_mode = CompositeVideoMode::Off;
        ahead.set_live_config(live).unwrap();
        rgb_channels(ahead.frame_view().unwrap().pixels[120 * 256 + 128])
    };
    assert!(
        paused_view_check.1 < 20,
        "real PPU framebuffer leaked speculative green pixels after rollback: {paused_view_check:?}"
    );
    assert_eq!(ahead.frame_count(), baseline.frame_count());
    let s_ahead = ahead.save_state().unwrap();
    let s_base = baseline.save_state().unwrap();
    if s_ahead != s_base {
        let first_diff = s_ahead
            .iter()
            .zip(s_base.iter())
            .position(|(a, b)| a != b);
        panic!(
            "save_state mismatch (len {} vs {}), first diff at {:?}: ahead={:?} base={:?}",
            s_ahead.len(),
            s_base.len(),
            first_diff,
            first_diff.map(|i| &s_ahead[i..(i + 16).min(s_ahead.len())]),
            first_diff.map(|i| &s_base[i..(i + 16).min(s_base.len())]),
        );
    }
    // No leftover audio samples leaked from speculative frames.
    assert_eq!(ahead.read_audio_i16(&mut audio_buf).unwrap(), 0);

    // Advance one more real frame on both sessions and verify the next real
    // frame's PCM audio and state are bit-for-bit identical (no filter/timing leak).
    let mut base_pcm = [0i16; 4096];
    let mut ahead_pcm = [0i16; 4096];
    let _ = baseline.read_audio_i16(&mut base_pcm).unwrap();
    baseline.apply_input(&idle).unwrap();
    baseline.step_frame().unwrap();
    let n_base = baseline.read_audio_i16(&mut base_pcm).unwrap();

    ahead.apply_input(&idle).unwrap();
    ahead.step_frame().unwrap();
    let n_ahead = ahead.read_audio_i16(&mut ahead_pcm).unwrap();
    assert_eq!(n_ahead, n_base);
    assert_eq!(&ahead_pcm[..n_ahead], &base_pcm[..n_base]);
    assert_eq!(ahead.save_state().unwrap(), baseline.save_state().unwrap());
}

#[test]
fn qd_battery_path_is_separate_from_fds_and_dip_dialog_has_unique_ids() {
    use std::collections::HashSet;
    use yukines_core::rom::Cartridge;
    use yukines_desktop::ui::dip_dialog::DipState;
    use yukines_desktop::ui::layout_check::validate_spec;
    use yukines_desktop::ui::menus::{fixed_states, ids, MenuSnapshot};

    let fds_sav = Cartridge::battery_path_for("games/zelda.fds");
    let qd_sav = Cartridge::battery_path_for("games/zelda.qd");
    assert_ne!(fds_sav, qd_sav);
    assert!(qd_sav.to_string_lossy().ends_with(".qd.sav"));

    // Archived QuickDisk (`zelda.zip` containing `.qd`) must also resolve to `.qd.sav`
    // from the detected image format, never colliding with `zelda.sav`.
    let mut qd_img = build_qd_side(0);
    qd_img.extend_from_slice(&build_qd_side(1));
    let bios = dummy_fds_bios();
    let cart = yukines_core::rom::loader::load_fds_with_battery(
        &qd_img,
        "games/zelda.zip",
        &bios,
        false,
    )
    .unwrap();
    assert!(cart.data.is_qd);
    assert!(
        cart.battery_path().to_string_lossy().ends_with(".qd.sav"),
        "archived .qd battery path must end with .qd.sav, got {:?}",
        cart.battery_path()
    );
    assert_ne!(cart.battery_path(), Cartridge::battery_path_for("games/zelda.fds"));

    // Verify DipState has unique control IDs and fits cleanly at 96..192 DPI.
    let mut dip = DipState::new(0x5A, true);
    assert_eq!(dip.value(), 0x5A);
    let spec = dip.spec();
    let mut seen = HashSet::new();
    for tab in yukines_desktop::native_ui::dialog_layout::measure_spec(&spec, 96) {
        for control in tab.controls {
            if control.id != 0 {
                assert!(seen.insert(control.id), "duplicate control id {}", control.id);
            }
        }
    }
    for btn in &spec.footer_buttons {
        assert!(seen.insert(btn.id), "duplicate footer id {}", btn.id);
    }
    for dpi in [96, 120, 144, 192] {
        for report in validate_spec(&spec, dpi) {
            assert!(report.ok(), "dip dialog at {dpi} dpi: {:?}", report.problems);
        }
    }
    dip.clear_all();
    assert_eq!(dip.value(), 0);

    // Verify DIP_SWITCHES menu item toggles enabled state in fixed_states().
    let mut snap = MenuSnapshot::default();
    let disabled = fixed_states(&snap)
        .into_iter()
        .find(|(id, _, _, _)| *id == ids::DIP_SWITCHES)
        .expect("DIP_SWITCHES in fixed_states");
    assert!(!disabled.3);
    snap.has_media = true;
    let enabled = fixed_states(&snap)
        .into_iter()
        .find(|(id, _, _, _)| *id == ids::DIP_SWITCHES)
        .expect("DIP_SWITCHES in fixed_states");
    assert!(enabled.3);

    // End-to-end Win32 MenuBarHost verification: opening a ROM enables DIP_SWITCHES
    // on the real Emulation popup menu, and FDS/NSF disables it again.
    #[cfg(windows)]
    {
        use yukines_desktop::native_ui::host::MenuBar;
        use yukines_desktop::ui::menus;

        let empty = MenuSnapshot::default();
        let host = MenuBar::build(&menus::build_menu(&empty, false)).unwrap();
        let handle = host.handle();
        let emu_popup = host.submenu_handle(ids::EMU_ROOT).unwrap();
        assert_eq!(handle.item_enabled(ids::DIP_SWITCHES), Some(false));

        let loaded = MenuSnapshot {
            has_media: true,
            ..MenuSnapshot::default()
        };
        menus::apply_snapshot(&loaded, &handle, emu_popup).unwrap();
        assert_eq!(handle.item_enabled(ids::DIP_SWITCHES), Some(true));

        let fds_snap = MenuSnapshot {
            has_media: true,
            is_fds: true,
            ..MenuSnapshot::default()
        };
        menus::apply_snapshot(&fds_snap, &handle, emu_popup).unwrap();
        assert_eq!(handle.item_enabled(ids::DIP_SWITCHES), Some(false));
    }
}

#[test]
fn composite_emulator_integration_and_vs_bypass() {
    let code = [0x4C, 0x00, 0x80];
    let rom = build_nrom(&code, 0x00, 0x00);
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&rom, "comp_test.nes").unwrap();
    emu.step_frame();
    assert_eq!(emu.frame_view().width, 256);
    assert_eq!(emu.frame_view().height, 240);

    emu.set_composite_video(CompositeVideoMode::Auto, false);
    assert_eq!(emu.frame_view().width, COMPOSITE_WIDTH as u32);
    assert_eq!(emu.frame_view().height, COMPOSITE_HEIGHT as u32);
    // Raw 256x240 compatibility framebuffer remains untouched.
    assert_eq!(emu.framebuffer().len(), FB_WIDTH * FB_HEIGHT);

    // VS System uses RGB PPU and bypasses composite decoding.
    let vs_rom = build_nrom(&code, 0x01, 0x00);
    emu.load_rom_from_bytes(&vs_rom, "vs_bypass.nes").unwrap();
    emu.step_frame();
    assert_eq!(emu.frame_view().width, 256);
    assert_eq!(emu.frame_view().height, 240);
}

#[test]
fn mapper357_dip_selects_reset_vector_on_initial_load() {
    const BANK_SIZE: usize = 8192;
    let mut rom = vec![0; 16 + 32 * BANK_SIZE + BANK_SIZE];
    rom[..4].copy_from_slice(b"NES\x1A");
    rom[4] = 16;
    rom[5] = 1;
    rom[6] = 0x50;
    rom[7] = 0x68;
    rom[8] = 1;

    let default_bank = 16 + 10 * BANK_SIZE;
    let dip_bank = 16 + 31 * BANK_SIZE;
    rom[default_bank + 0x1FFC..default_bank + 0x1FFE].copy_from_slice(&[0x00, 0xE1]);
    rom[dip_bank + 0x1FFC..dip_bank + 0x1FFE].copy_from_slice(&[0x00, 0xE2]);
    rom[dip_bank + 0x0200..dip_bank + 0x0202].copy_from_slice(&[0xA9, 0x37]); // LDA #$37

    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&rom, "mapper357.nes").unwrap();
    assert_eq!(emu.machine.as_ref().unwrap().cpu.pc, 0xE100);

    emu.config.dip_switch = Some(1);
    emu.load_rom_from_bytes(&rom, "mapper357.nes").unwrap();
    assert_eq!(emu.machine.as_ref().unwrap().cpu.pc, 0xE200);
    emu.step_cpu();
    assert_eq!(emu.machine.as_ref().unwrap().cpu.a, 0x37);
    emu.reset();
    assert_eq!(emu.machine.as_ref().unwrap().cpu.pc, 0xE200);
}

#[test]
fn pal_run_ahead_preserves_dot_accum_and_reset_preserves_dip() {
    use yukines_bridge::BootConfig;

    // PAL ROM (NES 2.0 byte 12 = 1 -> PAL) that starts APU Pulse 1 so PCM audio
    // and APU filter state are genuinely nonzero across Run-Ahead rollbacks.
    let code: &[u8] = &[
        0xA9, 0x01, 0x8D, 0x15, 0x40, // LDA #$01; STA $4015 (enable Pulse 1)
        0xA9, 0xBF, 0x8D, 0x00, 0x40, // LDA #$BF; STA $4000 (constant vol 15)
        0xA9, 0x80, 0x8D, 0x02, 0x40, // LDA #$80; STA $4002 (timer low)
        0xA9, 0x08, 0x8D, 0x03, 0x40, // LDA #$08; STA $4003 (timer high + length)
        0xEA, 0x4C, 0x14, 0x80, // loop forever at $8014
    ];
    let mut pal_rom = build_nrom(code, 0x00, 0x00);
    pal_rom[12] = 0x01;

    let mut base = HostSession::new();
    base.set_boot_config(BootConfig {
        region_mode: 2, // PAL
        ..BootConfig::default()
    });
    base.load_bytes(&pal_rom, "pal_ra.nes").unwrap();

    let mut ahead = HostSession::new();
    ahead.set_boot_config(BootConfig {
        region_mode: 2, // PAL
        ..BootConfig::default()
    });
    ahead.load_bytes(&pal_rom, "pal_ra.nes").unwrap();
    ahead
        .set_live_config(LiveConfig {
            run_ahead_frames: 2,
            composite_mode: CompositeVideoMode::PalComposite,
            ..LiveConfig::default()
        })
        .unwrap();

    let idle = FrameInput::default();
    let mut pcm_base = [0i16; 4096];
    let mut pcm_ahead = [0i16; 4096];
    for _ in 0..5 {
        base.apply_input(&idle).unwrap();
        base.step_frame().unwrap();
        let _ = base.read_audio_i16(&mut pcm_base).unwrap();

        ahead.apply_input(&idle).unwrap();
        ahead.step_frame().unwrap();
        let _ = ahead.read_audio_i16(&mut pcm_ahead).unwrap();
        assert!(ahead.compute_run_ahead(true).unwrap());
    }

    // Next real frame must produce nonzero PCM audio and match byte-for-byte in
    // both PCM and save_state (catches PAL dot_accum / composite_phase / APU filter drift).
    base.apply_input(&idle).unwrap();
    base.step_frame().unwrap();
    let n_base = base.read_audio_i16(&mut pcm_base).unwrap();
    assert!(
        pcm_base[..n_base].iter().any(|&s| s.abs() > 100),
        "PAL test ROM must emit active nonzero APU audio"
    );

    ahead.apply_input(&idle).unwrap();
    ahead.step_frame().unwrap();
    let n_ahead = ahead.read_audio_i16(&mut pcm_ahead).unwrap();
    assert_eq!(n_ahead, n_base);
    assert_eq!(&pcm_ahead[..n_ahead], &pcm_base[..n_base]);
    assert_eq!(ahead.save_state().unwrap(), base.save_state().unwrap());

    // Hard reset must re-apply configured DIP override (`Some(0xA5)` / `Some(0)`),
    // while `None` preserves a mapper's own power-on default (e.g. Mapper 390 = 11).
    let vs_rom = build_nrom(code, 0x01, 0x00);
    let mut emu = Emulator::new();
    emu.config.dip_switch = Some(0xA5);
    emu.load_rom_from_bytes(&vs_rom, "vs_reset_dip.nes").unwrap();
    emu.reset();
    assert_eq!((emu.bus_mut().cpu_read(0x4016, 0) >> 3) & 0x03, 0xA5 & 0x03);
    assert_eq!(
        (emu.bus_mut().cpu_read(0x4017, 0) >> 2) & 0x3F,
        (0xA5 >> 2) & 0x3F
    );

    // Mapper 390 (Realtec 8031) powers on with default DIP 11 when unset (`None`),
    // and respects an explicit `Some(0)` across both initial load and hard reset.
    let mut m390 = vec![0u8; 16 + 256 * 1024 + 64 * 1024];
    m390[0..4].copy_from_slice(b"NES\x1a");
    m390[4] = 16; // 256 KiB PRG
    m390[5] = 8; // 64 KiB CHR
    m390[6] = (390u16 as u8 & 0x0F) << 4;
    m390[7] = (390u16 as u8 & 0xF0) | 0x08; // NES 2.0
    m390[8] = (390u16 >> 8) as u8;
    let mut emu_default = Emulator::new();
    assert_eq!(emu_default.config.dip_switch, None);
    emu_default.load_rom_from_bytes(&m390, "m390.nes").unwrap();
    // Read Mapper 390 DIP via reg[1] = 0x10 ($C010 -> PRG reads OR in self.dip).
    emu_default.bus_mut().cpu_write(0xC010, 0, 0);
    let default_dip = emu_default.bus_mut().cpu_read(0x8000, 0) & 0x3F;
    assert_eq!(default_dip, 11, "Mapper 390 should keep default DIP 11 when unset");
    emu_default.reset();
    emu_default.bus_mut().cpu_write(0xC010, 0, 0);
    assert_eq!(
        emu_default.bus_mut().cpu_read(0x8000, 0) & 0x3F,
        11,
        "Mapper 390 hard reset must preserve default DIP 11 when unset"
    );

    let mut emu_zero = Emulator::new();
    emu_zero.config.dip_switch = Some(0);
    emu_zero.load_rom_from_bytes(&m390, "m390.nes").unwrap();
    emu_zero.bus_mut().cpu_write(0xC010, 0, 0);
    assert_eq!(
        emu_zero.bus_mut().cpu_read(0x8000, 0) & 0x3F,
        0,
        "Mapper 390 explicit DIP Some(0) must override default on load"
    );
    emu_zero.reset();
    emu_zero.bus_mut().cpu_write(0xC010, 0, 0);
    assert_eq!(
        emu_zero.bus_mut().cpu_read(0x8000, 0) & 0x3F,
        0,
        "Mapper 390 explicit DIP Some(0) must survive hard reset"
    );
}

#[test]
fn composite_carrier_phases_and_filter_edges_match_reference_frames() {
    use yukines_core::ppu::CompositeVideoMode::{NtscComposite, NtscSVideo, PalComposite};
    use yukines_core::VideoColorSettings;

    // Four consecutive lines cover all 512 color/emphasis combinations.
    // Include both ends of the line and phases that wrap within a pixel.
    let raw = std::array::from_fn(|i| ((i * 137 + (i / FB_WIDTH) * 24) & 511) as u16);
    let mut decoder = CompositeDecoder::new();
    for (mode, phase, merge, resolution, bleed, artifacts, expected) in [
        (NtscComposite, 11, false, 0, 0, 0, 0xbabf_5678_19a8_2b41),
        (NtscComposite, 4, true, 0, 0, 0, 0x5c22_1f38_fc76_a525),
        (NtscSVideo, 7, false, 0, 0, 0, 0x4456_b7aa_903a_64fd),
        (PalComposite, 9, true, 0, 0, 0, 0x2d7e_8455_e367_d6b1),
        (NtscComposite, 2, true, 100, -73, -86, 0xc9eb_5ffb_a0b7_3c59),
        (PalComposite, 1, true, -100, -100, 81, 0xf5ea_d0e3_14d5_b129),
    ] {
        decoder.decode_with_settings(
            &raw,
            mode,
            Machine::Ntsc,
            phase,
            0,
            merge,
            VideoColorSettings { resolution, bleed, artifacts, ..Default::default() },
        );
        let hash = decoder.pixels().iter().fold(0xcbf29ce484222325u64, |hash, &argb| {
            (hash ^ u64::from(argb)).wrapping_mul(0x100000001b3)
        });
        assert_eq!(hash, expected, "{mode:?} phase {phase} merge {merge}");
    }
}

#[test]
fn composite_tuning_neutral_is_bit_exact_and_all_10_controls_affect_output() {
    use yukines_core::VideoColorSettings;

    let mut raw = Box::new([0x0Fu16; FB_WIDTH * FB_HEIGHT]);
    for y in 0..FB_HEIGHT {
        for x in 0..FB_WIDTH {
            raw[y * FB_WIDTH + x] = match x {
                0..=39 => 0x0F,               // black
                40..=63 => 0x10,              // mid gray (unclipped luma step at x=40 -> 80 in 512px)
                64..=127 => 0x20,             // white (sharp high-contrast step at x=64 -> 128 in 512px)
                128..=191 => 0x16,            // red (chroma edge at x=128 & x=192)
                192..=223 => {
                    if (x ^ y) & 1 == 0 {
                        0x20
                    } else {
                        0x0F
                    }
                }
                _ => 0x10,                    // mid gray
            };
        }
    }

    // Non-tautological reference verification for neutral decode across all 3 modes
    // (including merge_fields): verify concrete hardware RGB output invariants and
    // bounded continuity into the tuned pipeline.
    let mut dec_stock = CompositeDecoder::new();
    let mut dec_tiny = CompositeDecoder::new();
    for (mode, machine, merge) in [
        (CompositeVideoMode::NtscComposite, Machine::Ntsc, false),
        (CompositeVideoMode::NtscComposite, Machine::Ntsc, true),
        (CompositeVideoMode::NtscSVideo, Machine::Ntsc, false),
        (CompositeVideoMode::PalComposite, Machine::Pal, false),
        (CompositeVideoMode::PalComposite, Machine::Pal, true),
    ] {
        dec_stock.decode(&raw, mode, machine, 0, 4, merge);
        let row = 60 * COMPOSITE_WIDTH;
        let blk = rgb_channels(dec_stock.pixels()[row + 40]);
        let wht = rgb_channels(dec_stock.pixels()[row + 180]);
        let red = rgb_channels(dec_stock.pixels()[row + 320]);
        assert!(
            blk.0 <= 6 && blk.1 <= 6 && blk.2 <= 6,
            "{mode:?} merge={merge}: black $0F drifted: {blk:?}"
        );
        assert!(
            wht.0 >= 235 && wht.1 >= 235 && wht.2 >= 235,
            "{mode:?} merge={merge}: white $20 drifted: {wht:?}"
        );
        assert!(
            red.0 > 150 && red.0 > red.1 + 70 && red.0 > red.2 + 70,
            "{mode:?} merge={merge}: red $16 hue/luma drifted: {red:?}"
        );

        // Minimal non-neutral perturbation (+1% brightness) must stay close to neutral
        // across EVERY pixel on the scanline (flat, high-contrast edges, and checkerboard),
        // verifying consistent field-merging & matrix scaling between neutral and tuned paths.
        dec_tiny.decode_with_settings(
            &raw,
            mode,
            machine,
            0,
            4,
            merge,
            VideoColorSettings {
                brightness: 1,
                ..Default::default()
            },
        );
        let mut max_delta = 0u8;
        let mut worst_x = 0usize;
        for x in 0..COMPOSITE_WIDTH {
            let a = rgb_channels(dec_stock.pixels()[row + x]);
            let b = rgb_channels(dec_tiny.pixels()[row + x]);
            let d = a.0.abs_diff(b.0).max(a.1.abs_diff(b.1)).max(a.2.abs_diff(b.2));
            if d > max_delta {
                max_delta = d;
                worst_x = x;
            }
        }
        assert!(
            (1..=4).contains(&max_delta),
            "{mode:?} merge={merge}: +1% brightness continuity delta={max_delta} at x={worst_x} out of [1,4]"
        );
    }

    let decode = |settings: VideoColorSettings| -> Vec<u32> {
        let mut d = CompositeDecoder::new();
        d.decode_with_settings(
            &raw,
            CompositeVideoMode::NtscComposite,
            Machine::Ntsc,
            0,
            0,
            false,
            settings,
        );
        d.pixels().to_vec()
    };
    let avg_luma = |px: &[u32], x0: usize, x1: usize| -> f64 {
        let row = 60 * COMPOSITE_WIDTH;
        let sum: f64 = (x0..x1)
            .map(|x| {
                let (r, g, b) = rgb_channels(px[row + x]);
                0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)
            })
            .sum();
        sum / (x1 - x0) as f64
    };
    let chroma_energy = |px: &[u32], x0: usize, x1: usize| -> f64 {
        let row = 60 * COMPOSITE_WIDTH;
        let sum: f64 = (x0..x1)
            .map(|x| {
                let (r, g, b) = rgb_channels(px[row + x]);
                f64::from(r.abs_diff(g)) + f64::from(g.abs_diff(b)) + f64::from(r.abs_diff(b))
            })
            .sum();
        sum / (x1 - x0) as f64
    };

    let base = decode(VideoColorSettings::default());

    // 1. Brightness
    let bright = decode(VideoColorSettings { brightness: 50, ..Default::default() });
    let dark = decode(VideoColorSettings { brightness: -50, ..Default::default() });
    assert!(avg_luma(&bright, 460, 500) > avg_luma(&base, 460, 500) + 25.0);
    assert!(avg_luma(&dark, 460, 500) + 25.0 < avg_luma(&base, 460, 500));

    // 2. Contrast
    let hi_contrast = decode(VideoColorSettings { contrast: 60, ..Default::default() });
    let lo_contrast = decode(VideoColorSettings { contrast: -60, ..Default::default() });
    let span_hi = avg_luma(&hi_contrast, 150, 220) - avg_luma(&hi_contrast, 16, 64);
    let span_lo = avg_luma(&lo_contrast, 150, 220) - avg_luma(&lo_contrast, 16, 64);
    assert!(span_hi > span_lo + 80.0);

    // 3. Saturation
    let desat = decode(VideoColorSettings { saturation: -100, ..Default::default() });
    assert!(chroma_energy(&desat, 280, 360) < 2.0);
    assert!(chroma_energy(&base, 280, 360) > 60.0);

    // 4. Hue
    let hue_rot = decode(VideoColorSettings { hue: 50, ..Default::default() });
    let (br, bg, bb) = rgb_channels(base[60 * COMPOSITE_WIDTH + 320]);
    let (hr, hg, hb) = rgb_channels(hue_rot[60 * COMPOSITE_WIDTH + 320]);
    assert!(u16::from(br.abs_diff(hr)) + u16::from(bg.abs_diff(hg)) + u16::from(bb.abs_diff(hb)) > 80);

    // 5. Gamma
    let hi_gamma = decode(VideoColorSettings { gamma: 80, ..Default::default() });
    let lo_gamma = decode(VideoColorSettings { gamma: -80, ..Default::default() });
    assert!(avg_luma(&hi_gamma, 460, 500) > avg_luma(&lo_gamma, 460, 500) + 40.0);

    // 6. Artifacts (checkerboard crosstalk energy)
    let clean_art = decode(VideoColorSettings { artifacts: -100, ..Default::default() });
    let heavy_art = decode(VideoColorSettings { artifacts: 100, ..Default::default() });
    assert!(
        chroma_energy(&heavy_art, 392, 440) > chroma_energy(&clean_art, 392, 440) + 15.0,
        "artifacts should control checkerboard chroma crosstalk"
    );

    // 7. Resolution (1-px checkerboard luma peak-to-peak amplitude)
    let luma_ripple = |px: &[u32]| -> f64 {
        let row = 60 * COMPOSITE_WIDTH;
        let lumas: Vec<f64> = (392..440)
            .map(|x| {
                let (r, g, b) = rgb_channels(px[row + x]);
                0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)
            })
            .collect();
        lumas.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>()
    };
    let hi_res = decode(VideoColorSettings { resolution: 100, ..Default::default() });
    let lo_res = decode(VideoColorSettings { resolution: -100, ..Default::default() });
    assert!(luma_ripple(&hi_res) > luma_ripple(&lo_res) + 100.0);

    // 8. Sharpness (luma edge gradient at unclipped black->mid-gray step x=80 in 512px space)
    let edge_grad = |px: &[u32]| -> f64 {
        let row = 60 * COMPOSITE_WIDTH;
        let luma_at = |x: usize| {
            let (r, g, b) = rgb_channels(px[row + x]);
            0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)
        };
        (72..88)
            .map(|x| (luma_at(x + 1) - luma_at(x)).abs())
            .fold(0.0f64, f64::max)
    };
    let sharp = decode(VideoColorSettings { sharpness: 100, ..Default::default() });
    let soft = decode(VideoColorSettings { sharpness: -100, ..Default::default() });
    assert!(edge_grad(&sharp) > edge_grad(&soft) + 15.0);

    // 9. Bleed (chroma transition width across white->red edge at x=256 in 512px space)
    let crisp_bleed = decode(VideoColorSettings { bleed: -100, ..Default::default() });
    let wide_bleed = decode(VideoColorSettings { bleed: 100, ..Default::default() });
    assert_ne!(
        &crisp_bleed[60 * COMPOSITE_WIDTH + 244..60 * COMPOSITE_WIDTH + 268],
        &wide_bleed[60 * COMPOSITE_WIDTH + 244..60 * COMPOSITE_WIDTH + 268]
    );
    assert!(
        chroma_energy(&wide_bleed, 246, 255) > chroma_energy(&crisp_bleed, 246, 255) + 5.0,
        "positive bleed should leak more chroma across the edge"
    );

    // 10. Fringing (edge chroma on black->white transition at x=128 in 512px space)
    let no_fringe = decode(VideoColorSettings { fringing: -100, ..Default::default() });
    let hi_fringe = decode(VideoColorSettings { fringing: 100, ..Default::default() });
    assert!(
        chroma_energy(&hi_fringe, 122, 134) > chroma_energy(&no_fringe, 122, 134) + 5.0,
        "positive fringing should increase edge chroma around sharp luma transitions"
    );

    // NTSC S-Video tuned coverage: all 9 applicable controls take effect, and
    // `artifacts` is a true no-op because S-Video separates luma/chroma cleanly.
    let decode_sv = |settings: VideoColorSettings| -> Vec<u32> {
        let mut d = CompositeDecoder::new();
        d.decode_with_settings(
            &raw,
            CompositeVideoMode::NtscSVideo,
            Machine::Ntsc,
            0,
            0,
            false,
            settings,
        );
        d.pixels().to_vec()
    };
    assert_eq!(
        decode_sv(VideoColorSettings { artifacts: -100, ..Default::default() }),
        decode_sv(VideoColorSettings { artifacts: 100, ..Default::default() }),
        "S-Video separates Y/C cleanly so artifacts must not alter output"
    );
    assert!(
        avg_luma(&decode_sv(VideoColorSettings { brightness: 50, ..Default::default() }), 460, 500)
            > avg_luma(&decode_sv(VideoColorSettings { brightness: -50, ..Default::default() }), 460, 500)
                + 50.0
    );
    assert!(chroma_energy(&decode_sv(VideoColorSettings { saturation: -100, ..Default::default() }), 280, 360) < 2.0);
    assert!(
        edge_grad(&decode_sv(VideoColorSettings { sharpness: 100, ..Default::default() }))
            > edge_grad(&decode_sv(VideoColorSettings { sharpness: -100, ..Default::default() })) + 15.0
    );
    assert!(
        luma_ripple(&decode_sv(VideoColorSettings { resolution: 100, ..Default::default() }))
            > luma_ripple(&decode_sv(VideoColorSettings { resolution: -100, ..Default::default() })) + 100.0
    );

    // PAL Composite tuned coverage: brightness/saturation/artifacts/sharpness/bleed/resolution
    // all work AND 1H delay-line blending + even/odd U-axis symmetry stay intact.
    let decode_pal = |buf: &[u16; FB_WIDTH * FB_HEIGHT], settings: VideoColorSettings| -> Vec<u32> {
        let mut d = CompositeDecoder::new();
        d.decode_with_settings(
            buf,
            CompositeVideoMode::PalComposite,
            Machine::Pal,
            0,
            0,
            false,
            settings,
        );
        d.pixels().to_vec()
    };
    assert!(
        avg_luma(&decode_pal(&raw, VideoColorSettings { brightness: 50, ..Default::default() }), 460, 500)
            > avg_luma(&decode_pal(&raw, VideoColorSettings { brightness: -50, ..Default::default() }), 460, 500)
                + 50.0
    );
    assert!(
        chroma_energy(&decode_pal(&raw, VideoColorSettings { saturation: -100, ..Default::default() }), 280, 360)
            < 2.0
    );
    assert!(
        chroma_energy(&decode_pal(&raw, VideoColorSettings { artifacts: 100, ..Default::default() }), 392, 440)
            > chroma_energy(&decode_pal(&raw, VideoColorSettings { artifacts: -100, ..Default::default() }), 392, 440)
                + 10.0
    );
    let pal_sharp_g = edge_grad(&decode_pal(&raw, VideoColorSettings { sharpness: 100, ..Default::default() }));
    let pal_soft_g = edge_grad(&decode_pal(&raw, VideoColorSettings { sharpness: -100, ..Default::default() }));
    assert!(
        pal_sharp_g > pal_soft_g + 15.0,
        "PAL sharpness edge gradient: sharp={pal_sharp_g} soft={pal_soft_g}"
    );
    // PAL 1H delay line + even/odd scanline symmetry under tuned hue/contrast/gamma.
    let pal_tuned = VideoColorSettings {
        contrast: 20,
        hue: 15,
        gamma: 20,
        bleed: 40,
        ..Default::default()
    };
    let solid_pal = Box::new([0x16u16; FB_WIDTH * FB_HEIGHT]);
    let pal_out = decode_pal(&solid_pal, pal_tuned);
    let even_px = rgb_channels(pal_out[40 * COMPOSITE_WIDTH + 256]);
    let odd_px = rgb_channels(pal_out[41 * COMPOSITE_WIDTH + 256]);
    assert!(
        even_px.0.abs_diff(odd_px.0) <= 3
            && even_px.1.abs_diff(odd_px.1) <= 3
            && even_px.2.abs_diff(odd_px.2) <= 3,
        "PAL tuned even/odd symmetry broken: even={even_px:?} odd={odd_px:?}"
    );
    let mut pal_rows = Box::new([0x16u16; FB_WIDTH * FB_HEIGHT]);
    for x in 0..FB_WIDTH {
        pal_rows[40 * FB_WIDTH + x] = 0x16; // red
        pal_rows[41 * FB_WIDTH + x] = 0x1A; // green
        pal_rows[42 * FB_WIDTH + x] = 0x1A; // green
    }
    let delay_out = decode_pal(&pal_rows, VideoColorSettings { brightness: 15, ..Default::default() });
    let blended = rgb_channels(delay_out[41 * COMPOSITE_WIDTH + 256]);
    let pure_green = rgb_channels(delay_out[42 * COMPOSITE_WIDTH + 256]);
    assert!(
        blended.0 > pure_green.0 + 10,
        "PAL tuned 1H delay line should blend row 40 red into row 41: blended={blended:?} pure={pure_green:?}"
    );
}

#[test]
fn direct_ppu_palette_mutation_syncs_under_non_neutral_color_settings() {
    use yukines_core::ppu::palette::Palette;
    use yukines_core::VideoColorSettings;

    // Minimal NROM ROM: set backdrop $3F00 = $16, loop forever.
    let code: &[u8] = &[
        0xAD, 0x02, 0x20,
        0xA9, 0x3F, 0x8D, 0x06, 0x20,
        0xA9, 0x00, 0x8D, 0x06, 0x20,
        0xA9, 0x16, 0x8D, 0x07, 0x20,
        0xA9, 0x00, 0x8D, 0x06, 0x20,
        0xA9, 0x00, 0x8D, 0x06, 0x20,
        0x4C, 0x19, 0x80,
    ];
    let rom = build_nrom(code, 0, 0);
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&rom, "direct_pal_mut.nes").unwrap();
    let tuned = VideoColorSettings {
        brightness: 25,
        ..Default::default()
    };
    emu.set_color_settings(tuned);
    emu.step_frame();
    emu.step_frame();
    let idx = 100 * FB_WIDTH + 100;

    // Direct field assignment to public `ppu.palette` must take effect on next frame.
    let custom_a = Palette::from_colors([0x102030; 64]);
    emu.bus_mut().ppu.palette = custom_a;
    emu.step_frame();
    assert_eq!(emu.framebuffer()[idx], 0xFF00_0000 | tuned.adjust_rgb(0x102030));

    // In-place `ppu.palette.set_colors(...)` must also synchronize immediately on next frame.
    emu.bus_mut().ppu.palette.set_colors([0x4080C0; 64]);
    emu.step_frame();
    assert_eq!(emu.framebuffer()[idx], 0xFF00_0000 | tuned.adjust_rgb(0x4080C0));

    // The public field can already have the requested value while the
    // adjusted table still belongs to the preceding palette.
    emu.bus_mut().ppu.palette = custom_a;
    emu.set_palette(custom_a);
    assert_eq!(emu.framebuffer()[idx], 0xFF00_0000 | tuned.adjust_rgb(0x102030));
    emu.set_palette(custom_a);
    emu.set_color_settings(VideoColorSettings::default());
    assert_eq!(emu.framebuffer()[idx], 0xff10_2030);
    emu.set_color_settings(tuned);
    assert_eq!(emu.framebuffer()[idx], 0xFF00_0000 | tuned.adjust_rgb(0x102030));
}

#[test]
fn direct_palette_edits_reach_the_adjusted_table_at_dot_zero() {
    use yukines_core::ppu::palette::Palette;
    use yukines_core::VideoColorSettings;

    let mut emu = Emulator::new();
    let rom = build_nrom(&[0x4c, 0, 0x80], 0, 0);
    emu.load_rom_from_bytes(&rom, "palette_dot.nes").unwrap();
    let color = VideoColorSettings {
        brightness: 15,
        ..Default::default()
    };
    emu.set_color_settings(color);
    emu.set_palette(Palette::from_colors([0x102030; 64]));
    let bus = emu.bus_mut();
    bus.ppu.scanline = 10;
    bus.ppu.dot = 1;
    bus.tick_ppu();
    bus.ppu.palette.set_colors([0x4080c0; 64]);
    // No frame-step helper here. The PPU must perform its own check.
    for _ in 0..341 {
        bus.tick_ppu();
    }
    let first = 10 * FB_WIDTH;
    let old = 0xff00_0000 | color.adjust_rgb(0x102030);
    let new = 0xff00_0000 | color.adjust_rgb(0x4080c0);
    assert_eq!((bus.ppu.scanline, bus.ppu.dot), (11, 2));
    assert!(bus.ppu.framebuffer[first..first + FB_WIDTH].iter().all(|&p| p == old));
    assert_eq!(bus.ppu.framebuffer[first + FB_WIDTH], new);
}

#[test]
fn vs_dual_load_state_does_not_recolor_peer_from_stale_raw_pixels() {
    use yukines_core::VideoColorSettings;

    // Build a VS DualSystem (mapper 99, console_type=1, vs_hardware_type=5, 64 KiB PRG, 32 KiB CHR).
    // Peer CPU uses PRG[0x8000..0x10000]: sets backdrop color from RAM $00 each NMI so frame 1..2
    // and frame 5..6 show distinct solid colors.
    let mut rom = vec![0u8; 16 + 0x10000 + 0x8000];
    rom[0..4].copy_from_slice(b"NES\x1a");
    rom[4] = 4; // 64 KiB PRG
    rom[5] = 4; // 32 KiB CHR
    rom[6] = (99u8 & 0x0F) << 4;
    rom[7] = (99u8 & 0xF0) | 0x09; // NES 2.0 + VS System
    rom[13] = 0x50; // vs_hardware_type = 5 (DualSystem), ppu_model = 0 (RP2C03)

    let idle: &[u8] = &[0x4C, 0x00, 0x80];
    // Primary side (PRG 0x0000..0x8000)
    rom[16..16 + idle.len()].copy_from_slice(idle);
    rom[16 + 0x7FFC..16 + 0x7FFE].copy_from_slice(&[0x00, 0x80]);

    // Secondary (peer) side (PRG 0x8000..0x10000): increment NMI counter $00,
    // display backdrop $01 while $00 < 4 and $20 once $00 >= 4.
    let peer_base = 16 + 0x8000;
    let peer_reset: &[u8] = &[
        0xA9, 0x00, 0x85, 0x00, // LDA #$00; STA $00
        0xA9, 0x80, 0x8D, 0x00, 0x20, // enable NMI
        0x4C, 0x09, 0x80, // JMP self
    ];
    let peer_nmi: &[u8] = &[
        0xE6, 0x00, // INC $00
        0xA5, 0x00, // LDA $00
        0xC9, 0x04, // CMP #$04
        0xB0, 0x04, // BCS use_20
        0xA9, 0x01, // LDA #$01
        0xD0, 0x02, // BNE write_pal
        // use_20:
        0xA9, 0x20, // LDA #$20
        // write_pal:
        0xAA, // TAX
        0xAD, 0x02, 0x20,
        0xA9, 0x3F, 0x8D, 0x06, 0x20,
        0xA9, 0x00, 0x8D, 0x06, 0x20,
        0x8E, 0x07, 0x20, // STX $2007
        0xA9, 0x00, 0x8D, 0x06, 0x20,
        0xA9, 0x00, 0x8D, 0x06, 0x20,
        0x40,
    ];
    rom[peer_base..peer_base + peer_reset.len()].copy_from_slice(peer_reset);
    rom[peer_base + 0x40..peer_base + 0x40 + peer_nmi.len()].copy_from_slice(peer_nmi);
    rom[peer_base + 0x7FFA..peer_base + 0x7FFC].copy_from_slice(&[0x40, 0x80]);
    rom[peer_base + 0x7FFC..peer_base + 0x7FFE].copy_from_slice(&[0x00, 0x80]);

    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&rom, "vs_dual_recolor.nes").unwrap();
    assert_eq!(emu.framebuffer_size(), (512, 240));
    emu.step_frame();
    emu.step_frame();
    let frame_a_peer = emu.vs_peer().unwrap().bus.ppu.framebuffer[100 * FB_WIDTH + 100];
    let state_a = emu.save_state().unwrap();

    // Advance 4 frames so peer's NMI switches backdrop from $01 to $20.
    for _ in 0..4 {
        emu.step_frame();
    }
    let frame_b_peer = emu.vs_peer().unwrap().bus.ppu.framebuffer[100 * FB_WIDTH + 100];
    assert_ne!(frame_a_peer, frame_b_peer);

    // Restore state A while paused, then tweak color settings: peer framebuffer must NOT
    // be overwritten with stale frame B raw_pixels!
    emu.load_state(&state_a).unwrap();
    let lower_idx = 200 * FB_WIDTH + 100;
    assert_eq!(emu.vs_peer().unwrap().bus.ppu.framebuffer[lower_idx], frame_a_peer);
    emu.set_color_settings(VideoColorSettings {
        brightness: 30,
        ..Default::default()
    });
    assert_eq!(
        emu.vs_peer().unwrap().bus.ppu.framebuffer[lower_idx],
        frame_a_peer,
        "restored VS Dual peer framebuffer must not be overwritten from stale frame B raw_pixels"
    );

    // Partially redraw the peer up to scanline 40 (leaving scanline 200 unredrawn),
    // then change brightness again while paused: scanline 200 must STILL not be
    // corrupted by stale frame B raw_pixels!
    for _ in 0..40_000 {
        emu.step_cpu();
        let sl = emu.vs_peer().unwrap().bus.ppu.scanline;
        if (30..=60).contains(&sl) {
            break;
        }
    }
    let peer_sl = emu.vs_peer().unwrap().bus.ppu.scanline;
    assert!((30..=60).contains(&peer_sl), "expected peer mid-frame, got scanline {peer_sl}");
    emu.set_color_settings(VideoColorSettings {
        brightness: 60,
        ..Default::default()
    });
    assert_eq!(
        emu.vs_peer().unwrap().bus.ppu.framebuffer[lower_idx],
        frame_a_peer,
        "partially redrawn VS Dual peer must keep lower scanlines intact until full frame completes"
    );

    // Once a full frame finishes, peer's raw buffer is complete and paused recolor works again.
    emu.step_frame();
    emu.step_frame();
    let after_full = emu.vs_peer().unwrap().bus.ppu.framebuffer[lower_idx];
    emu.set_color_settings(VideoColorSettings {
        brightness: -40,
        ..Default::default()
    });
    assert_ne!(
        emu.vs_peer().unwrap().bus.ppu.framebuffer[lower_idx],
        after_full,
        "after a full frame completes, paused recolor should update the VS Dual peer"
    );
}

#[test]
fn paused_color_and_palette_changes_refresh_visible_frame_immediately() {
    use yukines_core::ppu::palette::{Palette, FULL_PAL_FILE_LEN};
    use yukines_core::VideoColorSettings;

    // Minimal NROM ROM: set $2001 = $20 (red emphasis, rendering off -> backdrop $3F00 = $09),
    // write backdrop color $16 (bright red) into $3F00, then loop forever.
    let code: &[u8] = &[
        0xAD, 0x02, 0x20, // LDA $2002 (reset latch)
        0xA9, 0x3F, 0x8D, 0x06, 0x20, // $2006 = $3F
        0xA9, 0x00, 0x8D, 0x06, 0x20, // $2006 = $00
        0xA9, 0x16, 0x8D, 0x07, 0x20, // $2007 = $16 (red)
        0xA9, 0x00, 0x8D, 0x06, 0x20, // reset $2006 away from $3Fxx
        0xA9, 0x00, 0x8D, 0x06, 0x20,
        0xA9, 0x20, 0x8D, 0x01, 0x20, // $2001 = red emphasis
        0x4C, 0x1E, 0x80, // JMP self
    ];
    let rom = build_nrom(code, 0, 0);
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&rom, "paused_recolor.nes").unwrap();
    emu.step_frame();
    emu.step_frame();

    // Now PAUSED (no further step_frame calls):
    let idx = 100 * FB_WIDTH + 100;
    let rgb_before = emu.frame_view().pixels[idx];
    let (r0, g0, b0) = rgb_channels(rgb_before);
    assert!(r0 > g0 + 20, "backdrop $16 should be reddish, got ({r0},{g0},{b0})");

    // 1. Live picture-color adjustment while paused updates RGB framebuffer immediately.
    emu.set_color_settings(VideoColorSettings {
        saturation: -100,
        ..Default::default()
    });
    let rgb_gray = emu.frame_view().pixels[idx];
    let (rg, gg, bg) = rgb_channels(rgb_gray);
    assert_eq!(rg, gg);
    assert_eq!(gg, bg);
    assert_ne!(rgb_gray, rgb_before);

    // 2. Switching to a 512-color custom palette while paused reflects bank-1 emphasis immediately.
    emu.set_color_settings(VideoColorSettings::default());
    let mut pal_bytes = vec![0x10u8; FULL_PAL_FILE_LEN];
    let emph1_entry = (64 + 0x16) * 3;
    pal_bytes[emph1_entry..emph1_entry + 3].copy_from_slice(&[0x12, 0xAB, 0xCD]);
    let pal512 = Palette::from_pal_file(&pal_bytes).unwrap();
    emu.set_palette(pal512);
    assert_eq!(emu.frame_view().pixels[idx], 0xFF12_ABCD);

    // 3. Composite video mode updates immediately while paused when color settings change.
    emu.set_composite_video(CompositeVideoMode::NtscComposite, false);
    let comp_before = emu.frame_view().pixels[100 * COMPOSITE_WIDTH + 200];
    emu.set_color_settings(VideoColorSettings {
        brightness: 60,
        ..Default::default()
    });
    let comp_after = emu.frame_view().pixels[100 * COMPOSITE_WIDTH + 200];
    assert_ne!(comp_before, comp_after);
}
