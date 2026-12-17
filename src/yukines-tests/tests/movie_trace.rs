use std::{fs, time::Instant};
use yukines_bridge::{
    movie::{Header, Inputs, MovieError, Sample, Ymv},
    trace::{replay, Outcome, Report},
    BatteryMode, HostSession,
};
use yukines_tests::TempDirGuard;

struct Fixture {
    dir: TempDirGuard,
    rom: String,
    movie: Ymv,
}

impl Fixture {
    fn new(warmup: usize, frames: usize) -> Self {
        let dir = TempDirGuard::new("private_movie_directory");
        let rom = dir.join("private_game.nes").to_string_lossy().into_owned();
        let mut image = vec![0; 16 + 16384];
        image[..5].copy_from_slice(b"NES\x1a\x01");
        // Hold strobe high and continuously mirror the A button in $0010.
        image[16..31].copy_from_slice(&[
            0xa9, 1, 0x8d, 0x16, 0x40, 0xad, 0x16, 0x40, 0x29, 1, 0x85, 0x10, 0x4c, 5, 0x80,
        ]);
        image[100..110].copy_from_slice(b"ROM_SECRET");
        image[16 + 0x3ffc..16 + 0x3ffe].copy_from_slice(&[0, 0x80]);
        fs::write(&rom, image).unwrap();
        let mut host = HostSession::new();
        host.set_battery_mode(BatteryMode::HostManaged);
        host.load_file(&rom).unwrap();
        for _ in 0..warmup {
            Sample::default().step(&mut host).unwrap();
            host.read_audio_stereo_frames().unwrap();
        }
        host.system_ram_mut().unwrap()[100..111].copy_from_slice(b"SAVE_SECRET");
        let mut movie = Ymv {
            header: Header::from_host(&host).unwrap(),
            initial: host.save_replay().unwrap(),
            frames: Inputs::default(),
        };
        for i in 0..frames {
            movie.frames.push(Sample {
                command: match i {
                    2 => 1,
                    5 => 2,
                    _ => 0,
                },
                ..Default::default()
            });
        }
        Self { dir, rom, movie }
    }

    fn trace(&self) -> String {
        let mut out = Vec::new();
        let file = self.dir.join("private_clip.ymv");
        fs::write(&file, self.movie.encode()).unwrap();
        replay(&self.rom, &fs::read(file).unwrap(), false, &mut out, None).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn compare(&self, baseline: &str) -> Report {
        replay(
            &self.rom,
            &self.movie.encode(),
            false,
            &mut std::io::sink(),
            Some(&mut baseline.as_bytes()),
        )
        .unwrap()
    }
}

#[test]
fn deterministic_3600_frames() {
    let f = Fixture::new(0, 3600);
    let start = Instant::now();
    let first = f.trace();
    let mut second = Vec::new();
    let report = replay(
        &f.rom,
        &f.movie.encode(),
        false,
        &mut second,
        Some(&mut first.as_bytes()),
    )
    .unwrap();
    eprintln!(
        "YMV 3600 frames x2 including comparison: {:?}",
        start.elapsed()
    );
    assert!(matches!(report.outcome, Outcome::Match { frames: 3600 }));
    assert!(first.as_bytes() == second);
    assert_eq!(first.lines().count(), 3601);
    for (index, line) in first.lines().skip(1).enumerate() {
        let command = match index {
            2 => 1,
            5 => 2,
            _ => 0,
        };
        assert!(line.starts_with(&format!(
            r#"{{"kind":"frame","index":{index},"command":{command},"cpu":"#
        )));
    }
    for private in [
        "private_movie_directory",
        "private_game",
        "private_clip",
        "ROM_SECRET",
        "SAVE_SECRET",
        "YUKISTAT",
        "bios",
        "rom_path",
        "save_path",
    ] {
        assert!(!first.contains(private));
    }
}

#[test]
fn exact_input_divergence_from_power_on_and_mid_run_clip() {
    for warmup in [0, 23] {
        let mut f = Fixture::new(warmup, 16);
        if warmup != 0 {
            f.movie.frames = Inputs::default();
            for _ in 0..16 {
                f.movie.frames.push(Sample::default());
            }
        }
        let original = f.trace();
        assert_eq!(original, f.trace());
        let mut changed = Inputs::default();
        for i in 0..16 {
            let mut sample = f.movie.frames.at(i).unwrap();
            sample.input.pad[0] = u8::from(i == 9);
            changed.push(sample);
        }
        f.movie.frames = changed;
        let old = original.replacen("\"core_version\":\"", "\"core_version\":\"older-", 1);
        let report = f.compare(&old);
        assert!(report.version_note.is_some());
        let Outcome::Divergence {
            index,
            fields,
            expected,
            actual,
        } = report.outcome
        else {
            panic!("missing divergence")
        };
        assert_eq!(index, 9);
        assert!(fields.contains(&"ram") && fields.contains(&"cpu"));
        assert_ne!(expected.unwrap().cpu.a, actual.unwrap().cpu.a);
    }
}

#[test]
fn classification_and_trace_validation() {
    let mut f = Fixture::new(3, 8);
    let base = f.trace();
    let old = base.replacen("\"core_version\":\"", "\"core_version\":\"other-", 1);
    assert!(matches!(
        f.compare(&old).outcome,
        Outcome::Match { frames: 8 }
    ));
    for key in [
        "format",
        "rom_crc32",
        "fm2_rom_md5",
        "region",
        "controller_mode",
        "devices",
        "initial_sha256",
    ] {
        let mut changed = base.clone();
        let start = changed.find(&format!("\"{key}\":")).unwrap() + key.len() + 3;
        let i = start + usize::from(matches!(changed.as_bytes()[start], b'"' | b'['));
        if key == "rom_crc32" {
            let end = i + changed[i..].find(',').unwrap();
            changed.replace_range(i..end, "0");
        } else {
            let new = if changed.as_bytes()[i] == b'1' {
                "2"
            } else {
                "1"
            };
            changed.replace_range(i..i + 1, new);
        }
        assert!(
            matches!(f.compare(&changed).outcome, Outcome::ConfigMismatch(_)),
            "{key}"
        );
    }
    let short = base.lines().take(5).collect::<Vec<_>>().join("\n");
    assert!(matches!(
        f.compare(&short).outcome,
        Outcome::Divergence { index: 4, .. }
    ));
    let changed = base.replacen("\"command\":0", "\"command\":1", 1);
    assert!(
        matches!(f.compare(&changed).outcome,Outcome::Divergence { index:0,fields,.. } if fields==["command"])
    );
    let changed = base.replacen("\"frame_w\":256", "\"frame_w\":255", 1);
    assert!(
        matches!(f.compare(&changed).outcome,Outcome::Divergence { index:0,fields,.. } if fields==["frame"])
    );
    for bad in [
        String::new(),
        "{".to_string(),
        base.replacen("\"index\":1", "\"index\":3", 1),
    ] {
        assert!(replay(
            &f.rom,
            &f.movie.encode(),
            false,
            &mut Vec::new(),
            Some(&mut bad.as_bytes())
        )
        .is_err());
    }
    f.movie.frames.truncate(6);
    assert!(matches!(
        f.compare(&base).outcome,
        Outcome::Divergence { index: 6, .. }
    ));
    f.movie.initial[0] ^= 1;
    assert!(matches!(
        f.compare(&base).outcome,
        Outcome::StateIncompatible(_)
    ));
    f.movie.header.crc ^= 1;
    assert!(matches!(
        replay(&f.rom, &f.movie.encode(), false, &mut Vec::new(), None),
        Err(MovieError::Mismatch)
    ));
    let mut nsf = [0u8; 128];
    nsf[..14].copy_from_slice(b"NESM\x1a\x01\x01\x01\x00\x80\x00\x80\x03\x80");
    let path = f.dir.join("music.nsf");
    fs::write(&path, nsf).unwrap();
    assert!(matches!(
        replay(
            path.to_str().unwrap(),
            &f.movie.encode(),
            false,
            &mut Vec::new(),
            None
        ),
        Err(MovieError::Unsupported)
    ));
}

#[test]
fn replay_restores_ports_region_and_patch_policy() {
    use yukines_bridge::{BootConfig, ControllerMode, ExpansionDevice, LiveConfig, PortDevice};
    let f = Fixture::new(0, 4);
    let patch = f.dir.join("private_game.ips");
    fs::write(patch, b"PATCH\x00\x00\x64\x00\x01zEOF").unwrap();
    let mut host = HostSession::new();
    host.set_battery_mode(BatteryMode::HostManaged);
    host.set_boot_config(BootConfig {
        region_mode: 2,
        auto_patch: true,
        port1_device: PortDevice::NesController,
        port2_device: PortDevice::NesController,
        expansion_device: ExpansionDevice::None,
        ..Default::default()
    });
    host.set_live_config(LiveConfig {
        controller_mode: ControllerMode::Famicom,
        ..Default::default()
    })
    .unwrap();
    host.load_file(&f.rom).unwrap();
    let movie = Ymv {
        header: Header::from_host(&host).unwrap(),
        initial: host.save_replay().unwrap(),
        frames: f.movie.frames,
    };
    let data = movie.encode();
    assert!(matches!(
        replay(&f.rom, &data, false, &mut Vec::new(), None),
        Err(MovieError::Mismatch)
    ));
    let mut out = Vec::new();
    replay(&f.rom, &data, true, &mut out, None).unwrap();
    assert!(matches!(
        replay(
            &f.rom,
            &data,
            true,
            &mut Vec::new(),
            Some(&mut out.as_slice())
        )
        .unwrap()
        .outcome,
        Outcome::Match { frames: 4 }
    ));
}
