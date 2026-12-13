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
    let tmp = std::env::temp_dir().join("yukines_test_qd_bios.rom");
    std::fs::write(&tmp, &bios).unwrap();

    let mut emu = Emulator::new();
    emu.config.fds_bios_path = tmp.to_string_lossy().into_owned();
    emu.config.load_battery_from_disk = false;
    emu.config.auto_save_battery = false;
    emu.load_rom_from_bytes(&qd, "demo.qd").unwrap();
    let _ = std::fs::remove_file(&tmp);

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
    for tab in yukines_desktop::native_ui::win32::dialog::measure_spec(&spec, 96) {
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
        use yukines_desktop::native_ui::win32::menu::MenuBarHost;
        use yukines_desktop::ui::menus;

        let empty = MenuSnapshot::default();
        let host = MenuBarHost::build(&menus::build_menu(&empty, false)).unwrap();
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
