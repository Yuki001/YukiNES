//! Expansion-audio synthesis tests (P4/T10): VRC6, N163, Sunsoft 5B, MMC5 and
//! the VRC6 end-to-end path through the APU mixer.

use yukines_core::audio::calibration::APU_PULSE_FULL_SCALE;
use yukines_core::audio::mmc5::Mmc5Audio;
use yukines_core::audio::n163::N163Audio;
use yukines_core::audio::sunsoft5b::Sunsoft5bAudio;
use yukines_core::audio::vrc6::Vrc6Audio;
use yukines_core::Emulator;
use yukines_core::savestate::{StateReader, StateWriter};
use yukines_tests::synthetic_rom::{build, Spec};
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
    let expected = -255.0 * yukines_core::audio::calibration::SUNSOFT5B_STEP;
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
fn opll_rejects_corrupt_clock_steps_and_table_indices() {
    use yukines_core::audio::opll::{Opll, TONE_VRC7};

    let chip = || Opll::new(3_579_545, 49_716, TONE_VRC7);
    let mut w = StateWriter::new();
    chip().save_state(&mut w);
    chip()
        .load_state(&mut StateReader::new(w.as_bytes()))
        .unwrap();
    let reject = |offset: usize, bad: &[u8]| {
        let mut bytes = w.as_bytes().to_vec();
        bytes[offset..offset + bad.len()].copy_from_slice(bad);
        let mut restored = chip();
        let result = restored.load_state(&mut StateReader::new(&bytes));
        assert!(
            matches!(result, Err(yukines_core::EmuError::CorruptState(_))),
            "invalid OPLL field at byte {offset}"
        );
        let mut after = StateWriter::new();
        restored.save_state(&mut after);
        assert_eq!(after.as_bytes(), w.as_bytes(), "partial load at {offset}");
    };
    reject(1, &0.0f64.to_le_bytes()); // input step
    reject(9, &f64::INFINITY.to_le_bytes()); // output step
    reject(17, &(-1.0f64).to_le_bytes()); // output time
    reject(113, &19i32.to_le_bytes()); // channel 0 patch
    reject(174, &4096i32.to_le_bytes()); // slot 0 block and frequency number
    reject(1439, &16u32.to_le_bytes()); // patch 0 multiplier
}

#[test]
fn fds_rejects_corrupt_wavetable_and_modulation_state() {
    use yukines_core::audio::fds::FdsAudio;

    let mut w = StateWriter::new();
    FdsAudio::new().save_state(&mut w);
    FdsAudio::new()
        .load_state(&mut StateReader::new(w.as_bytes()))
        .unwrap();
    let reject = |offset: usize, bad: &[u8]| {
        let mut bytes = w.as_bytes().to_vec();
        bytes[offset..offset + bad.len()].copy_from_slice(bad);
        let mut chip = FdsAudio::new();
        let result = chip.load_state(&mut StateReader::new(&bytes));
        assert!(
            matches!(result, Err(yukines_core::EmuError::CorruptState(_))),
            "invalid FDS field at byte {offset}"
        );
        let mut after = StateWriter::new();
        chip.save_state(&mut after);
        assert_eq!(after.as_bytes(), w.as_bytes(), "partial load at {offset}");
    };
    reject(0, &[64]); // first wave sample
    reject(64, &[8]); // first modulation step
    reject(128, &64i32.to_le_bytes()); // volume gain
    reject(166, &i32::MIN.to_le_bytes()); // depth envelope timer
    reject(176, &4i32.to_le_bytes()); // master volume index
    reject(180, &64i32.to_le_bytes()); // wave position
    reject(188, &(-1i32).to_le_bytes()); // modulation position
    reject(200, &4096i32.to_le_bytes()); // modulation frequency
    reject(204, &f32::NAN.to_le_bytes()); // output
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

fn audio_board(mapper: u16) -> Emulator {
    let image = build(Spec {
        mapper,
        prg_banks16k: 4,
        ..Spec::default()
    });
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&image, "audio.nes").unwrap();
    emu
}

fn level(emu: &Emulator) -> f32 {
    emu.cart().mapper.expansion_audio_level(&emu.cart().data)
}

#[test]
fn mmc5_pcm_trip_is_masked_but_remembers_the_last_sample() {
    for revision in [false, true] {
        let mut chip = Mmc5Audio::with_revision_a(revision);
        let id = u8::from(revision);
        chip.write_register(0x11, 0);
        assert_eq!(chip.peek_register(0x10), id);
        assert!(!chip.irq_line());
        chip.write_register(0x10, 0x81);
        assert!(chip.irq_line());
        chip.write_register(0x11, 1); // ignored in read mode
        assert_eq!(chip.peek_register(0x10), id | 0x80);
        chip.handle_pcm_read(0xbfff, 7);
        assert!(!chip.irq_line());
        let dac = chip.output();
        chip.handle_pcm_read(0xc000, 0);
        chip.handle_pcm_read(0x7fff, 0);
        assert!(!chip.irq_line());
        chip.handle_pcm_read(0x8000, 0);
        assert_eq!(chip.output(), dac);
        chip.write_register(0x10, 0);
        let mut w = StateWriter::new();
        chip.save_state(&mut w);
        let mut restored = Mmc5Audio::with_revision_a(revision);
        restored
            .load_state(&mut StateReader::new(w.as_bytes()))
            .unwrap();
        restored.write_register(0x10, 0x80);
        assert_eq!(restored.read_register(0x10), id | 0x80);
        assert_eq!(restored.output(), dac);
        // A pre-IRQ state stored only the enable bit in this byte.
        let mut legacy = w.into_bytes();
        let flags = legacy.len() - 11;
        assert_eq!(legacy[flags], 2);
        legacy[flags] = 1;
        restored.load_state(&mut StateReader::new(&legacy)).unwrap();
        assert_eq!(restored.read_register(0x10), id);
        assert_eq!(restored.output(), dac);
        assert_eq!(chip.read_register(0x10), id); // masked read still acknowledges
        chip.write_register(0x10, 0x80);
        assert!(!chip.irq_line());
        chip.write_register(0x11, 0);
        chip.write_register(0x11, 1);
        assert!(!chip.irq_line());
    }
}

#[test]
fn mmc5_cpu_vectors_on_read_and_write_terminators() {
    for read_mode in [false, true] {
        let mut rom = build(Spec {
            mapper: 5,
            prg_banks16k: 4,
            ..Spec::default()
        });
        let bank = &mut rom[16 + 7 * 8192..][..8192];
        // Run outside the read window. $8100 and $8101 mirror this last bank.
        bank[0x100] = 0x55;
        let mut code = vec![0x78, 0xa9, 0x80 | u8::from(read_mode), 0x8d, 0x10, 0x50];
        if read_mode {
            code.extend([0xad, 0x00, 0x81, 0x58, 0xad, 0x01, 0x81]);
        } else {
            code.extend([
                0xa9, 0x55, 0x8d, 0x11, 0x50, 0x58, 0xa9, 0, 0x8d, 0x11, 0x50,
            ]);
        }
        let idle = code.len() as u8;
        code.extend([0x4c, idle, 0xe0]);
        bank[..code.len()].copy_from_slice(&code);
        // IRQ: LDA $5010 / STA $00 / INC $01 / RTI
        bank[0x80..0x88].copy_from_slice(&[0xad, 0x10, 0x50, 0x85, 0, 0xe6, 1, 0x40]);
        bank[0x1ffc..].copy_from_slice(&[0, 0xe0, 0x80, 0xe0]);
        let mut emu = Emulator::new();
        emu.load_rom_from_bytes(&rom, "pcm.nes").unwrap();
        emu.bus_mut().ram[..2].fill(0);
        for _ in 0..40 {
            emu.step_cpu();
            if emu.cpu().pc == 0xe080 {
                assert_eq!(emu.bus().peek_cpu(0x5010, 0), 0x81);
                assert!(emu.cart().irq_line());
            }
        }
        assert_eq!(&emu.bus().ram[..2], &[0x81, 1]);
        assert!(!emu.cart().irq_line());
        assert_eq!(
            level(&emu),
            -85.0 * yukines_core::audio::calibration::MMC5_PCM_STEP
        );
    }
}

#[test]
fn mmc5_scanline_and_pcm_acknowledge_independently_across_states() {
    let mut emu = audio_board(5);
    for (addr, val) in [(0x5203, 1), (0x5204, 0x80), (0x5010, 0x81)] {
        emu.bus_mut().cpu_write(addr, val, 0);
    }
    assert_eq!(emu.bus_mut().cpu_read(0x8000, 0), 7);
    assert!(!emu.cart().irq_line());
    let dac = level(&emu);
    assert_eq!(emu.bus().peek_cpu(0x8001, 0), 0);
    assert!(!emu.cart().irq_line());
    emu.bus_mut().cpu_read(0x8001, 0);
    assert!(emu.cart().irq_line());
    for scanline in [0, 1] {
        emu.cart_mut().ppu_clock(
            0x2000,
            &yukines_core::mappers::PpuBusCtx {
                dot: 1,
                scanline,
                render_enabled: true,
                ..Default::default()
            },
        );
    }
    let saved = emu.save_state().unwrap();
    for (first, second) in [(0x5204, 0x5010), (0x5010, 0x5204)] {
        let mut copy = audio_board(5);
        copy.load_state(&saved).unwrap();
        assert_eq!(copy.bus().peek(0x5010), 0x81);
        assert_eq!(copy.bus().peek_cpu(0x5010, 0), 0x81);
        assert_eq!(copy.bus().peek_cpu(0x5204, 0), 0xc0);
        assert_eq!(copy.bus().peek_cpu(0x8000, 0), 7);
        assert_eq!(level(&copy), dac);
        assert_eq!(copy.save_state().unwrap(), saved);
        for addr in [first, second] {
            assert!(copy.cart().irq_line());
            assert_ne!(copy.bus_mut().cpu_read(addr, 0) & 0x80, 0);
            assert_eq!(copy.bus().peek(addr) & 0x80, 0);
        }
        assert!(!copy.cart().irq_line());
    }
    emu.reset();
    emu.bus_mut().cpu_write(0x5010, 0x80, 0);
    assert!(!emu.cart().irq_line());
}

#[test]
fn nsf2_cpu_pcm_fetch_and_timer_share_irq_but_not_status() {
    let mut nsf = vec![0u8; 128 + 0x6000];
    nsf[..14].copy_from_slice(b"NESM\x1a\x02\x01\x01\0\x80\0\xc0\x20\xc0");
    nsf[123] = 8;
    nsf[124] = 0x10;
    nsf[128] = 0x35;
    // INIT: enable PCM read mode, load DAC, trip PCM, start timer, RTS.
    let code = [
        0xa9, 0x81, 0x8d, 0x10, 0x50, 0xad, 0, 0x80, 0xad, 1, 0x80, 0xa9, 1, 0x8d, 0x1d, 0x40, 0x60,
    ];
    nsf[0x4080..0x4080 + code.len()].copy_from_slice(&code);
    nsf[0x40a0] = 0x60;
    let mut emu = Emulator::new();
    emu.load_nsf_from_bytes(&nsf, "pcm.nsf").unwrap();
    emu.step_frame();
    emu.bus_mut().cpu_write(0x401d, 0, 0);
    assert_eq!(
        level(&emu),
        -53.0 * yukines_core::audio::calibration::MMC5_PCM_STEP
    );
    assert_eq!(emu.bus().peek(0x5010), 0x81);
    assert_eq!(emu.bus().peek_cpu(0x8000, 0), 0x35);
    assert_eq!(emu.bus_mut().cpu_read(0x5010, 0), 0x81);
    assert!(emu.cart().irq_line());
    assert_eq!(emu.bus_mut().cpu_read(0x401d, 0), 0x80);
    assert!(!emu.cart().irq_line());
    emu.bus_mut().cpu_write(0x5010, 0x80, 0);
    emu.bus_mut().cpu_write(0x5011, 0, 0);
    assert!(emu.cart().irq_line());
    assert_eq!(emu.bus_mut().cpu_read(0x5010, 0), 0x81);
    assert!(!emu.cart().irq_line());
}

#[test]
fn sunsoft5b_shared_gain_and_release_follow_elapsed_time() {
    use yukines_core::{audio::calibration::SUNSOFT5B_STEP, Machine};
    for region in [Machine::Ntsc, Machine::Pal, Machine::Dendy] {
        let mut chip = Sunsoft5bAudio::new();
        chip.write_register(7, 0x3f);
        chip.write_register(8, 15);
        let full = 255.0 * SUNSOFT5B_STEP;
        assert_eq!(-chip.output(), full);
        let mut legacy = StateWriter::new();
        chip.save_state(&mut legacy);
        assert_eq!(&legacy.as_bytes()[legacy.len() - 4..], &[0; 4]);
        chip.write_register(9, 15);
        chip.write_register(10, 15);
        let initial = -chip.output();
        for _ in 0..32 {
            chip.clock_region(region);
        }
        let attack = -chip.output();
        for _ in 0..4096 {
            chip.clock_region(region);
        }
        let limited = -chip.output();
        assert!(initial > attack && attack > limited);
        assert!((1.45..1.55).contains(&(limited / full)));
        chip.write_register(9, 0);
        chip.write_register(10, 0);
        chip.write_register(8, 12);
        let normal = 90.0 * SUNSOFT5B_STEP;
        let lost = normal + chip.output();
        assert!(lost > 0.45 * normal);
        for _ in 0..(region.cpu_rate() * 0.030) as usize {
            chip.clock_region(region);
        }
        assert!(((normal + chip.output()) / lost - (-1.0f32).exp()).abs() < 0.002);
        let mut state = StateWriter::new();
        chip.save_state(&mut state);
        let mut copy = Sunsoft5bAudio::new();
        copy.load_state(&mut StateReader::new(state.as_bytes()))
            .unwrap();
        for _ in 0..300_000 {
            chip.clock_region(region);
            copy.clock_region(region);
            assert_eq!(chip.output(), copy.output());
        }
        assert!((normal + chip.output()).abs() < 0.001);
        copy.load_state(&mut StateReader::new(legacy.as_bytes()))
            .unwrap();
        assert_eq!(-copy.output(), full);
    }
}

#[test]
fn vrc7_asymmetric_knees_and_low_pass_response() {
    use yukines_core::audio::vrc7::filter;
    fn steady(x: i16) -> i32 {
        (0..32).fold(0, |last, _| filter(last, x))
    }
    assert_eq!(steady(2048), 2048);
    assert_eq!(steady(-2048), -2048);
    assert_eq!(steady(4096), 4096);
    assert!((-4096..-3584).contains(&steady(-4096)));
    assert!((4608..5120).contains(&steady(6144)));
    assert!(steady(12288) > steady(6144));
    assert!(steady(-12288) < steady(-6144));
    let first = filter(0, 2000);
    assert!((1050..1080).contains(&first));
    assert!(filter(first, 2000) > first);
    let mut prev = 0;
    for i in 0..128 {
        prev = filter(prev, if i & 1 == 0 { 2000 } else { -2000 });
    }
    assert!((700..750).contains(&prev.abs()));
    for _ in 0..32 {
        prev = filter(prev, 0);
    }
    assert_eq!(prev, 0);
}

fn nsfe_opll(ym2413: bool) -> Emulator {
    let mut bytes = b"NSFE".to_vec();
    for (tag, data) in [
        (b"INFO", &[0u8, 128, 0, 128, 0, 128, 0, 2, 1][..]),
        (b"VRC7", &[u8::from(ym2413)]),
        (b"DATA", &[0x60]),
        (b"NEND", &[]),
    ] {
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(tag);
        bytes.extend(data);
    }
    let mut emu = Emulator::new();
    emu.load_nsf_from_bytes(&bytes, "opll.nsfe").unwrap();
    emu
}

fn fm_write(emu: &mut Emulator, register: u8, value: u8) {
    let (index, data) = if emu.cart().data.mapper_number == 515 {
        (0x6000, 0x6001)
    } else {
        (0x9010, 0x9030)
    };
    emu.bus_mut().cpu_write(index, register, 0);
    emu.bus_mut().cpu_write(data, value, 0);
}

#[test]
fn vrc7_nsf_and_cartridge_share_filter_and_restore_held_sample() {
    use yukines_core::Machine;
    let mut board = audio_board(85);
    // Align the OPLL clocks after the cartridge CPU reset-vector cycles.
    board.cart_mut().power_on();
    let mut nsf = nsfe_opll(false);
    for chip in [&mut board, &mut nsf] {
        for (i, byte) in [1, 0x21, 0x3f, 0, 0xf0, 0xf0, 15, 15]
            .into_iter()
            .enumerate()
        {
            fm_write(chip, i as u8, byte);
        }
        // The custom patch must reach voices that never reselect instrument 0.
        for ch in 0..6 {
            fm_write(chip, 0x10 + ch, 34);
            fm_write(chip, 0x20 + ch, 0x17);
        }
    }
    let mut peak = 0.0f32;
    for region in [Machine::Ntsc, Machine::Pal, Machine::Dendy] {
        for _ in 0..33_333 {
            board.cart_mut().audio_clock(region);
            nsf.cart_mut().audio_clock(region);
            assert_eq!(level(&board), level(&nsf));
            peak = peak.max(level(&board));
        }
    }
    assert!(
        peak > 1.35,
        "six voices must reach the upper rail, got {peak}"
    );
    let state = board.save_state().unwrap();
    let mut restored = audio_board(85);
    restored.load_state(&state).unwrap();
    assert_ne!(level(&board), 0.0);
    for _ in 0..25_000 {
        assert_eq!(level(&board), level(&restored));
        board.cart_mut().audio_clock(Machine::Ntsc);
        restored.cart_mut().audio_clock(Machine::Ntsc);
    }
    assert_eq!(board.save_state().unwrap(), restored.save_state().unwrap());
    board.cart_mut().reset();
    assert_eq!(level(&board), 0.0);
    nsf.cart_mut().mapper.reset_nsf_fds_memory();
    assert_eq!(level(&nsf), 0.0);
}

#[test]
fn ym2413_mapper515_and_nsfe_are_unfiltered() {
    use yukines_core::audio::{
        calibration::VRC7_STEP,
        opll::{Opll, TONE_2413},
    };
    use yukines_core::Machine;
    let mut board = audio_board(515);
    // Align the OPLL clocks after the cartridge CPU reset-vector cycles.
    board.cart_mut().power_on();
    let mut nsf = nsfe_opll(true);
    let mut reference = Opll::new(3579545, 49716, TONE_2413);
    for (reg, value) in [(0x30, 0x10), (0x10, 0x80), (0x20, 0x19)] {
        fm_write(&mut board, reg, value);
        fm_write(&mut nsf, reg, value);
        reference.write_reg(u32::from(reg), value);
    }
    let mut heard = false;
    let mut held = 0.0;
    let mut timer = 0.0;
    for region in [Machine::Ntsc, Machine::Pal, Machine::Dendy] {
        let period = region.cpu_rate() / 49716.0;
        for _ in 0..40_000 {
            board.cart_mut().audio_clock(region);
            nsf.cart_mut().audio_clock(region);
            timer += 1.0;
            if timer >= period {
                timer -= period;
                held = f32::from(reference.calc().clamp(-4096, 4096)) * VRC7_STEP;
            }
            heard |= held != 0.0;
            assert_eq!(level(&board), held);
            assert_eq!(level(&nsf), held);
        }
    }
    assert!(heard);
}

#[test]
fn ym2413_custom_patch_zero_updates_live_voices() {
    use yukines_core::audio::opll::{Opll, TONE_2413};
    let mut opll = Opll::new(3579545, 49716, TONE_2413);
    for (reg, val) in [
        (0x00, 0x01),
        (0x01, 0x21),
        (0x02, 0x3f),
        (0x03, 0x00),
        (0x04, 0xf0),
        (0x05, 0xf0),
        (0x06, 0x0f),
        (0x07, 0x0f),
    ] {
        opll.write_reg(reg, val);
    }
    // Voice 0 starts on instrument 0 after reset without writing $30.
    opll.write_reg(0x10, 0x80);
    opll.write_reg(0x20, 0x19);
    let peak = (0..512).map(|_| opll.calc().unsigned_abs()).max().unwrap();
    assert!(
        peak > 1000,
        "YM2413 live custom patch 0 should sound on reset voice, got peak {peak}"
    );
}

fn nsf_audio(chips: u8) -> Emulator {
    let mut nsf = vec![0u8; 128 + 0x100];
    nsf[..14].copy_from_slice(b"NESM\x1a\x01\x01\x01\0\x80\0\x80\0\x80");
    nsf[123] = chips;
    nsf[128] = 0x60; // RTS
    let mut emu = Emulator::new();
    emu.load_nsf_from_bytes(&nsf, "ports.nsf").unwrap();
    emu
}

#[test]
fn nsf_n163_4800_supports_read_peek_and_auto_increment() {
    let mut emu = nsf_audio(0x10);

    // Auto-increment write across the $7F -> $00 wrap boundary.
    emu.bus_mut().cpu_write(0xF800, 0xFF, 0);
    emu.bus_mut().cpu_write(0x4800, 0xA5, 0);
    emu.bus_mut().cpu_write(0x4800, 0x5A, 0);

    // Peek at $7F must not advance the address pointer; real read must advance.
    emu.bus_mut().cpu_write(0xF800, 0xFF, 0);
    assert_eq!(emu.bus().peek(0x4800), 0xA5);
    assert_eq!(emu.bus().peek_cpu(0x4800, 0), 0xA5);
    assert_eq!(emu.bus_mut().cpu_read(0x4800, 0), 0xA5);
    assert_eq!(emu.bus().peek(0x4800), 0x5A);
    assert_eq!(emu.bus_mut().cpu_read(0x4800, 0), 0x5A);
}

#[test]
fn nsf_n163_and_5b_keep_independent_ports_across_mapper_restore() {
    use yukines_core::{audio::calibration::SUNSOFT5B_STEP, savestate::CURRENT_STATE_VERSION};

    let mut emu = nsf_audio(0x30);
    for (addr, value) in [(0xc000, 7), (0xe000, 0x3f), (0xc000, 8), (0xe000, 12)] {
        emu.bus_mut().cpu_write(addr, value, 0);
    }
    emu.bus_mut().cpu_write(0xf800, 0xff, 0);
    emu.bus_mut().cpu_write(0x4800, 0xa5, 0);
    emu.bus_mut().cpu_write(0x4800, 0x5a, 0);
    emu.bus_mut().cpu_write(0xf800, 0xff, 0);
    assert_eq!(level(&emu), -90.0 * SUNSOFT5B_STEP);
    assert_eq!(emu.bus().peek(0x4800), 0xa5);

    let mut state = StateWriter::new();
    emu.cart().mapper.save_state(&mut state);
    let mut restored = nsf_audio(0x30);
    let cart = restored.cart_mut();
    let mut reader = StateReader::new(state.as_bytes());
    cart.mapper
        .load_state(&mut cart.data, &mut reader, CURRENT_STATE_VERSION)
        .unwrap();
    assert_eq!(level(&restored), level(&emu));
    assert_eq!(restored.bus_mut().cpu_read(0x4800, 0), 0xa5);
    restored.bus_mut().cpu_write(0xe000, 0, 0);
    assert_eq!(level(&restored), 0.0);
    assert_eq!(restored.bus_mut().cpu_read(0x4800, 0), 0x5a);
}

#[test]
fn nsf_5b_invalid_selector_cannot_mute_n163() {
    for (chips, phase) in [(0x10, 0), (0x30, 1)] {
        let mut emu = nsf_audio(chips);
        emu.bus_mut().cpu_write(0xc000, 0x1f, 0);
        emu.bus_mut().cpu_write(0xf800, 0x78, 0);
        emu.bus_mut().cpu_write(0x4800, 1, 0); // Channel 7 frequency
        emu.bus_mut().cpu_write(0xe000, 0x40, 0);
        for _ in 0..15 {
            emu.cart_mut().audio_clock(yukines_core::Machine::Ntsc);
        }
        emu.bus_mut().cpu_write(0xf800, 0x79, 0);
        assert_eq!(emu.bus().peek(0x4800), phase);
    }
}

#[test]
fn nsf_5b_alone_keeps_f800_data_mirror() {
    let mut emu = nsf_audio(0x20);
    for (addr, value) in [(0xc000, 7), (0xe000, 0x3f), (0xc000, 8), (0xf800, 12)] {
        emu.bus_mut().cpu_write(addr, value, 0);
    }
    assert_eq!(level(&emu), -90.0 * yukines_core::audio::calibration::SUNSOFT5B_STEP);
}

#[test]
fn sunsoft5b_cartridge_restores_recovery_and_resets_gain() {
    let mut emu = audio_board(69);
    for (reg, value) in [(7, 0x3f), (8, 12), (9, 15), (10, 15)] {
        emu.bus_mut().cpu_write(0xc000, reg, 0);
        emu.bus_mut().cpu_write(0xe000, value, 0);
    }
    for _ in 0..3001 {
        emu.cart_mut().audio_clock(yukines_core::Machine::Ntsc);
    }
    for reg in [9, 10] {
        emu.bus_mut().cpu_write(0xc000, reg, 0);
        emu.bus_mut().cpu_write(0xe000, 0, 0);
    }
    let mut restored = audio_board(69);
    restored.load_state(&emu.save_state().unwrap()).unwrap();
    for _ in 0..5000 {
        assert_eq!(level(&emu), level(&restored));
        emu.cart_mut().audio_clock(yukines_core::Machine::Ntsc);
        restored.cart_mut().audio_clock(yukines_core::Machine::Ntsc);
    }
    assert_eq!(emu.save_state().unwrap(), restored.save_state().unwrap());
    let attenuated = level(&emu).abs();
    emu.cart_mut().reset();
    assert!(level(&emu).abs() > attenuated);
    assert_eq!(
        level(&emu),
        -90.0 * yukines_core::audio::calibration::SUNSOFT5B_STEP
    );
}

fn pcm_board(mapper: u16) -> Emulator {
    let mut e = Emulator::new();
    e.config.auto_patch = false;
    e.config.load_battery_from_disk = false;
    e.config.auto_save_battery = false;
    let rom = build(Spec {
        mapper,
        prg_banks16k: 32,
        chr_banks8k: if mapper == 266 { 16 } else { 0 },
        ..Spec::default()
    });
    e.load_rom_from_bytes(&rom, "pcm-board.nes").unwrap();
    e
}

#[test]
fn city_fight_dac_is_independent_of_prg_and_apu_direct_load() {
    let mut e = pcm_board(266);
    let level = |e: &Emulator| e.cart().mapper.expansion_audio_level(&e.cart().data);
    assert_eq!(level(&e), 0.0);
    e.bus_mut().cpu_write(0x4011, 0x38, 0);
    let direct_level = e.bus().apu.dmc_counter;
    assert_ne!(direct_level, 0);
    e.bus_mut().cpu_write(0x96af, 0xf8, 0);
    assert_eq!(e.bus().peek(0x8000), 8);
    let mut last = f32::NEG_INFINITY;
    for code in 0..16 {
        e.bus_mut().cpu_write(0x9edf, 0xf0 | code, 0);
        let sample = level(&e);
        assert!(sample > last);
        e.bus_mut().cpu_write(0x980c, code, 0);
        assert_eq!(level(&e), sample);
        assert_eq!(e.bus().peek(0x8000), 8);
        assert_eq!(e.bus().apu.dmc_counter, direct_level);
        last = sample;
    }
    e.bus_mut().cpu_write(0x900c, 0x04, 0);
    assert_eq!(level(&e), last);
    let state = e.save_state().unwrap();
    e.reset();
    assert_eq!(level(&e), 0.0);
    e.load_state(&state).unwrap();
    assert_eq!(level(&e), last);
    assert_eq!(e.bus().peek(0x8000), 4);

    // Legacy snapshots ended with an unpacked six-bit PRG latch.
    let mut w = StateWriter::new();
    e.cart().mapper.save_state(&mut w);
    let mut bytes = w.into_bytes();
    *bytes.last_mut().unwrap() = 0x2d;
    bytes.push(0xa5);
    let mut r = StateReader::new(&bytes);
    let cart = e.cart_mut();
    cart.mapper
        .load_state(
            &mut cart.data,
            &mut r,
            yukines_core::savestate::CURRENT_STATE_VERSION,
        )
        .unwrap();
    assert_eq!(r.read_u8().unwrap(), 0xa5);
    assert_eq!(level(&e), 0.0);
    assert_eq!(e.bus().peek(0x8000), 4);
}

#[test]
fn cartridge_pcm_reaches_mono_and_stereo_with_dmc_channel_controls() {
    use yukines_core::audio::AudioChannel;
    let dmc = AudioChannel::Dmc.index();
    for mapper in [405, 600, 601, 602, 266] {
        let mut e = pcm_board(mapper);
        let bus = e.bus_mut();
        let (port, sample) = if mapper == 266 {
            (0x9edf, 15)
        } else {
            (0x4027, 128)
        };
        bus.apu.channel_enabled.fill(false);
        bus.apu.stereo_delay_ms = 0;
        let mut render = |stereo, pan, volume, enabled, expansion| {
            bus.apu.stereo = stereo;
            bus.apu.channel_pans[dmc] = pan;
            bus.apu.channel_volumes[dmc] = volume;
            bus.apu.channel_enabled[dmc] = enabled;
            bus.apu.enable_expansion = expansion;
            bus.apu.clear_samples();
            bus.cpu_write(port, 0, 0);
            for i in 0..4000 {
                if i == 2000 {
                    bus.cpu_write(port, sample, 0);
                }
                bus.apu.tick(&mut bus.input, &mut bus.cart, bus.machine);
            }
            let mut buf = vec![0; bus.apu.available()];
            assert!(bus.apu.read_samples(&mut buf) > 50);
            let mut peaks = [0; 2];
            for (i, s) in buf.into_iter().enumerate() {
                let side = if stereo { i & 1 } else { 0 };
                peaks[side] = peaks[side].max(i32::from(s).abs());
            }
            peaks
        };
        let [peak, _] = render(false, 0, 100, true, true);
        assert!(peak > 0, "silent PCM on {mapper}");
        let [half, _] = render(false, 0, 50, true, true);
        assert!((peak - 2 * half).abs() <= 2, "volume on {mapper}");
        assert_eq!(render(false, 0, 100, false, true), [0, 0]);
        assert_eq!(render(false, 0, 100, true, false), [0, 0]);
        let [left, right] = render(true, -100, 100, true, true);
        assert!(left > 0 && right == 0, "left pan on {mapper}");
        assert_eq!(render(true, 100, 100, true, true), [0, left]);
    }
}
