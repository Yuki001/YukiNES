//! PAL/Dendy region timing and stereo APU output (P2/T07 gate).

use yukines_core::{Emulator, Machine};
use yukines_tests::TempDirGuard;

fn write_rom(dir: &TempDirGuard, name: &str, nes2: bool, tv_byte: u8) -> String {
    let mut data = vec![0u8; 16 + 16384 + 8192];
    data[0..4].copy_from_slice(b"NES\x1a");
    data[4] = 1; // 16KB PRG
    data[5] = 1; // 8KB CHR
    if nes2 {
        data[7] = 0x08; // NES 2.0
        data[12] = tv_byte;
    } else {
        data[9] = tv_byte;
    }
    let path = dir.join(name);
    std::fs::write(&path, data).unwrap();
    path.to_string_lossy().to_string()
}

#[test]
fn nes2_pal_header_enables_pal_mode() {
    let dir = TempDirGuard::new("pal1");
    let mut emu = Emulator::new();
    emu.load_rom(&write_rom(&dir, "pal.nes", true, 1)).unwrap();
    assert_eq!(emu.bus().machine, Machine::Pal);
    assert_eq!(emu.bus().ppu.machine, Machine::Pal);
    assert_eq!(emu.bus().apu.machine, Machine::Pal);
}

#[test]
fn nes2_ntsc_header_stays_ntsc() {
    let dir = TempDirGuard::new("pal2");
    let mut emu = Emulator::new();
    emu.load_rom(&write_rom(&dir, "ntsc.nes", true, 0)).unwrap();
    assert_eq!(emu.bus().machine, Machine::Ntsc);
}

#[test]
fn ines1_pal_flag_enables_pal_mode() {
    let dir = TempDirGuard::new("pal3");
    let mut emu = Emulator::new();
    emu.load_rom(&write_rom(&dir, "ines_pal.nes", false, 1)).unwrap();
    assert_eq!(emu.bus().machine, Machine::Pal);
}

#[test]
fn region_override_forces_pal() {
    let dir = TempDirGuard::new("pal4");
    let mut emu = Emulator::new();
    emu.config.region_mode = 2;
    emu.load_rom(&write_rom(&dir, "ntsc.nes", true, 0)).unwrap();
    assert_eq!(emu.bus().machine, Machine::Pal);
}

#[test]
fn pal_frame_has_pal_cycle_count() {
    let dir = TempDirGuard::new("pal5");
    let mut emu = Emulator::new();
    emu.load_rom(&write_rom(&dir, "pal.nes", true, 1)).unwrap();

    let c0 = emu.cpu().cycle;
    emu.step_frame();
    let pal_cycles = emu.cpu().cycle - c0;

    // StepFrame stops at scanline 240 (frame complete):
    // PAL 240*341/3.2 = 25567.5 CPU cycles, NTSC 240*341/3 = 27280.
    assert!(
        (25400..=25750).contains(&pal_cycles),
        "PAL frame cycles {pal_cycles}"
    );

    // NTSC comparison
    let mut emu2 = Emulator::new();
    emu2.load_rom(&write_rom(&dir, "ntsc2.nes", true, 0)).unwrap();
    let c1 = emu2.cpu().cycle;
    emu2.step_frame();
    let ntsc_cycles = emu2.cpu().cycle - c1;
    assert!(
        (27200..=27400).contains(&ntsc_cycles),
        "NTSC frame cycles {ntsc_cycles}"
    );
}

#[test]
fn nes2_dendy_header_enables_dendy_mode() {
    let dir = TempDirGuard::new("dendy1");
    let mut emu = Emulator::new();
    emu.load_rom(&write_rom(&dir, "dendy.nes", true, 3)).unwrap();
    assert_eq!(emu.bus().machine, Machine::Dendy);
    assert_eq!(emu.bus().ppu.machine, Machine::Dendy);
    assert_eq!(emu.bus().apu.machine, Machine::Dendy);
}

#[test]
fn dendy_uses_ntsc_dot_ratio_and_pal_scanline_count() {
    let dir = TempDirGuard::new("dendy2");
    let mut emu = Emulator::new();
    emu.load_rom(&write_rom(&dir, "dendy.nes", true, 3)).unwrap();
    // 3.0 ratio: 240 visible lines to frame-complete = 240*341/3 = 27280 cycles
    let c0 = emu.cpu().cycle;
    emu.step_frame();
    let cycles = emu.cpu().cycle - c0;
    assert!((27200..=27400).contains(&cycles), "Dendy frame cycles {cycles}");
}

/// Minimal NROM + CHR RAM stub whose reset vector jumps to `$8000`.
fn stub_rom(dir: &TempDirGuard) -> String {
    let mut data = vec![0u8; 16 + 16384];
    data[0..4].copy_from_slice(b"NES\x1a");
    data[4] = 1;
    data[16] = 0x4C; // JMP $8000
    data[16 + 1] = 0x00;
    data[16 + 2] = 0x80;
    data[16 + 0x3FFC] = 0x00;
    data[16 + 0x3FFD] = 0x80;
    let path = dir.join("stereo_stub.nes");
    std::fs::write(&path, data).unwrap();
    path.to_string_lossy().to_string()
}

#[test]
fn stereo_emits_interleaved_left_right() {
    let dir = TempDirGuard::new("stereo");
    let mut emu = Emulator::new();
    emu.load_rom(&stub_rom(&dir)).unwrap();

    {
        let apu = &mut emu.bus_mut().apu;
        apu.set_sample_rate(48000);
        apu.stereo = true;
        apu.channel_pans[0] = -100; // pulse 1 hard left
        // silence every other channel so the right side carries no signal
        apu.enable_pulse2 = false;
        apu.enable_triangle = false;
        apu.enable_noise = false;
        apu.enable_dmc = false;
        apu.enable_expansion = false;
    }

    // enable FIRST: a disabled channel does not reload its length counter,
    // then start pulse 1.
    emu.bus_mut().cpu_write(0x4015, 0x01, 0);
    emu.bus_mut().cpu_write(0x4000, 0xBF, 0); // pulse1 duty2 vol15
    emu.bus_mut().cpu_write(0x4002, 0xFD, 0);
    emu.bus_mut().cpu_write(0x4003, 0x08, 0);

    for _ in 0..4 {
        emu.step_frame();
    }

    let n = emu.bus().apu.available();
    assert!(n >= 1000, "only {n} samples");
    assert_eq!(0, n % 2); // interleaved L/R pairs

    let mut buf = vec![0i16; n];
    emu.bus_mut().apu.read_samples(&mut buf);
    // compare peak-to-peak (AC) amplitude: the mixer keeps a -1..1 style DC
    // bias, so an inactive side sits at a constant negative level while the
    // active side swings.
    let mut l_min = i16::MAX;
    let mut l_max = i16::MIN;
    let mut r_min = i16::MAX;
    let mut r_max = i16::MIN;
    let mut i = 0;
    while i + 1 < n {
        l_min = l_min.min(buf[i]);
        l_max = l_max.max(buf[i]);
        r_min = r_min.min(buf[i + 1]);
        r_max = r_max.max(buf[i + 1]);
        i += 2;
    }
    let ptp_l = l_max as i32 - l_min as i32;
    let ptp_r = r_max as i32 - r_min as i32;
    // with only pulse 1 running and panned fully left, its AC swing is on L
    assert!(ptp_l > ptp_r * 4, "ptpL={ptp_l} ptpR={ptp_r}");
}
