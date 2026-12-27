use super::nsf_bytes;
use yukines_bridge::{HostSession, NsfPlayback};
use yukines_core::media::nsf::{nsfe_to_nsf, NsfHeader, NsfPlayer};
use yukines_core::{Emulator, Machine};
use yukines_desktop::ui::log_dialog::NsfState;

fn chunk(bytes: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]) {
    bytes.extend((payload.len() as u32).to_le_bytes());
    bytes.extend(id);
    bytes.extend(payload);
}

fn nsfe(extra: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut file = b"NSFE".to_vec();
    chunk(
        &mut file,
        b"INFO",
        &[0, 0x80, 0x10, 0x80, 0x40, 0x80, 0, 0, 3, 1],
    );
    for &(tag, bytes) in extra {
        chunk(&mut file, tag, bytes);
    }
    let mut code = nsf_bytes(0, 0, None);
    // STA $10; STX $11; STY $12; RTS
    code[0x90..0x97].copy_from_slice(&[0x85, 0x10, 0x86, 0x11, 0x84, 0x12, 0x60]);
    chunk(&mut file, b"DATA", &code[128..]);
    chunk(&mut file, b"NEND", &[]);
    file
}

fn loaded(file: &[u8]) -> Emulator {
    let mut emu = Emulator::new();
    emu.load_nsf_from_bytes(file, "test.nsf").unwrap();
    emu
}

fn nsf2(flags: u8, init: &[u8]) -> Vec<u8> {
    let mut file = nsf_bytes(0, 0, None);
    file[5] = 2;
    file[6] = 2;
    file[124] = flags;
    file[125..128].copy_from_slice(&[0, 0x80, 0]);
    file[0x90..0x90 + init.len()].copy_from_slice(init);
    file
}

#[test]
fn canonical_playlist_uses_physical_indices_including_duplicates() {
    let auth = "小さな星を追いかけた記録 — 星夜\0乐队\0© 2025\0Archivist\0";
    let file = nsfe(&[
        (b"plst", &[2, 0, 2, 1]),
        (b"auth", auth.as_bytes()),
        (b"psfx", &[1, 2, 2]),
        (b"text", "附注\0".as_bytes()),
        (b"tlbl", "序曲\0効果音\0星空\0".as_bytes()),
        (b"taut", b"Intro\0\0Composer\0"),
        (b"time", &[255, 255, 255, 255, 0, 0, 0, 0, 0x10, 0x27, 0, 0]),
        (b"fade", &[0, 0, 0, 0, 255, 255, 255, 255, 0xd0, 7, 0, 0]),
        (b"regn", &[7, 2]),
        (b"RATE", &[1, 4, 2, 8, 0x88, 0x13]),
        (b"mixe", &[0, 0xa8, 0xfd, 0xff, 1, 1]),
        (b"misc", &[1]),
    ]);
    let converted = nsfe_to_nsf(&file).unwrap();
    for image in [&file, &converted] {
        let h = NsfHeader::parse(image).unwrap();
        assert_eq!((h.total_songs, h.starting_song), (4, 1));
        assert_eq!(h.title, auth.split('\0').next().unwrap());
        assert_eq!(h.artist, "乐队");
        assert_eq!(h.copyright, "© 2025");
        assert_eq!(h.metadata.ripper, "Archivist");
        assert_eq!(h.metadata.text, "附注");
        assert_eq!(h.metadata.tracks.len(), 3);
        assert_eq!(h.metadata.sound_effects, [1, 2, 2]);
        let first = h.track(1).unwrap();
        assert_eq!(first, h.track(3).unwrap());
        assert_eq!(first.label, "星空");
        assert_eq!(first.author, "Composer");
        assert!(first.sound_effect);
        assert_eq!((first.time_ms, first.fade_ms), (Some(10000), Some(2000)));
        assert_eq!(h.track(2).unwrap().time_ms, None);
        assert_eq!(h.track(2).unwrap().fade_ms, Some(0));
        assert_eq!(h.track(4).unwrap().time_ms, Some(0));
        assert_eq!(h.track(4).unwrap().fade_ms, None);
        assert!(h.track(5).is_none() && h.track(0).is_none());
        assert_eq!(
            (h.ntsc_speed, h.pal_speed, h.dendy_speed),
            (1025, 2050, 5000)
        );
        let mut emu = loaded(image);
        assert_eq!(emu.bus().machine, Machine::Dendy);
        assert_eq!(&emu.bus().apu.channel_volumes[..3], &[50, 50, 100]);
        emu.step_frame();
        assert_eq!(&emu.bus().ram[0x10..=0x11], &[2, 2]);
        assert!((3..=5).contains(&emu.bus().ram[0x200]));
        emu.nsf_select_song(2);
        emu.step_frame();
        assert_eq!(&emu.bus().ram[0x10..=0x11], &[0, 2]);
    }
}

#[test]
fn invalid_chunks_are_bounded_and_mandatory_extensions_are_checked() {
    let mut short = nsfe(&[]);
    short.pop();
    assert!(NsfPlayer::new(&short).is_err());
    for bad in [
        nsfe(&[(b"NEW!", &[])]),
        nsfe(&[(b"plst", &[3])]),
        nsfe(&[(b"INFO", &[0; 10])]),
        nsfe(&[(b"RATE", &[1])]),
        nsfe(&[(b"NSF2", &[3])]),
        nsfe(&[(b"VRC7", &[1, 1])]),
        nsf2(0x80, &[0x60]),
        nsf2(0x04, &[0x60]),
    ] {
        assert!(NsfPlayer::new(&bad).is_err());
    }
    let mut file = nsf2(0x80, &[0x60]);
    chunk(&mut file, b"INFO", &[0; 10]);
    chunk(&mut file, b"NEND", &[]);
    assert!(NsfPlayer::new(&file).is_err());
    let mut short = nsf2(0, &[0x60]);
    short[127] = 0xff;
    assert!(NsfPlayer::new(&short).is_err());
    let mut file = nsfe(&[(b"VRC7", &[1; 153]), (b"BANK", &[0])]);
    file.extend_from_slice(b"ignore after NEND");
    let header = NsfHeader::parse(&file).unwrap();
    assert!(header.banked && header.metadata.ym2413);
    assert_eq!(header.metadata.patches.len(), 152);
    assert_eq!(header.starting_song, 2);
}

#[test]
fn v1_ignores_feature_byte_and_keeps_optional_tail_out_of_rom() {
    let mut file = nsf2(0xff, &[0x60]);
    file[5] = 1;
    chunk(&mut file, b"tlbl", b"Track one\0Two\0");
    chunk(&mut file, b"NEND", &[]);
    let mut emu = loaded(&file);
    let player = emu.nsf.as_ref().unwrap();
    assert_eq!(player.header.features, 0);
    assert_eq!(player.data.len(), 0x8000);
    assert_eq!(player.header.track(2).unwrap().label, "Two");
    emu.step_frame();
    assert_eq!(emu.bus().ram[0x200], 1);
}

#[test]
fn irq_registers_reload_on_underflow_and_acknowledge_only_on_read() {
    let mut file = nsf2(0x10, &[0x60]);
    file[0x807e..].copy_from_slice(&[0x23, 0x81]);
    let mut emu = loaded(&file);
    let bus = emu.bus_mut();
    assert_eq!(bus.cpu_read(0xfffe, 0), 0x23);
    assert_eq!(bus.cpu_read(0xffff, 0), 0x81);
    bus.cpu_write(0xfffe, 0x56, 0);
    assert_eq!(bus.cpu_read(0xfffe, 0), 0x56);
    bus.cpu_write(0x401b, 2, 0);
    bus.cpu_write(0x401c, 0, 0);
    bus.cpu_write(0x401d, 1, 0);
    assert_eq!(bus.cpu_read(0x401b, 0), 2);
    for _ in 0..3 {
        bus.tick_cart();
        bus.tick_cart();
        assert!(!bus.irq_line());
        bus.tick_cart();
        assert!(bus.irq_line());
        assert_eq!(bus.cpu_read(0x401d, 0), 0x81);
        assert_eq!(bus.cpu_read(0x401d, 0), 1);
        assert!(!bus.irq_line());
    }
    bus.cpu_write(0x401d, 0, 0);
    bus.cpu_write(0x401b, 0, 0);
    bus.cpu_write(0x401d, 1, 0);
    bus.tick_cart();
    bus.cpu_write(0x401d, 0, 0);
    assert!(bus.irq_line());
    assert_eq!(bus.cpu_read(0x401d, 0), 0x80);
    emu.step_frame();
    assert_eq!(emu.bus_mut().cpu_read(0xfffe, 0), 0x23);
}

#[test]
fn irq_runs_real_cpu_handler_during_suppressed_play() {
    let mut file = nsf2(
        0x50,
        &[
            0xa9, 0x60, 0x8d, 0xfe, 0xff, 0xa9, 0x80, 0x8d, 0xff, 0xff, // IRQ = $8060
            0xa9, 0xff, 0x8d, 0x1b, 0x40, 0xa9, 3, 0x8d, 0x1c, 0x40, // 1024 cycles
            0xa9, 1, 0x8d, 0x1d, 0x40, 0x58, 0x60, // enable, CLI, RTS
        ],
    );
    file[0xe0..0xe6].copy_from_slice(&[0xe6, 0x30, 0xad, 0x1d, 0x40, 0x40]); // INC; ack; RTI
    let mut emu = loaded(&file);
    for _ in 0..3 {
        emu.step_frame();
    }
    assert!((80..=90).contains(&emu.bus().ram[0x30]));
    assert_eq!(emu.bus().ram[0x200], 0);
}

#[test]
fn double_init_and_periodic_nmi_preserve_continuous_program_registers() {
    for flags in [0x20, 0x60] {
        let mut file = nsf2(
            flags,
            &[
                0xc0, 0x80, 0xd0, 0x05, 0x84, 0x20, 0xa9, 0xff,
                0x60, // first: STY; clobber A; RTS
                0x84, 0x21, 0x85, 0x22, 0x86, 0x23, // second: save Y, A, X
                0x85, 0x24, 0x86, 0x25, 0x84, 0x26, 0x4c, 0x1f,
                0x80, // $801F: store in a loop
            ],
        );
        file[0xc0..0xca].copy_from_slice(&[0xee, 0, 2, 0xa9, 7, 0xa2, 8, 0xa0, 9, 0x60]);
        let mut emu = loaded(&file);
        emu.nsf_select_song(2);
        for _ in 0..9 {
            emu.step_frame();
        }
        assert_eq!(&emu.bus().ram[0x20..=0x26], &[0x80, 0x81, 1, 0, 1, 0, 0x81]);
        if flags == 0x20 {
            assert!((7..=9).contains(&emu.bus().ram[0x200]));
        } else {
            assert_eq!(emu.bus().ram[0x200], 0);
        }
    }
}

#[test]
fn returning_second_init_falls_back_to_idle_once_and_play_does_not_reenter() {
    let mut file = nsf2(0x20, &[0xe6, 0x21, 0x60]);
    file[110..112].copy_from_slice(&200u16.to_le_bytes());
    // Play runs longer than its requested period. Count completions and nesting depth.
    let code = [
        0xe6, 0x22, 0xa5, 0x22, 0x85, 0x23, 0xa2, 0xff, 0xca, 0xd0, 0xfd, 0xc6, 0x22, 0xe6, 0x24,
        0x60,
    ];
    file[0xc0..0xc0 + code.len()].copy_from_slice(&code);
    let mut emu = loaded(&file);
    for _ in 0..4 {
        emu.step_frame();
    }
    assert_eq!(emu.bus().ram[0x21], 2);
    assert_eq!(emu.bus().ram[0x23], 1);
    assert!(emu.bus().ram[0x24] > 30);
    assert!(emu.cpu().s >= 0xf3);
}

#[test]
fn untimed_silence_advances_loops_and_respects_disable() {
    let mut emu = loaded(&nsfe(&[(b"plst", &[2, 0])]));
    emu.nsf.as_mut().unwrap().playback = NsfPlayback {
        duration_ms: 0,
        fade_ms: 0,
        silence_ms: 45,
        ..Default::default()
    };
    for song in [1, 2, 1] {
        emu.step_frame();
        assert_eq!(emu.nsf.as_ref().unwrap().current_song, song);
        assert_eq!(emu.bus().ram[0x10], if song == 1 { 2 } else { 0 });
        emu.step_frame();
        assert_eq!(emu.nsf.as_ref().unwrap().current_song, song);
        emu.step_frame();
        assert_eq!(emu.nsf.as_ref().unwrap().elapsed_ms, 0);
    }
    emu.nsf.as_mut().unwrap().playback.silence_ms = 0;
    for _ in 0..20 {
        emu.step_frame();
    }
    assert!(emu.nsf.as_ref().unwrap().elapsed_ms > 300);
    assert_eq!(emu.nsf.as_ref().unwrap().current_song, 2);
}

#[test]
fn shuffle_on_silence_uses_playlist_positions_even_with_duplicate_tracks() {
    for playlist in [&[2][..], &[2, 2], &[2, 0, 2, 1]] {
        let mut emu = loaded(&nsfe(&[(b"plst", playlist)]));
        emu.nsf.as_mut().unwrap().playback = NsfPlayback {
            duration_ms: 0,
            silence_ms: 1,
            shuffle: true,
            ..Default::default()
        };
        let count = playlist.len() as i32;
        emu.nsf_select_song(count);
        for _ in 0..8 {
            let before = emu.nsf.as_ref().unwrap().current_song;
            emu.step_frame();
            // INIT received the physical index for the just-finished position.
            assert_eq!(emu.bus().ram[0x10], playlist[(before - 1) as usize]);
            let player = emu.nsf.as_ref().unwrap();
            assert_eq!(player.elapsed_ms, 0);
            assert!((1..=count).contains(&player.current_song));
            assert_eq!(player.current_song == before, count == 1);
        }
    }
}

#[test]
fn repeat_takes_priority_after_fade_without_blocking_manual_selection() {
    let timing = [20, 0, 0, 0, 0, 0, 0, 0, 20, 0, 0, 0];
    let file = nsfe(&[(b"plst", &[2, 0]), (b"time", &timing), (b"fade", &timing)]);
    let mut host = HostSession::new();
    let mut live = host.live_config().clone();
    assert!(!live.nsf_playback.shuffle && !live.nsf_playback.repeat);
    live.nsf_playback.repeat = true;
    host.set_live_config(live.clone()).unwrap();
    host.load_bytes(&file, "repeat.nsfe").unwrap();
    for song in [1, 2] {
        host.nsf_select_song(song).unwrap();
        host.step_frame().unwrap();
        host.step_frame().unwrap();
        let (current, elapsed) = host.nsf_progress().unwrap();
        assert_eq!(current, song);
        assert!((20..40).contains(&elapsed));
        if song == 2 {
            // Enabling shuffle during a fade must not interrupt it or cancel repeat.
            live.nsf_playback.shuffle = true;
            host.set_live_config(live.clone()).unwrap();
            assert_eq!(host.nsf_progress(), Some((current, elapsed)));
        }
        host.step_frame().unwrap();
        assert_eq!(host.nsf_progress(), Some((song, 0)));
    }
    // Two positions leave exactly one valid shuffle destination.
    live.nsf_playback.repeat = false;
    host.set_live_config(live).unwrap();
    for _ in 0..3 {
        host.step_frame().unwrap();
    }
    assert_eq!(host.nsf_progress(), Some((1, 0)));
}

#[test]
fn explicit_time_and_fade_override_all_fallbacks_and_update_the_track_list() {
    let file = nsfe(&[
        (b"plst", &[2, 0, 2]),
        (b"tlbl", "第1曲\0\0Stars\0".as_bytes()),
        (b"taut", b"\0\0Band\0"),
        (b"time", &[0, 0, 0, 0, 0, 0, 0, 0, 60, 0, 0, 0]),
        (b"fade", &[0, 0, 0, 0, 0, 0, 0, 0, 40, 0, 0, 0]),
    ]);
    let mut host = HostSession::new();
    let mut live = host.live_config().clone();
    live.nsf_playback = NsfPlayback {
        duration_ms: 20,
        fade_ms: 0,
        silence_ms: 1,
        ..Default::default()
    };
    host.set_live_config(live).unwrap();
    host.load_bytes(&file, "test.nsfe").unwrap();
    let info = host.nsf_info().unwrap();
    let mut list = NsfState::from_info(&info);
    assert_eq!(list.tracks[0].title, "Stars — Band");
    assert_eq!(list.tracks[0].duration, Some(0.06));
    assert_eq!(list.tracks[0].fade_ms, 40);
    assert_eq!(list.tracks[1].title, "第1曲");
    assert_eq!(list.tracks[2].title, list.tracks[0].title);
    for _ in 0..5 {
        host.step_frame().unwrap();
    }
    let (song, elapsed) = host.nsf_progress().unwrap();
    assert_eq!(song, 1);
    assert!((70..100).contains(&elapsed));
    for _ in 0..2 {
        if host.nsf_progress().unwrap().0 == 1 {
            host.step_frame().unwrap();
        }
    }
    assert_eq!(host.nsf_progress(), Some((2, 0)));
    list.follow(2);
    assert_eq!(list.selected_song(), 2);
    host.step_frame().unwrap();
    assert_eq!(host.nsf_progress(), Some((3, 0)));
    assert!(host.nsf_select_song(4).is_err());
    host.nsf_select_song(1).unwrap();
    assert_eq!(host.nsf_progress(), Some((1, 0)));
}

#[test]
fn channel_levels_follow_mixer_controls_ignore_dc_and_clear_on_selection() {
    use yukines_core::audio::AudioChannel;

    let mut file = nsf2(
        0,
        &[
            0xc9, 0, 0xf0, 1, 0x60, // Song 2 returns without enabling any channels.
            0xa9, 1, 0x8d, 0x15, 0x40, // Enable SQ1.
            0xa9, 0xbf, 0x8d, 0, 0x40, // 50% duty, constant volume 15.
            0xa9, 0x80, 0x8d, 2, 0x40, 0xa9, 0xf8, 0x8d, 3, 0x40,
            0xa9, 0x7f, 0x8d, 0x11, 0x40, // Hold the DMC DAC at 127.
            0x8d, 0, 0x90, // VRC6 pulse, 50% duty, volume 15.
            0xa9, 0x40, 0x8d, 1, 0x90, 0xa9, 0x80, 0x8d, 2, 0x90, 0x60,
        ],
    );
    file[123] = 1; // VRC6
    let mut host = HostSession::new();
    assert_eq!(host.nsf_channel_levels(), [0; 11]);
    host.load_bytes(&file, "meters.nsf").unwrap();
    host.step_frame().unwrap();
    for (pulse, vrc6) in [(false, true), (true, false), (true, true)] {
        let mut live = host.live_config().clone();
        live.enable_pulse1 = pulse;
        live.channel_volumes[AudioChannel::Vrc6.index()] = if vrc6 { 100 } else { 0 };
        host.set_live_config(live).unwrap();
        host.step_frame().unwrap();
        let levels = host.nsf_channel_levels();
        assert!(levels.iter().all(|&level| level <= 15));
        let mut active = [false; 11];
        active[0] = pulse;
        active[5] = vrc6;
        assert_eq!(levels.map(|level| level > 0), active, "{levels:?}");
    }
    host.nsf_select_song(2).unwrap();
    assert_eq!(host.nsf_channel_levels(), [0; 11]);
    host.step_frame().unwrap();
    assert_eq!(host.nsf_channel_levels(), [0; 11]);
}

#[test]
fn channel_levels_attenuate_during_the_track_fade() {
    let mut host = HostSession::new();
    let mut live = host.live_config().clone();
    live.nsf_playback.duration_ms = 32;
    live.nsf_playback.fade_ms = 80;
    host.set_live_config(live).unwrap();
    host.load_bytes(&nsf_bytes(0, 0, None), "fade.nsf").unwrap();
    host.step_frame().unwrap();
    let full = host.nsf_channel_levels()[0];
    for _ in 0..4 {
        host.step_frame().unwrap();
    }
    let faded = host.nsf_channel_levels()[0];
    assert!((1..full).contains(&faded), "SQ1 {full} -> {faded}");
}

#[test]
fn pcm_fade_attenuates_both_channels_without_muting_the_next_song() {
    let mut file = nsf_bytes(0, 0, None);
    file[6] = 2;
    let mut plain = loaded(&file);
    let mut faded = loaded(&file);
    for emu in [&mut plain, &mut faded] {
        emu.bus_mut().apu.stereo = true;
        emu.nsf.as_mut().unwrap().playback.silence_ms = 20;
    }
    faded.nsf.as_mut().unwrap().playback.duration_ms = 32;
    faded.nsf.as_mut().unwrap().playback.fade_ms = 80;
    let mut peaks = Vec::new();
    for _ in 0..7 {
        let mut a = [0; 4096];
        let mut b = [0; 4096];
        plain.step_frame();
        faded.step_frame();
        let n = plain.bus_mut().apu.read_samples(&mut a);
        assert_eq!(faded.bus_mut().apu.read_samples(&mut b), n);
        let peak = |x: &[i16]| x.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!(peak(&a) > 32);
        for (original, scaled) in a.iter().zip(&b).take(n) {
            assert!(original.unsigned_abs() >= scaled.unsigned_abs());
        }
        peaks.push(f64::from(peak(&b)) / f64::from(peak(&a)));
    }
    assert_eq!(peaks[0], 1.0);
    assert!(peaks[4] > 0.45 && peaks[4] < 0.75, "{peaks:?}");
    assert!(peaks[6] < 0.25, "{peaks:?}");
    assert_eq!(plain.nsf.as_ref().unwrap().current_song, 1);
    assert_eq!(faded.nsf.as_ref().unwrap().current_song, 2);
    faded.step_frame();
    let mut pcm = [0; 4096];
    faded.bus_mut().apu.read_samples(&mut pcm);
    assert!(pcm.iter().any(|s| s.unsigned_abs() > 32));
}

#[test]
fn unaligned_banks_are_zero_padded_and_reselected_for_each_init() {
    let mut file = nsf_bytes(0, 0, Some([0, 1, 2, 3, 4, 5, 6, 7]));
    file[8] = 0x10;
    file[128] = 0x60;
    file[128 + 0x30] = 0x60;
    let mut emu = loaded(&file);
    assert_eq!(emu.bus_mut().cpu_read(0x8000, 0), 0);
    assert_eq!(emu.bus_mut().cpu_read(0x8010, 0), 0x60);
    emu.bus_mut().cpu_write(0x5ff8, 1, 0);
    assert_eq!(emu.bus_mut().cpu_read(0x8010, 0), 0xea);
    emu.step_frame();
    assert_eq!(emu.bus_mut().cpu_read(0x8010, 0), 0x60);
}

#[test]
fn nsf2_owns_no_internal_ram_and_reset_restarts_the_current_track() {
    let mut emu = loaded(&nsf2(0, &[0xa9, 0x55, 0x8d, 0xf0, 7, 0x60]));
    emu.nsf_select_song(2);
    for _ in 0..4 {
        emu.step_frame();
    }
    assert_eq!(emu.bus().ram[0x7f0], 0x55);
    assert_eq!(emu.bus().ram[0x200], 4);
    emu.config.region_mode = 2;
    emu.reset();
    assert_eq!(emu.bus().machine, Machine::Pal);
    assert_eq!(emu.nsf.as_ref().unwrap().elapsed_ms, 0);
    emu.step_frame();
    assert_eq!(emu.bus().ram[0x200], 1);
    emu.soft_reset();
    assert_eq!(emu.nsf.as_ref().unwrap().current_song, 2);
    assert_eq!(emu.nsf.as_ref().unwrap().elapsed_ms, 0);
}

#[test]
fn legacy_driver_can_clear_upper_ram_and_keep_its_work_area() {
    let mut file = nsf_bytes(0, 0, None);
    // LDX #26; LDA #$10; STA $07e2,X; DEX; BPL -6; RTS
    let init = [0xa2, 26, 0xa9, 0x10, 0x9d, 0xe2, 7, 0xca, 0x10, 0xfa, 0x60];
    file[0x90..0x90 + init.len()].copy_from_slice(&init);
    let mut emu = loaded(&file);
    for _ in 0..6 {
        emu.step_frame();
    }
    assert_eq!(&emu.bus().ram[0x7e2..=0x7fc], &[0x10; 27]);
    assert_eq!(emu.bus().ram[0x200], 6);
    assert_eq!(emu.cpu().s, 0xfd);
}
