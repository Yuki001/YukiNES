//! Expansion-audio synthesis tests (P4/T10): VRC6, N163, Sunsoft 5B, MMC5 and
//! the VRC6 end-to-end path through the APU mixer.

use yukines_core::audio::calibration::APU_PULSE_FULL_SCALE;
use yukines_core::audio::mmc5::Mmc5Audio;
use yukines_core::audio::n163::N163Audio;
use yukines_core::audio::sunsoft5b::Sunsoft5bAudio;
use yukines_core::audio::vrc6::Vrc6Audio;
use yukines_core::Emulator;
use yukines_tests::TempDirGuard;

// ---------------- VRC6 ----------------

#[test]
fn vrc6_pulse_mode_bit_gives_constant_output() {
    let mut a = Vrc6Audio::new();
    a.write_pulse(0, 0, 0x8F); // mode=1 (constant), volume 15
    a.write_pulse(0, 1, 0x40); // period low
    a.write_pulse(0, 2, 0x80); // enable, period high = 0
    for _ in 0..200 {
        a.clock();
    }
    assert!(a.output() > 0.05, "expected audible output, got {}", a.output());
    assert!(
        (a.output() - APU_PULSE_FULL_SCALE).abs() < 0.00001,
        "output {} not within 1e-5 of {}",
        a.output(),
        APU_PULSE_FULL_SCALE
    );
}

#[test]
fn vrc6_disabled_channel_is_silent() {
    let mut a = Vrc6Audio::new();
    a.write_pulse(0, 0, 0x0F);
    a.write_pulse(0, 2, 0x00); // not enabled
    for _ in 0..200 {
        a.clock();
    }
    assert_eq!(0.0, a.output());
}

#[test]
fn vrc6_saw_ramps_up() {
    let mut a = Vrc6Audio::new();
    a.write_saw(0, 0x3F); // max rate
    a.write_saw(1, 0x10); // period low
    a.write_saw(2, 0x80); // enable
    let mut peak = 0.0f32;
    for _ in 0..500 {
        a.clock();
        peak = peak.max(a.output());
    }
    assert!(peak > 0.05, "saw never produced output (peak {peak})");
}

#[test]
fn vrc6_state_round_trips() {
    let mut a = Vrc6Audio::new();
    a.write_pulse(1, 0, 0x55);
    a.write_pulse(1, 1, 0xAA);
    a.write_pulse(1, 2, 0x83);
    a.write_saw(0, 0x21);
    for _ in 0..100 {
        a.clock();
    }

    let mut w = yukines_core::savestate::StateWriter::new();
    a.save_state(&mut w);
    let bytes = w.into_bytes();
    let mut r = yukines_core::savestate::StateReader::new(&bytes);
    let mut b = Vrc6Audio::new();
    b.load_state(&mut r).expect("VRC6 state loads");

    // both units must evolve identically from here on
    for i in 0..50 {
        a.clock();
        b.clock();
        assert_eq!(a.output(), b.output(), "diverged at clock {i}");
    }
}

#[test]
fn vrc6_pulse_disable_resets_duty_step() {
    let mut a = Vrc6Audio::new();
    // duty 0, only step 0 produces volume in non-constant mode
    a.write_pulse(0, 0, 0x0F);
    a.write_pulse(0, 1, 0x00); // period 0: step advances every cycle
    a.write_pulse(0, 2, 0x80); // enable
    for _ in 0..10 {
        a.clock();
    }
    assert_eq!(0.0, a.output(), "step 0 should have been left behind");
    a.write_pulse(0, 2, 0x00); // disable: step reset to 0
    a.write_pulse(0, 2, 0x80); // re-enable
    // before any clock, the duty step is back at 0 -> volume immediately
    assert!(a.output() > 0.0, "enable-clear must reset the duty step");
}

#[test]
fn vrc6_saw_disable_resets_accumulator_and_step() {
    let mut a = Vrc6Audio::new();
    a.write_saw(0, 0x3F);
    a.write_saw(1, 0x01);
    a.write_saw(2, 0x80); // enable
    for _ in 0..100 {
        a.clock();
    }
    a.write_saw(2, 0x00); // disable: accumulator and step forced to zero
    a.write_saw(2, 0x80); // re-enable
    assert_eq!(0.0, a.output()); // accumulator was cleared
}

#[test]
fn vrc6_halt_freezes_phase() {
    let mut a = Vrc6Audio::new();
    a.write_pulse(0, 0, 0x0F); // duty 0, volume 15
    a.write_pulse(0, 1, 0x10);
    a.write_pulse(0, 2, 0x80);
    a.clock();
    a.clock(); // move off step 0 (period 0x11 ticks the divider)
    let at_halt = a.output();
    a.write_control(0x01); // $9003 bit 0: halt
    for _ in 0..500 {
        a.clock();
    }
    assert_eq!(at_halt, a.output());
    a.write_control(0x00); // un-halt: clocks resume
    let mut unchanged = 0;
    for _ in 0..500 {
        a.clock();
        if a.output() == at_halt {
            unchanged += 1;
        }
    }
    assert!(unchanged < 500, "halt clear did not resume the pulse timer");
}

#[test]
fn vrc6_frequency_shift_multiplies_output_frequency() {
    // measure the high stretch of a 50% pulse at period 0x1FF: normal mode
    // holds for 6*(0x1FF+1) cycles; 16x mode divides the 12-bit period by 16.
    fn measure_high(ctrl: u8) -> i32 {
        let mut a = Vrc6Audio::new();
        if ctrl != 0 {
            a.write_control(ctrl);
        }
        a.write_pulse(0, 0, 0x5F); // duty 5 (steps 0-5 high), volume 15
        a.write_pulse(0, 1, 0xFF);
        a.write_pulse(0, 2, 0x81); // period 0x1FF, enable
        // skip the initial high stretch (step 0 is shortened by the power-on
        // timer value) and measure the next one instead
        let mut i = 0;
        while i < 20000 && a.output() != 0.0 {
            a.clock();
            i += 1;
        }
        while i < 20000 && a.output() == 0.0 {
            a.clock();
            i += 1;
        }
        let mut high = 0;
        while i < 20000 {
            a.clock();
            if a.output() == 0.0 {
                break;
            }
            high += 1;
            i += 1;
        }
        high
    }
    let normal = measure_high(0);
    let fast = measure_high(0x02);
    assert!((3000..=3150).contains(&normal), "normal high stretch {normal}");
    assert!((180..=210).contains(&fast), "16x high stretch {fast}");
}

// ---------------- N163 ----------------

#[test]
fn n163_produces_wavetable_sound() {
    let mut iram = vec![0u8; 128];
    // ramp waveform in the first 8 bytes (16 4-bit samples)
    for (i, byte) in iram.iter_mut().take(8).enumerate() {
        *byte = ((i * 2) as u8) | (((i * 2 + 1) as u8) << 4);
    }
    // channel 7 (offset 0x78): 16-sample wave at address 0, volume 15
    iram[0x78] = 0x10; // freq low
    iram[0x79] = 0;
    iram[0x7A] = 0x00; // freq mid
    iram[0x7B] = 0;
    iram[0x7C] = 0xF0; // length = 16
    iram[0x7E] = 0x00; // wave address
    iram[0x7F] = 0x0F; // volume 15, channels-1 = 0 (1 channel)
    let mut a = N163Audio::new(iram);
    let mut nonzero = 0;
    for _ in 0..1500 {
        a.clock();
        if a.output() != 0.0 {
            nonzero += 1;
        }
    }
    assert!(nonzero > 0, "N163 produced no output");
}

#[test]
fn n163_polls_from_channel7_downward_after15_cycles() {
    let mut iram = vec![0u8; 128];
    // all-max waveform (every nibble 15)
    iram[..4].fill(0xFF);
    // channel 7 (offset 0x78): 4-sample wave, volume 15
    iram[0x78] = 0x01;
    iram[0x7A] = 0x00;
    iram[0x7C] = 0xFC;
    iram[0x7E] = 0x00;
    iram[0x7F] = 0x0F;
    // channel 6 (offset 0x70): 4-sample wave, volume 5
    iram[0x70] = 0x01;
    iram[0x72] = 0x00;
    iram[0x74] = 0xFC;
    iram[0x76] = 0x00;
    iram[0x77] = 0x05;
    // 0x7F high nibble 1 => two channels (7 and 6)
    iram[0x7F] = 0x1F;

    let mut a = N163Audio::new(iram);
    for _ in 0..14 {
        a.clock();
    }
    assert_eq!(0.0, a.raw_output()); // first update only after 15 cycles
    a.clock(); // 15th cycle: channel 7 serviced
    // channel 7: (15-8)*15 = 105; channel 6 not serviced yet -> still 0
    assert!((a.raw_output() - -(105.0 + 0.0) / 2.0).abs() < 0.001);
    for _ in 0..15 {
        a.clock(); // 30th cycle: channel 6
    }
    assert!((a.raw_output() - -(105.0 + 35.0) / 2.0).abs() < 0.001);
}

#[test]
fn n163_sound_disable_freezes_channels() {
    let mut iram = vec![0u8; 128];
    iram[..8].fill(0xFF);
    iram[0x78] = 0x40;
    iram[0x7C] = 0xF0;
    iram[0x7E] = 0x00;
    iram[0x7F] = 0x0F;
    let mut a = N163Audio::new(iram);
    for _ in 0..200 {
        a.clock();
    }
    a.set_sound_disabled(true);
    let held = a.raw_output();
    let (ph0, ph1, ph2) = (a.iram[0x79], a.iram[0x7B], a.iram[0x7D]);
    for _ in 0..2000 {
        a.clock();
    }
    assert_eq!(held, a.raw_output());
    assert_eq!((ph0, ph1, ph2), (a.iram[0x79], a.iram[0x7B], a.iram[0x7D]));
}

#[test]
fn n163_default_board_is_six_times_apu_pulse() {
    let mut iram = vec![0u8; 128];
    iram[..4].fill(0xFF);
    iram[4..8].fill(0x00);
    let pitch: i32 = 3867;
    iram[0x78] = (pitch & 0xFF) as u8;
    iram[0x7A] = (pitch >> 8) as u8;
    iram[0x7C] = ((pitch >> 16) as u8) | 0xF0;
    iram[0x7E] = 0;
    iram[0x7F] = 0x0F;

    let mut a = N163Audio::new(iram);
    let mut min = f32::MAX;
    let mut max = f32::MIN;
    for _ in 0..150_000 {
        a.clock();
        min = min.min(a.output());
        max = max.max(a.output());
    }
    let ratio = (max - min) / APU_PULSE_FULL_SCALE;
    assert!((5.99..=6.01).contains(&ratio), "N163 ratio {ratio}");
}

// ---------------- Sunsoft 5B ----------------

#[test]
fn sunsoft5_b_tone_period_is_sixteen_cpu_cycles_per_unit() {
    let mut a = Sunsoft5bAudio::new();
    a.write_register(7, 0x38); // tones enabled, all noise disabled
    a.write_register(8, 0x0F); // ch A volume 15
    a.write_register(0, 0x01); // TP = 1 -> toggle every 16 CPU cycles
    a.write_register(1, 0x00);
    // skip the power-on low half (edge starts low), then measure the high
    // stretch between two toggles
    let mut i = 0;
    while i < 200 && a.output() == 0.0 {
        a.clock();
        i += 1;
    }
    assert!(i < 200, "channel never toggled");
    let mut high = 0;
    while i < 200 {
        a.clock();
        if a.output() == 0.0 {
            break;
        }
        high += 1;
        i += 1;
    }
    assert!((12..=20).contains(&high), "high stretch {high}");
}

#[test]
fn sunsoft5_b_tone_disable_leaves_gate_open() {
    let mut a = Sunsoft5bAudio::new();
    a.write_register(8, 0x0F);
    // tone A disabled AND noise A disabled -> constant full output on the
    // YM2149 (a mixer bit forces the gate open, it does not mute)
    a.write_register(7, 0x09);
    for _ in 0..200 {
        a.clock();
    }
    assert!(a.output() < 0.0, "expected constant output, got {}", a.output());
    // real muting happens through the volume register
    a.write_register(8, 0x00);
    assert_eq!(0.0, a.output());
}

#[test]
fn sunsoft5_b_noise_gate_modulates_channel() {
    let mut a = Sunsoft5bAudio::new();
    a.write_register(6, 0x01); // noise period 1
    a.write_register(7, 0x01); // tone A disabled, noise A enabled
    a.write_register(8, 0x0F);
    let (mut high, mut low) = (false, false);
    for _ in 0..5000 {
        a.clock();
        if a.output() != 0.0 {
            high = true;
        } else {
            low = true;
        }
    }
    assert!(high && low, "noise gate did not modulate the channel");
}

#[test]
fn sunsoft5_b_envelope_ramps_and_holds() {
    let mut a = Sunsoft5bAudio::new();
    a.write_register(7, 0x38); // tone on, noise off
    a.write_register(8, 0x10); // envelope mode
    a.write_register(11, 0x01); // EP = 1 -> one step per tick (16 CPU cycles)
    a.write_register(13, 0x0D); // continue | attack | hold: ramp up, then hold
    let (mut first, mut last) = (0.0f32, 0.0f32);
    for i in 0..2000 {
        a.clock();
        if i == 16 {
            first = a.output();
        }
        last = a.output();
    }
    assert!(first > -0.1, "envelope should start low, got {first}");
    let expected = -235.0 * yukines_core::audio::calibration::SUNSOFT5B_STEP;
    assert!(
        (last - expected).abs() < 1e-6,
        "envelope should hold at the top step, got {last} (expected {expected})"
    );
}

#[test]
fn sunsoft5_b_square_oscillates() {
    let mut a = Sunsoft5bAudio::new();
    a.write_register(7, 0x38); // tones enabled, all noise disabled
    a.write_register(0, 0x20); // ch A period low
    a.write_register(1, 0x00); // period high
    a.write_register(8, 0x0F); // ch A volume 15
    let (mut saw_high, mut saw_low) = (false, false);
    for _ in 0..2000 {
        a.clock();
        if a.output().abs() > 0.01 {
            saw_high = true;
        } else {
            saw_low = true;
        }
    }
    assert!(saw_high && saw_low, "5B square did not oscillate");
}

#[test]
fn sunsoft5_b_volume_zero_is_silent() {
    let mut a = Sunsoft5bAudio::new();
    a.write_register(0, 0x20);
    a.write_register(1, 0x00);
    a.write_register(8, 0x00); // volume 0 mutes the channel
    for _ in 0..500 {
        a.clock();
    }
    assert_eq!(0.0, a.output());
}

#[test]
fn sunsoft5_b_volume12_matches_hardware_survey() {
    let mut a = Sunsoft5bAudio::new();
    a.write_register(7, 0x38); // tones enabled, noise off for a clean peak
    a.write_register(0, 1);
    a.write_register(8, 12);
    let mut peak = 0.0f32;
    for _ in 0..100 {
        a.clock();
        peak = peak.max(a.output().abs());
    }
    let ratio = peak / APU_PULSE_FULL_SCALE;
    let expected = 10f32.powf(-1.3 / 20.0);
    assert!(
        (ratio - expected).abs() <= 0.001,
        "ratio {ratio} not within 0.001 of {expected}"
    );
}

// ---------------- MMC5 ----------------

#[test]
fn mmc5_period_below8_not_silenced() {
    let mut a = Mmc5Audio::new();
    a.write_register(0x15, 0x01); // enable pulse 1
    a.write_register(0x00, 0xDF); // 50% duty, constant volume 15
    a.write_register(0x02, 0x04); // period 4: ultrasonic but NOT silent
    a.write_register(0x03, 0x00); // length load
    let mut heard = false;
    for _ in 0..1000 {
        a.clock(yukines_core::Machine::Ntsc);
        if a.output().abs() > 0.01 {
            heard = true;
            break;
        }
    }
    assert!(heard, "MMC5 pulse with period < 8 must not be silent");
}

#[test]
fn mmc5_length_counter_runs_at240_hz() {
    let mut a = Mmc5Audio::new();
    a.write_register(0x15, 0x01);
    a.write_register(0x00, 0x9F); // 50% duty, constant volume 15, halt OFF
    a.write_register(0x02, 0x20); // period 0x20: slow enough to be audible
    a.write_register(0x03, 0x00); // length index 0 -> 10 ticks
    // 10 ticks at 240 Hz (NTSC 7457.4 cycles/tick) ~= 74574 cycles
    let mut heard_late = false;
    for _ in 0..70_000 {
        a.clock(yukines_core::Machine::Ntsc);
        if a.output().abs() > 0.01 {
            heard_late = true;
        }
    }
    assert!(heard_late, "length counter expired far too early");
    for _ in 0..10_000 {
        a.clock(yukines_core::Machine::Ntsc); // 80k cycles: past expiry
    }
    let mut heard_after = false;
    for _ in 0..10_000 {
        a.clock(yukines_core::Machine::Ntsc);
        if a.output().abs() > 0.01 {
            heard_after = true;
        }
    }
    assert!(
        !heard_after,
        "length counter must expire at 240 Hz (~74574 cycles), not 120 Hz"
    );
}

#[test]
fn mmc5_pcm_zero_write_is_ignored() {
    let mut a = Mmc5Audio::new();
    a.write_register(0x10, 0x00); // direct-write mode
    a.write_register(0x11, 0x40); // DAC = 0x40
    let level = a.output();
    assert_ne!(0.0, level);
    a.write_register(0x11, 0x00); // zero writes are ignored by hardware
    assert_eq!(level, a.output());
}

#[test]
fn mmc5_read_mode_keeps_dac_and_pcm_read_updates_it() {
    let mut a = Mmc5Audio::new();
    a.write_register(0x10, 0x00);
    a.write_register(0x11, 0x80);
    let level = a.output();
    assert_ne!(0.0, level);
    a.write_register(0x10, 0x01); // read mode: DAC is preserved, not cleared
    assert_eq!(level, a.output());
    a.handle_pcm_read(0x8000, 0x20); // a nonzero PRG fetch updates the DAC
    assert_ne!(level, a.output());
    let level2 = a.output();
    a.handle_pcm_read(0x8000, 0x00); // zero data ignored
    assert_eq!(level2, a.output());
    a.handle_pcm_read(0xC000, 0x10); // outside $8000-$BFFF: ignored
    assert_eq!(level2, a.output());
    a.write_register(0x11, 0x7F); // $5011 writes do nothing in read mode
    assert_eq!(level2, a.output());
}

#[test]
fn mmc5_status5015_reports_length_counters() {
    let mut a = Mmc5Audio::new();
    assert_eq!(0, a.read_register(0x15));
    a.write_register(0x15, 0x01);
    a.write_register(0x03, 0x08); // length index 1 -> 254 ticks
    assert_eq!(1, a.read_register(0x15));
    a.write_register(0x15, 0x00); // disabling clears the length counter
    assert_eq!(0, a.read_register(0x15));
}

#[test]
fn mmc5_pulse_plays_with_length_and_volume() {
    let mut a = Mmc5Audio::new();
    a.write_register(0x15, 0x01); // enable pulse 1
    a.write_register(0x00, 0x98); // duty 10, constant volume 8
    a.write_register(0x02, 0x40); // period low
    a.write_register(0x03, 0x08); // period high + length load
    let mut heard = false;
    for _ in 0..4000 {
        a.clock(yukines_core::Machine::Ntsc);
        if a.output().abs() > 0.01 {
            heard = true;
            break;
        }
    }
    assert!(heard, "MMC5 pulse stayed silent");
}

#[test]
fn mmc5_pcm_outputs_dc_level() {
    let mut a = Mmc5Audio::new();
    a.write_register(0x10, 0x00); // direct-write mode
    a.write_register(0x11, 0xFF); // amp max
    assert!(a.output().abs() > 0.0);
    a.write_register(0x10, 0x01); // read mode: the DAC value is preserved
    assert!(a.output().abs() > 0.0);
}

#[test]
fn mmc5_full_pulse_matches_apu_pulse() {
    let mut a = Mmc5Audio::new();
    a.write_register(0x15, 0x01);
    a.write_register(0x00, 0xDF); // 50% duty, constant volume 15
    a.write_register(0x02, 0x20);
    a.write_register(0x03, 0x08);
    let mut peak = 0.0f32;
    for _ in 0..2000 {
        a.clock(yukines_core::Machine::Ntsc);
        peak = peak.max(a.output().abs());
    }
    assert!(
        (peak - APU_PULSE_FULL_SCALE).abs() < 0.00001,
        "peak {peak} not within 1e-5 of {APU_PULSE_FULL_SCALE}"
    );
}

// ---------------- end-to-end through the APU mix ----------------

/// Minimal mapper-24 (VRC6) ROM that enables a 50% VRC6 pulse, then loops.
#[test]
fn vrc6_audio_reaches_apu_samples() {
    let mut prg = vec![0u8; 16384];
    // program at $8000: LDA #$7F; STA $9000; LDA #$40; STA $9001;
    // LDA #$80; STA $9002; loop: JMP loop
    let code: [u8; 17] = [
        0xA9, 0x7F, 0x8D, 0x00, 0x90, 0xA9, 0x40, 0x8D, 0x01, 0x90, 0xA9, 0x80, 0x8D, 0x02, 0x90,
        0x4C, 0x0F,
    ];
    prg[..code.len()].copy_from_slice(&code);
    // vectors at end of last 8KB bank ($E000-$FFFF = prg[0x2000..])
    let n = prg.len();
    prg[n - 6] = 0x00;
    prg[n - 5] = 0x80; // NMI -> $8000 (fine, idempotent)
    prg[n - 4] = 0x00;
    prg[n - 3] = 0x80; // RESET -> $8000
    prg[n - 2] = 0x00;
    prg[n - 1] = 0x80; // IRQ -> $8000

    let mut image = Vec::new();
    // iNES header: 1x16KB PRG, 0 CHR (RAM), mapper 24 (0x18)
    image.extend_from_slice(b"NES\x1a");
    image.push(1);
    image.push(0);
    image.push(0x80); // flags6: mapper low nibble = 8
    image.push(0x10); // flags7: mapper high nibble = 1 -> mapper 0x18 = 24
    image.extend_from_slice(&[0u8; 8]);
    image.extend_from_slice(&prg);

    let dir = TempDirGuard::new("vrc6audio");
    let path = dir.join("vrc6audio.nes");
    std::fs::write(&path, image).unwrap();

    let mut emu = Emulator::new();
    emu.load_rom(&path.to_string_lossy()).unwrap();
    for _ in 0..5 {
        emu.step_frame();
    }

    let mut buf = vec![0i16; 4096];
    let n = emu.bus_mut().apu.read_samples(&mut buf);
    assert!(n > 0, "no APU samples at all");
    let nonzero = buf[..n].iter().filter(|s| **s != 0).count();
    assert!(
        nonzero > n / 4,
        "expansion audio not in mix: {nonzero}/{n} non-zero samples"
    );

    emu.bus_mut().apu.channel_enabled[yukines_core::audio::AudioChannel::Vrc6.index()] = false;
    emu.bus_mut().apu.enable_pulse1 = false;
    emu.bus_mut().apu.enable_pulse2 = false;
    emu.bus_mut().apu.enable_triangle = false;
    emu.bus_mut().apu.enable_noise = false;
    emu.bus_mut().apu.enable_dmc = false;
    if emu.bus().apu.available() > 0 {
        let avail = emu.bus().apu.available();
        let len = buf.len().min(avail);
        emu.bus_mut().apu.read_samples(&mut buf[..len]);
    }
    emu.step_frame();
    {
        let avail = emu.bus().apu.available();
        let len = buf.len().min(avail);
        emu.bus_mut().apu.read_samples(&mut buf[..len]);
    }
    emu.step_frame();
    let n = emu.bus_mut().apu.read_samples(&mut buf);
    for sample in &buf[..n] {
        assert!((-1..=1).contains(sample), "sample {sample} out of range");
    }
}

// ---------------- OPLL (VRC7) ----------------

#[test]
fn opll_key_on_produces_sound() {
    use yukines_core::audio::opll::Opll;
    let mut chip = Opll::new(3579545, 49716, yukines_core::audio::opll::TONE_VRC7);
    // channel 0: patch 1 (VRC7 preset), fnum, block, key on, max volume
    chip.write_reg(0x30, 0x10); // patch 1, volume 0 (loudest)
    chip.write_reg(0x10, 0x80); // fnum low
    chip.write_reg(0x20, 0x15); // key on, block 2, fnum bit8
    let mut heard = false;
    for _ in 0..20000 {
        if chip.calc() != 0 {
            heard = true;
            break;
        }
    }
    assert!(heard, "OPLL produced silence after key-on");
}

#[test]
fn opll_no_key_on_stays_silent() {
    use yukines_core::audio::opll::Opll;
    let mut chip = Opll::new(3579545, 49716, yukines_core::audio::opll::TONE_VRC7);
    chip.write_reg(0x30, 0x10);
    chip.write_reg(0x10, 0x80);
    chip.write_reg(0x20, 0x05); // key OFF
    let mut heard = false;
    for _ in 0..5000 {
        if chip.calc() != 0 {
            heard = true;
        }
    }
    assert!(!heard, "OPLL produced sound without key-on");
}

#[test]
fn opll_state_round_trips() {
    use yukines_core::audio::opll::Opll;
    let mut a = Opll::new(3579545, 49716, yukines_core::audio::opll::TONE_VRC7);
    a.write_reg(0x30, 0x10);
    a.write_reg(0x10, 0x80);
    a.write_reg(0x20, 0x15);
    for _ in 0..2000 {
        a.calc();
    }

    let mut w = yukines_core::savestate::StateWriter::new();
    a.save_state(&mut w);
    let bytes = w.into_bytes();
    let mut r = yukines_core::savestate::StateReader::new(&bytes);
    let mut b = Opll::new(3579545, 49716, yukines_core::audio::opll::TONE_VRC7);
    b.load_state(&mut r).expect("OPLL state loads");

    for i in 0..200 {
        assert_eq!(a.calc(), b.calc(), "diverged at sample {i}");
    }
}

#[test]
fn vrc7_survey_patch_is_eleven_db_above_apu_pulse() {
    use yukines_core::audio::opll::Opll;
    let mut chip = Opll::new(3579545, 49716, yukines_core::audio::opll::TONE_VRC7);
    let writes: [(u32, u8); 11] = [
        (0x00, 0x22),
        (0x01, 0x21),
        (0x02, 0x20),
        (0x03, 0x00),
        (0x04, 0xF0),
        (0x05, 0xF0),
        (0x06, 0x0F),
        (0x07, 0x0F),
        (0x30, 0x00),
        (0x10, (290 & 0xFF) as u8),
        (0x20, ((290 >> 8) as u8) | (4 << 1) | (1 << 4)),
    ];
    for (reg, value) in writes {
        chip.write_reg(reg, value);
    }
    for _ in 0..50_000 {
        chip.calc();
    }

    const COUNT: usize = 100_000;
    let mut sum = 0.0f64;
    let mut sum_squares = 0.0f64;
    for _ in 0..COUNT {
        let sample = f64::from(chip.calc()) * f64::from(yukines_core::audio::calibration::VRC7_STEP);
        sum += sample;
        sum_squares += sample * sample;
    }
    let count = COUNT as f64;
    let mean = sum / count;
    let rms = (sum_squares / count - mean * mean).sqrt();
    let apu_pulse_rms = f64::from(APU_PULSE_FULL_SCALE) / 2.0;
    let db = 20.0 * (rms / apu_pulse_rms).log10();
    assert!((10.98..=11.02).contains(&db), "VRC7 survey patch {db} dB");
}
