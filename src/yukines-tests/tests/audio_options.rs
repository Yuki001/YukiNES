use yukines_core::{Emulator, Machine};
use yukines_desktop::audio_effects::{Effects, Processor, RateControl, PROFILES};
use yukines_desktop::config::Config;
use yukines_desktop::native_ui::DialogValue;
use yukines_desktop::ui::settings::{ids, SettingsState};
use yukines_desktop::wav_writer::AudioFormat;
use yukines_tests::synthetic_rom::{build, Spec};

fn machine(mapper: u16) -> Emulator {
    let mut emu = Emulator::new();
    let rom = build(Spec {
        mapper,
        prg_banks16k: 2,
        ..Spec::default()
    });
    emu.load_rom_from_bytes(&rom, "audio.nes").unwrap();
    emu
}

fn render(emu: &mut Emulator, cycles: usize) -> Vec<i16> {
    let bus = emu.bus_mut();
    for _ in 0..cycles {
        bus.apu.tick(&mut bus.input, &mut bus.cart, Machine::Ntsc);
    }
    let mut output = vec![0; bus.apu.available()];
    bus.apu.read_samples(&mut output);
    output
}

#[test]
fn partial_pcm_reads_preserve_order_and_unused_output_across_wraparound() {
    for stereo in [false, true] {
        let mut pcm = machine(0);
        let mut reference = machine(0);
        for emu in [&mut pcm, &mut reference] {
            let apu = &mut emu.bus_mut().apu;
            apu.stereo = stereo;
            apu.set_sample_rate(192_000);
            apu.clear_samples();
        }
        let mut expected = std::collections::VecDeque::new();
        for step in 0..96 {
            let level = ((step * 17) & 127) as u8;
            reference.bus_mut().apu.write_register(0x4011, level);
            let cycles = 6_000 + (step * 349 % 1500);
            expected.extend(render(&mut reference, cycles));

            let bus = pcm.bus_mut();
            bus.apu.write_register(0x4011, level);
            for _ in 0..cycles {
                bus.apu.tick(&mut bus.input, &mut bus.cart, Machine::Ntsc);
            }
            assert_eq!(bus.apu.available(), expected.len());
            let mut buf = [i16::MIN; 8192];
            let limit = [0, 1, 339, 8192][step % 4];
            let n = bus.apu.read_samples(&mut buf[..limit]);
            assert_eq!(n, limit.min(expected.len()));
            assert!(buf[..n].iter().copied().eq(expected.drain(..n)));
            assert!(buf[n..].iter().all(|&sample| sample == i16::MIN));
            assert_eq!(bus.apu.available(), expected.len());
        }
        assert!(expected.is_empty());
    }
}

#[test]
fn held_dac_responds_immediately_to_volume_and_mute_changes() {
    let mut held = machine(0);
    let mut reference = machine(0);
    held.bus_mut().apu.write_register(0x4011, 80);
    for (volume, enabled, equivalent) in [
        (100, true, 80),
        (25, true, 20),
        (25, false, 0),
        (25, true, 20),
        (0, true, 0),
        (100, true, 80),
    ] {
        held.bus_mut().apu.channel_volumes[4] = volume;
        held.bus_mut().apu.channel_enabled[4] = enabled;
        reference.bus_mut().apu.write_register(0x4011, equivalent);
        assert_eq!(render(&mut held, 1051), render(&mut reference, 1051));
    }
}

#[test]
fn direct_dac_smoothing_preserves_dmc_state_and_small_steps() {
    for stereo in [false, true] {
        let step = |reduce, value| {
            let mut emu = machine(0);
            emu.bus_mut().apu.reduce_dmc_popping = reduce;
            emu.bus_mut().apu.stereo = stereo;
            emu.bus_mut().apu.clear_samples();
            render(&mut emu, 2000);
            emu.bus_mut().apu.write_register(0x4011, value);
            let pcm = render(&mut emu, 16000);
            (emu.bus().apu.dmc_counter, pcm)
        };
        let (level, original) = step(false, 126);
        let (smoothed, reduced) = step(true, 126);
        assert_eq!(level, smoothed);
        assert!(original[1].abs() > 1000);
        assert!(reduced[1].abs() < original[1].abs() / 10);
        assert!(reduced.iter().any(|s| s.abs() > 100));
        assert_eq!(step(false, 10), step(true, 10));
    }
}

#[test]
fn ultrasound_option_only_changes_triangle_audio() {
    let play = |silence, timer| {
        let mut emu = machine(0);
        let apu = &mut emu.bus_mut().apu;
        apu.silence_triangle_high_freq = silence;
        apu.write_register(0x4015, 4);
        apu.write_register(0x4008, 0xff);
        apu.write_register(0x400a, timer);
        apu.write_register(0x400b, 0x08);
        let pcm = render(&mut emu, 30000);
        (pcm, emu.save_state().unwrap())
    };
    let (quiet, state) = play(true, 1);
    let (raw, other) = play(false, 1);
    assert_eq!(state, other);
    assert_ne!(quiet, raw);
    assert_eq!(play(true, 32), play(false, 32));
}

#[test]
fn n163_serial_and_clean_mix_share_the_same_saved_phase() {
    let mut emu = machine(19);
    let bus = emu.bus_mut();
    for (index, value) in [(0, 0xff), (0x77, 5), (0x7f, 0x1f)] {
        bus.cpu_write(0xf800, index, 0);
        bus.cpu_write(0x4800, value, 0);
    }
    for _ in 0..30 {
        bus.cart.audio_clock(Machine::Ntsc);
    }
    let gains = [1.0; 13];
    let clean = bus.cart.mix_expansion_audio(&gains);
    bus.cart.data.multiplex_n163 = true;
    let serial = bus.cart.mix_expansion_audio(&gains);
    assert_ne!(serial, 0.0);
    assert!((clean - serial * 2.0).abs() < 1e-6);
    let saved = emu.save_state().unwrap();
    for _ in 0..15 {
        emu.bus_mut().cart.audio_clock(Machine::Ntsc);
    }
    assert!((emu.bus().cart.mix_expansion_audio(&gains) - serial * 3.0).abs() < 1e-6);
    emu.load_state(&saved).unwrap();
    assert_eq!(emu.bus().cart.mix_expansion_audio(&gains), serial);
}

fn processor(cfg: &Config, stereo: bool) -> Processor {
    Processor::new(Effects::new(cfg, AudioFormat::new(48000, stereo)))
}

#[test]
fn default_pcm_is_exact_and_profiles_filter_highs() {
    let mut cfg = Config::default();
    let input: Vec<i16> = [i16::MIN, i16::MAX].repeat(512);
    for stereo in [false, true] {
        let mut pcm = input.clone();
        processor(&cfg, stereo).process(&mut pcm);
        assert_eq!(pcm, input);
    }
    let mut peaks = vec![];
    for (index, profile) in PROFILES.iter().enumerate() {
        cfg.set("AudioProfile", index);
        assert_eq!(cfg.live().expansion_percent, profile.expansion_percent);
        let mut pcm = input.clone();
        processor(&cfg, false).process(&mut pcm);
        peaks.push(pcm[1023]);
    }
    assert!(
        peaks[1] < peaks[2] && peaks[2] < peaks[4] && peaks[4] < peaks[3] && peaks[3] < peaks[0]
    );
}

#[test]
fn crossfeed_preserves_mono_and_center_and_softens_hard_pan() {
    let mut cfg = Config::default();
    cfg.set("AudioCrossfeed", true);
    let mut pcm = [10000, 0].repeat(200);
    processor(&cfg, false).process(&mut pcm);
    assert_eq!(pcm, [10000, 0].repeat(200));
    processor(&cfg, true).process(&mut pcm);
    assert!(pcm[399] > 1000 && pcm[398] < 9000);
    let mut centered = [2000; 200];
    processor(&cfg, true).process(&mut centered);
    assert_eq!(centered, [2000; 200]);
}

#[test]
fn reverb_survives_block_boundaries_and_reset_clears_tail() {
    let mut cfg = Config::default();
    cfg.set("AudioReverb", true);
    let mut dsp = processor(&cfg, false);
    let mut impulse = [0; 100];
    impulse[0] = 20000;
    dsp.process(&mut impulse);
    let mut tail = [0; 2400];
    dsp.process(&mut tail);
    assert!(tail.iter().any(|s| *s != 0));
    dsp.reset();
    tail.fill(0);
    dsp.process(&mut tail);
    assert_eq!(tail, [0; 2400]);
}

#[test]
fn equalizer_has_independent_bands_and_saturates() {
    let mut cfg = Config::default();
    cfg.set("EqBassDb", 6);
    let mut bass = [10000; 1000];
    processor(&cfg, false).process(&mut bass);
    assert!((19950..19960).contains(&bass[999]));
    cfg.set("EqTrebleDb", -12);
    let mut highs = [10000, -10000].repeat(500);
    processor(&cfg, false).process(&mut highs);
    assert!(highs[999].abs() < 6000);
    for band in ["EqBassDb", "EqMidDb", "EqTrebleDb"] {
        cfg.set(band, 12);
    }
    let mut loud = [20000, -20000];
    processor(&cfg, false).process(&mut loud);
    assert_eq!(loud, [i16::MAX, i16::MIN]);
}

#[test]
fn rate_control_limits_pitch_and_stabilizes_both_directions_of_drift() {
    for clock in [0.997, 1.003] {
        let mut control = RateControl::default();
        let mut queued = 50.0;
        for _ in 0..10000 {
            let ratio = control.ratio(queued, 50.0);
            assert!((0.995..=1.005).contains(&ratio));
            queued += (clock - ratio) * 16.64;
            assert!((25.0..75.0).contains(&queued));
        }
        assert!((control.ratio(queued, 50.0) - clock).abs() < 0.0001);
    }
}

#[test]
fn audio_settings_apply_round_trip_and_cancel() {
    let dir = yukines_tests::TempDirGuard::new("audio-options");
    let open = |cfg: &Config| SettingsState::new_with_devices(cfg, false, None, dir.path(), vec![]);
    let mut state = open(&Config::default());
    let defaults = state.config.live();
    assert!(defaults.clean_n163 && defaults.silence_triangle_high_freq);
    assert!(!defaults.reduce_dmc_popping);
    for id in [
        ids::REDUCE_DMC,
        ids::CROSSFEED,
        ids::REVERB,
        ids::DYNAMIC_RATE,
    ] {
        state.apply_value(id, DialogValue::Bool(true));
    }
    for id in [ids::CLEAN_N163, ids::SILENCE_TRIANGLE] {
        state.apply_value(id, DialogValue::Bool(false));
    }
    for (id, index) in [
        (ids::AUDIO_PROFILE, 3),
        (ids::EQ_BASS, 8),
        (ids::EQ_MID, 12),
        (ids::EQ_TREBLE, 14),
        (ids::BACKGROUND_VOLUME, 2),
        (ids::FAST_VOLUME, 1),
    ] {
        state.apply_value(id, DialogValue::Index(index));
    }
    state.apply().unwrap();
    let mut restored = open(&state.config);
    let cfg = &restored.config;
    assert_eq!(cfg.int("EqBassDb", 0), -4);
    assert_eq!(cfg.int("EqTrebleDb", 0), 2);
    assert_eq!(cfg.int("BackgroundVolume", 0), 50);
    assert_eq!(cfg.int("FastForwardVolume", 0), 25);
    assert!(cfg.flag("DynamicRateControl", false));
    assert!(cfg.flag("AudioCrossfeed", false) && cfg.flag("AudioReverb", false));
    let live = cfg.live();
    assert!(live.reduce_dmc_popping && !live.clean_n163 && !live.silence_triangle_high_freq);
    assert_eq!(live.expansion_percent, 133);
    restored.apply_value(ids::AUDIO_PROFILE, DialogValue::Index(0));
    restored.cancel();
    assert_eq!(restored.model.index_at(ids::AUDIO_PROFILE, 0), 3);
}

/// Run a self-contained two-voice N163 program through the host audio API.
/// Each voice holds a constant but different DAC level. Only serial polling
/// should leave a signal after the DC blocker settles.
#[test]
fn live_n163_mode_and_expansion_gain_reach_the_host_mixer() {
    let mut image = build(Spec {
        mapper: 19,
        prg_banks16k: 2,
        ..Spec::default()
    });
    let mut code = Vec::new();
    for (index, value) in [(0, 0xff), (0x77, 5), (0x7f, 0x1f)] {
        code.extend([0xa9, index, 0x8d, 0x00, 0xf8, 0xa9, value, 0x8d, 0x00, 0x48]);
    }
    code.extend([0x4c, code.len() as u8, 0x80]);
    image[16..16 + code.len()].copy_from_slice(&code);
    image[16 + 0x7ffc..16 + 0x7ffe].copy_from_slice(&0x8000u16.to_le_bytes());

    for stereo in [false, true] {
        let mut host = yukines_bridge::HostSession::new();
        host.load_bytes(&image, "two-voices.nes").unwrap();
        let mut peak = |clean, percent| {
            let mut cfg = host.live_config().clone();
            cfg.clean_n163 = clean;
            cfg.expansion_percent = percent;
            cfg.stereo = stereo;
            host.set_live_config(cfg).unwrap();
            let mut pcm = [0; 2048];
            let mut len = 0;
            for _ in 0..4 {
                host.step_frame().unwrap();
                len = host.read_audio_i16(&mut pcm).unwrap();
            }
            pcm[..len].iter().map(|v| v.unsigned_abs()).max().unwrap()
        };
        assert!(peak(true, 100) <= 1);
        let full = peak(false, 100);
        let half = peak(false, 50);
        assert!(full > 100);
        assert!((i32::from(full) - 2 * i32::from(half)).abs() < 12);
        assert!(peak(true, 100) <= 1);
    }
}
