//! Four Score protocol and PPU overclock tests (P2/T08 gate).

use yukines_core::input::ControllerMode;
use yukines_core::Emulator;
use yukines_tests::testrom_path;

fn load_240pee() -> Emulator {
    let mut emu = Emulator::new();
    emu.load_rom(&testrom_path("games/240pee.nes").to_string_lossy())
        .expect("240pee loads");
    emu
}

#[test]
fn four_score_signature_and_pads34() {
    let mut emu = load_240pee();
    // The ROM database auto-selects a Zapper on port 2. This test uses a Four Score.
    emu.config.port2_device = "NesController".into();
    emu.reconnect_devices();
    emu.bus_mut().input.controller_mode = ControllerMode::FourScore;

    emu.bus_mut().input.controller1.set_buttons(0x01); // pad1 A
    emu.bus_mut().input.controller3.set_buttons(0x02); // pad3 B

    emu.bus_mut().cpu_write(0x4016, 1, 0);
    emu.bus_mut().cpu_write(0x4016, 0, 0); // strobe off -> index reset

    // reads 1-8: pad 1 (A pressed -> first read is 1)
    assert_eq!(1, emu.bus_mut().cpu_read(0x4016, 0) & 1);
    for _ in 0..7 {
        assert_eq!(0, emu.bus_mut().cpu_read(0x4016, 0) & 1);
    }

    // reads 9-16: pad 3 (B pressed -> second read is 1)
    assert_eq!(0, emu.bus_mut().cpu_read(0x4016, 0) & 1);
    assert_eq!(1, emu.bus_mut().cpu_read(0x4016, 0) & 1);
    for _ in 0..6 {
        assert_eq!(0, emu.bus_mut().cpu_read(0x4016, 0) & 1);
    }

    // reads 17-24: signature $10 shifted from bit 23 -> 0001 0000
    for expected in [0, 0, 0, 1, 0, 0, 0, 0] {
        assert_eq!(expected, emu.bus_mut().cpu_read(0x4016, 0) & 1);
    }

    // beyond 24: returns 1
    assert_eq!(1, emu.bus_mut().cpu_read(0x4016, 0) & 1);

    // port 2 signature is $20 -> 0010 0000
    emu.bus_mut().cpu_write(0x4016, 1, 0);
    emu.bus_mut().cpu_write(0x4016, 0, 0);
    for _ in 0..16 {
        emu.bus_mut().cpu_read(0x4017, 0);
    }
    for expected in [0, 0, 1, 0, 0, 0, 0, 0] {
        assert_eq!(expected, emu.bus_mut().cpu_read(0x4017, 0) & 1);
    }
}

#[test]
fn nes_mode_still_uses_standard_controller() {
    let mut emu = load_240pee();
    emu.bus_mut().input.controller_mode = ControllerMode::Nes;
    emu.set_buttons1(0x01);
    emu.bus_mut().cpu_write(0x4016, 1, 0);
    for _ in 0..4 {
        emu.step_cpu(); // strobe latches on a GET cycle
    }
    emu.bus_mut().cpu_write(0x4016, 0, 0);
    emu.step_cpu();
    assert_eq!(1, emu.bus_mut().cpu_read(0x4016, 0) & 1);
}

#[test]
fn overclock_extends_frame_length() {
    let mut emu = load_240pee();
    let c0 = emu.cpu().cycle;
    emu.step_frame();
    let base_len = emu.cpu().cycle - c0;

    emu.bus_mut().ppu.overclock_extra_lines = 100;
    let c1 = emu.cpu().cycle;
    emu.step_frame();
    let oc_len = emu.cpu().cycle - c1;

    // the overclocked frame additionally traverses the vblank region the base
    // measurement stopped at: delta ~= (121 lines * 341) / 3
    let delta = oc_len - base_len;
    assert!(
        (13400..=14300).contains(&delta),
        "overclock delta {delta} out of range"
    );
}

#[test]
fn overclock_before_nmi_delays_vblank_and_keeps_audio_pacing() {
    use yukines_core::Machine;
    use yukines_tests::synthetic_rom::{build, Spec};

    // Verify NTSC, PAL, and Dendy scanline geometry and audio suppression.
    for (region_mode, expected_machine, base_vbl, base_pre) in [
        (1u8, Machine::Ntsc, 241, 261),
        (2u8, Machine::Pal, 241, 311),
        (3u8, Machine::Dendy, 291, 311),
    ] {
        let rom = build(Spec {
            prg_banks16k: 2,
            ..Default::default()
        });
        let mut base = Emulator::new();
        base.config.region_mode = region_mode;
        base.load_rom_from_bytes(&rom, "oc_region.nes").unwrap();
        assert_eq!(base.bus().machine, expected_machine);

        let mut buf = [0i16; 4096];
        // Warm up 2 frames, then measure audio samples over 10 steady frames.
        for _ in 0..2 {
            base.step_frame();
            let _ = base.bus_mut().apu.read_samples(&mut buf);
        }
        let mut base_samples = 0usize;
        for _ in 0..10 {
            base.step_frame();
            base_samples += base.bus_mut().apu.read_samples(&mut buf);
        }

        let mut oc = Emulator::new();
        oc.config.region_mode = region_mode;
        oc.load_rom_from_bytes(&rom, "oc_region.nes").unwrap();
        oc.bus_mut().ppu.overclock_before_nmi = 80;
        oc.bus_mut().ppu.overclock_extra_lines = 40;
        assert_eq!(oc.bus().ppu.vblank_scanline(), base_vbl + 80);
        assert_eq!(oc.bus().ppu.pre_render_scanline(), base_pre + 80 + 40);

        for _ in 0..2 {
            oc.step_frame();
            let _ = oc.bus_mut().apu.read_samples(&mut buf);
        }
        let mut oc_samples = 0usize;
        for _ in 0..10 {
            oc.step_frame();
            oc_samples += oc.bus_mut().apu.read_samples(&mut buf);
        }
        let diff = base_samples.abs_diff(oc_samples);
        assert!(
            diff <= 8,
            "region {region_mode}: overclock altered audio pacing ({base_samples} vs {oc_samples})"
        );
    }
}

#[test]
fn overclock_before_nmi_gives_cpu_headroom_before_vblank_nmi() {
    use yukines_tests::synthetic_rom::{build, Spec};

    // Synthetic NROM program:
    //   Reset ($8000): enable NMI ($2000 = $80), wait until harness sets $03 = 1 at scanline 0,
    //                  then execute ~29,440 CPU cycles of main-loop work (> 241 visible+post lines
    //                  = ~27,393 cycles) and write $55 to $00.
    //   NMI   ($8040): if $03 == 0, ignore (RTI); else copy $00 into $01 and spin.
    let mut rom = build(Spec {
        prg_banks16k: 2,
        ..Default::default()
    });
    let reset: &[u8] = &[
        0x78, // SEI
        0xA9, 0x00, // LDA #$00
        0x85, 0x00, // STA $00 (work done flag)
        0x85, 0x01, // STA $01 (observed by NMI)
        0x85, 0x03, // STA $03 (start trigger set by harness at scanline 0)
        0xA9, 0x80, // LDA #$80
        0x8D, 0x00, 0x20, // STA $2000 (enable NMI)
        // wait_start: ($800E)
        0xA5, 0x03, // LDA $03
        0xF0, 0xFC, // BEQ wait_start
        // heavy_work: 23 * 256 * 5 = ~29,440 cycles (> 27,393 cycles in lines 0..241)
        0xA2, 0x17, // LDX #23
        0xA0, 0x00, // LDY #0
        // inner: ($8016)
        0x88, // DEY (2)
        0xD0, 0xFD, // BNE inner (3)
        0xCA, // DEX (2)
        0xD0, 0xFA, // BNE inner (3)
        0xA9, 0x55, // LDA #$55
        0x85, 0x00, // STA $00 (work finished!)
        // idle: ($8020)
        0x4C, 0x20, 0x80, // JMP idle
    ];
    let nmi: &[u8] = &[
        0xA5, 0x03, // LDA $03
        0xD0, 0x01, // BNE record ($8045)
        0x40, // RTI
        // record: ($8045)
        0xA5, 0x00, // LDA $00
        0x85, 0x01, // STA $01
        0x4C, 0x49, 0x80, // JMP $8049
    ];
    rom[16..16 + reset.len()].copy_from_slice(reset);
    rom[16 + 0x40..16 + 0x40 + nmi.len()].copy_from_slice(nmi);
    rom[16 + 0x7FFA..16 + 0x7FFC].copy_from_slice(&[0x40, 0x80]); // NMI = $8040
    rom[16 + 0x7FFC..16 + 0x7FFE].copy_from_slice(&[0x00, 0x80]); // RESET = $8000

    let run = |before_nmi: i32, after_nmi: i32| -> u8 {
        let mut emu = Emulator::new();
        emu.config.region_mode = 1; // NTSC
        emu.load_rom_from_bytes(&rom, "headroom.nes").unwrap();
        emu.bus_mut().ppu.overclock_before_nmi = before_nmi;
        emu.bus_mut().ppu.overclock_extra_lines = after_nmi;
        // Let reset reach wait_start, then advance cleanly to scanline 0.
        emu.step_frame();
        let mut guard = 0usize;
        while emu.bus().ppu.scanline != 0 {
            emu.step_cpu();
            guard += 1;
            assert!(guard < 100_000, "timed out waiting for scanline 0");
        }
        emu.bus_mut().ram[3] = 1;
        for _ in 0..3 {
            emu.step_frame();
        }
        emu.bus().ram[1]
    };

    // Stock NTSC and AfterNmi-only (+100) both miss the VBlank NMI deadline.
    assert_eq!(run(0, 0), 0x00);
    assert_eq!(run(0, 100), 0x00);
    // BeforeNmi (+100 lines ≈ +11,366 CPU cycles before NMI): work finishes in time.
    assert_eq!(run(100, 0), 0x55);
}

#[test]
fn overclock_live_reduction_mid_extra_scanline_runs_prerender_and_clears_vbl() {
    let mut emu = load_240pee();
    emu.bus_mut().ppu.overclock_before_nmi = 100;
    emu.bus_mut().ppu.overclock_extra_lines = 100;

    // Advance into the extra AfterNmi region past stock pre_render (261).
    let mut reached_high = false;
    for _ in 0..500_000 {
        emu.step_cpu();
        if emu.bus().ppu.scanline >= 380 {
            assert!(emu.bus().ppu.is_overclock_scanline());
            reached_high = true;
            break;
        }
    }
    assert!(reached_high, "failed to reach extra overclock scanline");

    // Disable overclock mid-frame; latched values keep the pre-render line
    // intact so VBL/sprite flags clear cleanly before line 0 adopts 0/0.
    emu.bus_mut().ppu.overclock_before_nmi = 0;
    emu.bus_mut().ppu.overclock_extra_lines = 0;
    let mut saw_pre_render = false;
    let mut reached_line0 = false;
    for _ in 0..100_000 {
        emu.step_cpu();
        if emu.bus().ppu.is_pre_render_line() {
            saw_pre_render = true;
        }
        if emu.bus().ppu.scanline == 0 {
            reached_line0 = true;
            break;
        }
    }
    assert!(saw_pre_render, "pre-render line must not be skipped");
    assert!(reached_line0, "timed out waiting to wrap to scanline 0");
    // $2002 bit 7 must be cleared after pre-render dot 1.
    assert_eq!(emu.bus_mut().cpu_read(0x2002, 0) & 0x80, 0);
    assert_eq!(emu.bus().ppu.vblank_scanline(), 241);
    assert_eq!(emu.bus().ppu.pre_render_scanline(), 261);
}

#[test]
fn overclock_mid_frame_before_nmi_changes_keep_single_nmi_per_frame() {
    use yukines_tests::synthetic_rom::{build, Spec};

    // Enable NMI and count NMI entries in $00.
    let mut rom = build(Spec {
        prg_banks16k: 2,
        ..Default::default()
    });
    let reset: &[u8] = &[
        0x78, // SEI
        0xA9, 0x00, 0x85, 0x00, // STA $00
        0xA9, 0x80, 0x8D, 0x00, 0x20, // STA $2000 (NMI enable)
        0x4C, 0x0A, 0x80, // JMP $800A
    ];
    let nmi: &[u8] = &[0xE6, 0x00, 0x40]; // INC $00; RTI
    rom[16..16 + reset.len()].copy_from_slice(reset);
    rom[16 + 0x40..16 + 0x40 + nmi.len()].copy_from_slice(nmi);
    rom[16 + 0x7FFA..16 + 0x7FFC].copy_from_slice(&[0x40, 0x80]);
    rom[16 + 0x7FFC..16 + 0x7FFE].copy_from_slice(&[0x00, 0x80]);

    // Cover changes both before VBlank (missed NMI risk) and after VBlank
    // (duplicate NMI risk), plus immediate save/load round-trip after change.
    for (initial_before, change_line, new_before, roundtrip_state) in [
        (100, 260, 0, false),
        (100, 260, 200, false),
        (100, 260, 0, true),
        (0, 250, 100, false),
        (0, 250, 100, true),
        (100, 350, 200, false),
        (100, 350, 200, true),
    ] {
        let mut emu = Emulator::new();
        emu.config.region_mode = 1;
        emu.load_rom_from_bytes(&rom, "nmi_count.nes").unwrap();
        emu.bus_mut().ppu.overclock_before_nmi = initial_before;
        emu.step_frame();
        emu.bus_mut().ram[0] = 0;

        let mut steps = 0usize;
        while emu.bus().ppu.scanline < change_line {
            emu.step_cpu();
            steps += 1;
            assert!(steps < 80_000);
        }
        // Change BeforeNmi dynamically mid-frame.
        emu.bus_mut().ppu.overclock_before_nmi = new_before;
        if roundtrip_state {
            let state = emu.save_state().expect("save after mid-frame change");
            emu.load_state(&state).expect("reload after mid-frame change");
        }

        // Finish this frame cleanly to scanline 0.
        let mut wrap_steps = 0usize;
        while emu.bus().ppu.scanline != 0 {
            emu.step_cpu();
            wrap_steps += 1;
            assert!(wrap_steps < 120_000);
        }
        assert_eq!(
            emu.bus().ram[0], 1,
            "case ({initial_before} -> {new_before} at line {change_line}, rt={roundtrip_state}) must fire exactly 1 NMI"
        );
        assert_eq!(emu.bus().ppu.vblank_scanline(), 241 + new_before);
    }
}

#[test]
fn overclock_cross_config_savestate_preserves_nmi_and_prerender_boundaries() {
    use yukines_tests::synthetic_rom::{build, Spec};

    // Enable NMI and count entries in $00 without touching $2002 so VBL stays set until pre-render.
    let mut rom = build(Spec {
        prg_banks16k: 2,
        ..Default::default()
    });
    let reset: &[u8] = &[
        0x78,
        0xA9, 0x00, 0x85, 0x00,
        0xA9, 0x80, 0x8D, 0x00, 0x20,
        0x4C, 0x0A, 0x80,
    ];
    let nmi: &[u8] = &[0xE6, 0x00, 0x40];
    rom[16..16 + reset.len()].copy_from_slice(reset);
    rom[16 + 0x40..16 + 0x40 + nmi.len()].copy_from_slice(nmi);
    rom[16 + 0x7FFA..16 + 0x7FFC].copy_from_slice(&[0x40, 0x80]);
    rom[16 + 0x7FFC..16 + 0x7FFE].copy_from_slice(&[0x00, 0x80]);

    // (src_before, src_after, save_line, save_min_dot, dst_before, dst_after)
    for (sb, sa, save_line, save_min_dot, db, da) in [
        (100, 0, 260, 0, 0, 0),    // Before VBL -> lower Before: must still fire NMI once
        (0, 0, 250, 0, 100, 0),    // After VBL -> higher Before: must not fire second NMI
        (100, 0, 300, 0, 0, 0),    // Deep BeforeNmi -> 0/0: must fire NMI and run pre-render
        (0, 100, 261, 100, 0, 0),  // Exactly on new pre-render line past dot 1 -> must still clear VBL
        (100, 100, 380, 0, 0, 0),  // High AfterNmi -> 0/0: must execute pre-render and recover
    ] {
        let mut src = Emulator::new();
        src.config.region_mode = 1;
        src.load_rom_from_bytes(&rom, "cross_oc.nes").unwrap();
        src.bus_mut().ppu.overclock_before_nmi = sb;
        src.bus_mut().ppu.overclock_extra_lines = sa;
        src.step_frame();
        src.bus_mut().ram[0] = 0;

        let mut steps = 0usize;
        while src.bus().ppu.scanline < save_line
            || (src.bus().ppu.scanline == save_line && src.bus().ppu.dot < save_min_dot)
        {
            src.step_cpu();
            steps += 1;
            assert!(steps < 120_000);
        }
        let state = src.save_state().expect("save state");

        let mut dst = Emulator::new();
        dst.config.region_mode = 1;
        dst.load_rom_from_bytes(&rom, "cross_oc.nes").unwrap();
        dst.bus_mut().ppu.overclock_before_nmi = db;
        dst.bus_mut().ppu.overclock_extra_lines = da;
        dst.load_state(&state).expect("load cross-config state");

        let mut saw_pre_render = false;
        let mut reached_line0 = false;
        for _ in 0..120_000 {
            dst.step_cpu();
            if dst.bus().ppu.is_pre_render_line() {
                saw_pre_render = true;
            }
            if dst.bus().ppu.scanline == 0 {
                reached_line0 = true;
                break;
            }
        }
        assert!(
            saw_pre_render,
            "case ({sb}/{sa} @ {save_line}:{save_min_dot} -> {db}/{da}) skipped pre-render"
        );
        assert!(reached_line0, "timed out wrapping to line 0");
        assert_eq!(
            dst.bus().ram[0], 1,
            "case ({sb}/{sa} @ {save_line}:{save_min_dot} -> {db}/{da}) NMI count must be 1"
        );
        assert_eq!(
            dst.bus_mut().cpu_read(0x2002, 0) & 0x80,
            0,
            "case ({sb}/{sa} @ {save_line}:{save_min_dot} -> {db}/{da}) VBL flag must clear"
        );
        assert_eq!(dst.bus().ppu.vblank_scanline(), 241 + db);
        assert_eq!(dst.bus().ppu.pre_render_scanline(), 261 + db + da);
    }

    // Legacy snapshot without a PPOC trailer saved at line 250 (after NMI at 241)
    // restored onto a host with BeforeNmi=100 must NOT fire a duplicate NMI.
    let mut legacy_src = Emulator::new();
    legacy_src.config.region_mode = 1;
    legacy_src.load_rom_from_bytes(&rom, "legacy_oc.nes").unwrap();
    legacy_src.step_frame();
    legacy_src.bus_mut().ram[0] = 0;
    let mut steps = 0usize;
    while legacy_src.bus().ppu.scanline < 250 {
        legacy_src.step_cpu();
        steps += 1;
        assert!(steps < 80_000);
    }
    let mut legacy_state = legacy_src.save_state().expect("save state at line 250");
    let ppoc_pos = legacy_state
        .windows(4)
        .position(|w| w == b"PPOC")
        .expect("mid-vblank state contains PPOC trailer");
    legacy_state.drain(ppoc_pos..ppoc_pos + 8);

    let mut host = Emulator::new();
    host.config.region_mode = 1;
    host.load_rom_from_bytes(&rom, "legacy_oc.nes").unwrap();
    host.bus_mut().ppu.overclock_before_nmi = 100;
    host.load_state(&legacy_state).expect("load legacy state without PPOC");

    let mut saw_pre_render = false;
    let mut reached_line0 = false;
    for _ in 0..80_000 {
        host.step_cpu();
        if host.bus().ppu.is_pre_render_line() {
            saw_pre_render = true;
        }
        if host.bus().ppu.scanline == 0 {
            reached_line0 = true;
            break;
        }
    }
    assert!(saw_pre_render);
    assert!(reached_line0);
    assert_eq!(
        host.bus().ram[0], 1,
        "legacy snapshot without PPOC must not re-fire NMI when host has BeforeNmi=100"
    );
    assert_eq!(host.bus_mut().cpu_read(0x2002, 0) & 0x80, 0);
    assert_eq!(host.bus().ppu.vblank_scanline(), 341);
}

#[test]
fn overclock_prerender_sprite_fetch_matches_stock_line_number() {
    use yukines_tests::synthetic_rom::{build, Spec};

    // Place a solid color-1 sprite at Y = 5, X = 16. Let scanline 5 evaluate it
    // into secondary OAM, disable rendering before scanline 6 clears secondary OAM,
    // then re-enable rendering on the pre-render line before sprite loading (dots
    // 257..320). On stock NTSC the pre-render line is 261 (261u8 == 5), so the
    // retained Y = 5 sprite loads into scanline 0's shifters and draws visible
    // white pixels at X = 16..24. Overclock must preserve this exact result.
    let mut rom = build(Spec {
        prg_banks16k: 2,
        chr_banks8k: 1,
        ..Default::default()
    });
    // Tile 1 low plane = 0xFF, high plane = 0x00 -> palette index 1 ($3F11).
    rom[16 + 0x8000 + 16..16 + 0x8000 + 24].fill(0xFF);
    let reset: &[u8] = &[
        0x78,
        // $3F00 = $0F (black background), $3F11 = $30 (white sprite color 1)
        0xA9, 0x3F, 0x8D, 0x06, 0x20, 0xA9, 0x00, 0x8D, 0x06, 0x20, 0xA9, 0x0F, 0x8D, 0x07,
        0x20,
        0xA9, 0x3F, 0x8D, 0x06, 0x20, 0xA9, 0x11, 0x8D, 0x06, 0x20, 0xA9, 0x30, 0x8D, 0x07,
        0x20,
        0x4C, 0x1F, 0x80,
    ];
    rom[16..16 + reset.len()].copy_from_slice(reset);
    rom[16 + 0x7FFC..16 + 0x7FFE].copy_from_slice(&[0x00, 0x80]);

    let run = |before_nmi: i32, after_nmi: i32| -> Vec<u32> {
        let mut emu = Emulator::new();
        emu.config.region_mode = 1;
        emu.load_rom_from_bytes(&rom, "prerender_spr.nes").unwrap();
        emu.bus_mut().ppu.overclock_before_nmi = before_nmi;
        emu.bus_mut().ppu.overclock_extra_lines = after_nmi;
        emu.step_frame(); // finish palette setup
        emu.bus_mut().ppu.oam[0..4].copy_from_slice(&[5, 1, 0, 16]);

        // Advance to scanline 0 and enable rendering so scanline 5 evaluates OAM[0].
        let mut guard = 0usize;
        while emu.bus().ppu.scanline != 0 {
            emu.step_cpu();
            guard += 1;
            assert!(guard < 120_000);
        }
        emu.bus_mut().cpu_write(0x2001, 0x1E, 0);

        // Stop rendering after scanline 5 sprite loading finishes and wraps
        // sec_oam_addr back to 0 (dots 325..338), before scanline 6 clears it.
        guard = 0;
        while emu.bus().ppu.scanline < 5
            || (emu.bus().ppu.scanline == 5 && emu.bus().ppu.dot < 325)
        {
            emu.step_cpu();
            guard += 1;
            assert!(guard < 50_000);
        }
        assert!(emu.bus().ppu.scanline == 5 && emu.bus().ppu.dot < 338);
        emu.bus_mut().cpu_write(0x2001, 0x00, 0);

        // Re-enable rendering on the pre-render line before sprite fetch (dot 257).
        guard = 0;
        while !emu.bus().ppu.is_pre_render_line() || emu.bus().ppu.dot < 100 {
            emu.step_cpu();
            guard += 1;
            assert!(guard < 200_000);
        }
        assert!(emu.bus().ppu.dot < 257);
        emu.bus_mut().cpu_write(0x2001, 0x1E, 0);

        // Render through scanline 0 and capture the first scanline's pixels.
        emu.step_frame();
        emu.framebuffer()[..256].to_vec()
    };

    let stock = run(0, 0);
    let bg = stock[0];
    // Positive check: the retained Y = 5 sprite actually renders visibly at X = 16..24.
    assert!(
        stock[16..24].iter().all(|&px| px != bg),
        "baseline pre-render sprite must render visibly on scanline 0"
    );
    assert_eq!(stock, run(8, 0));
    assert_eq!(stock, run(100, 0));
    assert_eq!(stock, run(100, 100));
}

#[test]
fn overclock_is_disabled_during_nsf_playback() {
    use yukines_bridge::HostSession;

    // Minimal 128-byte NSF header + 16-byte driver (INIT/PLAY just RTS).
    let mut nsf = vec![0u8; 128 + 16];
    nsf[0..5].copy_from_slice(b"NESM\x1a");
    nsf[5] = 1; // version
    nsf[6] = 1; // total songs
    nsf[7] = 1; // starting song
    nsf[8..10].copy_from_slice(&0x8000u16.to_le_bytes()); // load
    nsf[10..12].copy_from_slice(&0x8000u16.to_le_bytes()); // init
    nsf[12..14].copy_from_slice(&0x8000u16.to_le_bytes()); // play
    nsf[0x6E..0x70].copy_from_slice(&16639u16.to_le_bytes()); // NTSC speed
    nsf[128] = 0x60; // RTS

    let mut base = HostSession::new();
    base.load_bytes(&nsf, "quiet.nsf").unwrap();
    for _ in 0..10 {
        base.step_frame().unwrap();
    }
    let base_ms = base.nsf_info().unwrap().elapsed_ms;

    let mut oc = HostSession::new();
    let mut live = oc.live_config().clone();
    live.overclock_before_nmi = 200;
    live.overclock_extra_lines = 200;
    oc.set_live_config(live).unwrap();
    oc.load_bytes(&nsf, "quiet.nsf").unwrap();
    for _ in 0..10 {
        oc.step_frame().unwrap();
    }
    let oc_ms = oc.nsf_info().unwrap().elapsed_ms;
    assert_eq!(base_ms, oc_ms, "overclock must not alter NSF timing");
}
