//! Streaming YMV replay and first differing input frame.
use crate::movie::{Header, MovieError, Ymv};
use crate::{
    BatteryMode, BootConfig, ControllerMode, ExpansionDevice, HostSession, LiveConfig, MediaKind,
    PortDevice,
};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Read, Write};
use yukines_core::rom::sha256::{digest, frame_digest};

const FORMAT: &str = "yukines-ymv-trace-v1";

#[derive(Debug, Serialize, Deserialize)]
struct Metadata {
    kind: String,
    format: String,
    core_version: String,
    rom_crc32: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    fm2_rom_md5: Option<String>,
    movie_sha256: String,
    initial_sha256: String,
    region: u8,
    controller_mode: u8,
    devices: [u8; 4],
    frame_count: usize,
    state_version: i32,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Cpu {
    pub pc: u16,
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub p: u8,
    pub cycles: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Frame {
    kind: String,
    pub index: usize,
    pub command: u8,
    pub cpu: Cpu,
    pub ram_sha256: String,
    pub frame_w: u32,
    pub frame_h: u32,
    pub frame_sha256: String,
}

#[derive(Debug)]
pub enum Outcome {
    Match {
        frames: usize,
    },
    Divergence {
        index: usize,
        fields: Vec<&'static str>,
        expected: Option<Box<Frame>>,
        actual: Option<Box<Frame>>,
    },
    ConfigMismatch(String),
    StateIncompatible(String),
}

pub struct Report {
    pub outcome: Outcome,
    pub version_note: Option<String>,
}

fn runtime(e: impl std::fmt::Display) -> MovieError {
    MovieError::Runtime(e.to_string())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(s, "{byte:02x}").unwrap();
    }
    s
}

fn configure(header: Header, auto_patch: bool) -> Result<HostSession, MovieError> {
    let port = |id| {
        [
            PortDevice::StandardPad,
            PortDevice::Zapper,
            PortDevice::Arkanoid,
            PortDevice::SuborMouse,
            PortDevice::SuborMouse24,
            PortDevice::SnesMouse,
            PortDevice::SnesController,
            PortDevice::NesController,
            PortDevice::VirtualBoyController,
            PortDevice::YuxingMouse,
        ]
        .into_iter()
        .find(|&p| p as u8 == id)
        .ok_or(MovieError::Unsupported)
    };
    let expansion_device = [
        ExpansionDevice::Auto,
        ExpansionDevice::None,
        ExpansionDevice::KonamiHyperShot,
        ExpansionDevice::Pachinko,
        ExpansionDevice::ExcitingBoxing,
        ExpansionDevice::JissenMahjong,
        ExpansionDevice::PartyTap,
        ExpansionDevice::BarcodeBattler,
        ExpansionDevice::PokkunMoguraa,
        ExpansionDevice::TopRider,
        ExpansionDevice::DataRecorder,
        ExpansionDevice::AsciiTurboFile,
        ExpansionDevice::BattleBox,
        ExpansionDevice::FamilyBasicKeyboard,
        ExpansionDevice::Pec586Keyboard,
        ExpansionDevice::Bit79Keyboard,
        ExpansionDevice::SuborKeyboard,
        ExpansionDevice::CityPatrolmanLightgun,
        ExpansionDevice::SharpC1Cassette,
        ExpansionDevice::GoldenKeyboard,
        ExpansionDevice::FcnsController,
        ExpansionDevice::KingwonKeyboard,
        ExpansionDevice::Um6578Keyboard,
        ExpansionDevice::Um6578Mouse,
        ExpansionDevice::HoriTrack,
        ExpansionDevice::YuxingKeyboard,
    ]
    .into_iter()
    .find(|&e| e as u8 == header.devices[2])
    .ok_or(MovieError::Unsupported)?;
    let controller_mode = [
        ControllerMode::Nes,
        ControllerMode::Famicom,
        ControllerMode::FourScore,
        ControllerMode::FamicomFourPlayer,
    ]
    .into_iter()
    .find(|&m| m as u8 == header.mode)
    .ok_or(MovieError::Unsupported)?;
    if header.region > 2 {
        return Err(MovieError::Unsupported);
    }
    let mut host = HostSession::new();
    host.set_battery_mode(BatteryMode::HostManaged);
    host.set_boot_config(BootConfig {
        region_mode: header.region + 1,
        auto_patch,
        port1_device: port(header.devices[0])?,
        port2_device: port(header.devices[1])?,
        expansion_device,
        ..Default::default()
    });
    // Default live settings use native pixels, hardware sprite limits and no run-ahead.
    host.set_live_config(LiveConfig {
        controller_mode,
        ..Default::default()
    })
    .map_err(runtime)?;
    Ok(host)
}

fn line<T: serde::de::DeserializeOwned>(reader: &mut dyn BufRead) -> Result<Option<T>, MovieError> {
    let mut buf = Vec::new();
    let n = Read::take(reader, 16385)
        .read_until(b'\n', &mut buf)
        .map_err(runtime)?;
    if n == 0 {
        return Ok(None);
    }
    if n > 16384 {
        return Err(MovieError::Invalid);
    }
    serde_json::from_slice(&buf)
        .map(Some)
        .map_err(|e| runtime(format!("invalid trace: {e}")))
}

fn emit(out: &mut dyn Write, record: &impl Serialize) -> Result<(), MovieError> {
    serde_json::to_writer(&mut *out, record).map_err(runtime)?;
    out.write_all(b"\n").map_err(runtime)
}

fn valid_hash(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn read_frame(reader: &mut dyn BufRead, index: usize) -> Result<Option<Frame>, MovieError> {
    let Some(f) = line::<Frame>(reader)? else {
        return Ok(None);
    };
    if f.kind != "frame"
        || f.index != index
        || f.command > 2
        || !valid_hash(&f.frame_sha256, 64)
        || !valid_hash(&f.ram_sha256, 64)
    {
        return Err(runtime(format!("invalid trace frame at index {index}")));
    }
    Ok(Some(f))
}

fn differences(expected: &Frame, actual: &Frame) -> Vec<&'static str> {
    let mut fields = Vec::new();
    if expected.command != actual.command {
        fields.push("command");
    }
    if expected.cpu != actual.cpu {
        fields.push("cpu");
    }
    if expected.ram_sha256 != actual.ram_sha256 {
        fields.push("ram");
    }
    if expected.frame_sha256 != actual.frame_sha256
        || expected.frame_w != actual.frame_w
        || expected.frame_h != actual.frame_h
    {
        fields.push("frame");
    }
    fields
}

/// A different movie hash may be the input edit we want to locate. Only
/// machine identity and the starting checkpoint must match before stepping.
pub fn replay(
    rom: &str,
    data: &[u8],
    auto_patch: bool,
    out: &mut dyn Write,
    mut baseline: Option<&mut dyn BufRead>,
) -> Result<Report, MovieError> {
    let ymv = Ymv::decode(data)?;
    let h = ymv.header;
    let mut host = configure(h, auto_patch)?;
    // Detect disk and cassette images before the loader can request firmware.
    use yukines_core::rom::{fds, loader, patcher, unif};
    let mut bytes = loader::read_rom_bytes(std::path::Path::new(rom)).map_err(runtime)?;
    if fds::is_fds(&bytes)
        || bytes.starts_with(b"STBX")
        || bytes.starts_with(b"NESM\x1a")
        || bytes.starts_with(b"NSFE")
    {
        return Err(MovieError::Unsupported);
    }
    if auto_patch && !unif::is_unif(&bytes) {
        bytes = patcher::try_auto_patch(&bytes, rom).map_err(runtime)?;
    }
    host.load_bytes(&bytes, rom).map_err(runtime)?;
    drop(bytes);
    if host.media_kind() != MediaKind::Cartridge {
        return Err(MovieError::Unsupported);
    }
    match ymv.load_initial(&mut host) {
        Ok(()) => {}
        Err(MovieError::StateIncompatible(reason)) => {
            return Ok(Report {
                outcome: Outcome::StateIncompatible(reason),
                version_note: None,
            })
        }
        Err(e) => return Err(e),
    }
    let frames = ymv.frames.len();
    let meta = Metadata {
        kind: "header".into(),
        format: FORMAT.into(),
        core_version: env!("CARGO_PKG_VERSION").into(),
        rom_crc32: h.crc,
        fm2_rom_md5: host.cart_info().unwrap().fm2_rom_md5.map(|v| hex(&v)),
        movie_sha256: hex(&digest(data)),
        initial_sha256: hex(&digest(&ymv.initial)),
        region: h.region,
        controller_mode: h.mode,
        devices: h.devices,
        frame_count: frames,
        state_version: i32::from_le_bytes(ymv.initial[8..12].try_into().unwrap()),
    };
    let mut report = Report {
        outcome: Outcome::Match { frames },
        version_note: None,
    };
    let mut expected_count = frames;
    if let Some(reader) = baseline.as_deref_mut() {
        let old = line::<Metadata>(reader)?.ok_or_else(|| runtime("missing trace header"))?;
        if old.kind != "header"
            || !valid_hash(&old.initial_sha256, 64)
            || !valid_hash(&old.movie_sha256, 64)
            || old.fm2_rom_md5.as_ref().is_some_and(|s| !valid_hash(s, 32))
        {
            return Err(runtime("invalid trace header"));
        }
        if old.core_version != meta.core_version {
            report.version_note = Some(format!(
                "core version {:?} -> {:?}",
                old.core_version, meta.core_version
            ));
        }
        let mut changed = Vec::new();
        if old.format != meta.format {
            changed.push("format");
        }
        if old.rom_crc32 != meta.rom_crc32 {
            changed.push("rom_crc32");
        }
        if old.fm2_rom_md5 != meta.fm2_rom_md5 {
            changed.push("fm2_rom_md5");
        }
        if old.region != meta.region {
            changed.push("region");
        }
        if old.controller_mode != meta.controller_mode {
            changed.push("controller_mode");
        }
        if old.devices != meta.devices {
            changed.push("devices");
        }
        if old.initial_sha256 != meta.initial_sha256 {
            changed.push("initial_sha256");
        }
        if !changed.is_empty() {
            report.outcome = Outcome::ConfigMismatch(changed.join(", "));
            return Ok(report);
        }
        expected_count = old.frame_count;
    }
    emit(out, &meta)?;
    let mut previous = Vec::new();
    let mut pixel_hash = String::new();
    for index in 0..frames {
        let sample = ymv.frames.at(index).ok_or(MovieError::Invalid)?;
        sample.step(&mut host)?;
        host.read_audio_stereo_frames().map_err(runtime)?;
        let cpu = host.cpu().map_err(runtime)?;
        let view = host.frame_view().map_err(runtime)?;
        // Reuse only after an exact pixel comparison (static screens).
        if previous != view.pixels || pixel_hash.is_empty() {
            pixel_hash = hex(&frame_digest(view.pixels));
            previous.clear();
            previous.extend_from_slice(view.pixels);
        }
        let actual = Frame {
            kind: "frame".into(),
            index,
            command: sample.command,
            cpu: Cpu {
                pc: cpu.pc,
                a: cpu.a,
                x: cpu.x,
                y: cpu.y,
                sp: cpu.s,
                p: cpu.p(),
                cycles: cpu.cycle,
            },
            ram_sha256: hex(&digest(host.system_ram().map_err(runtime)?)),
            frame_w: view.width,
            frame_h: view.height,
            frame_sha256: pixel_hash.clone(),
        };
        emit(out, &actual)?;
        if let Some(reader) = baseline.as_deref_mut() {
            let expected = read_frame(reader, index)?;
            if matches!(report.outcome, Outcome::Match { .. }) {
                let fields = match &expected {
                    Some(f) if index < expected_count => differences(f, &actual),
                    _ => vec!["frame_count"],
                };
                if !fields.is_empty() {
                    report.outcome = Outcome::Divergence {
                        index,
                        fields,
                        expected: expected.map(Box::new),
                        actual: Some(Box::new(actual)),
                    };
                }
            }
        }
    }
    if let Some(reader) = baseline {
        let expected = read_frame(reader, frames)?;
        if expected.is_some() {
            let mut index = frames + 1;
            while read_frame(reader, index)?.is_some() {
                index += 1;
            }
        }
        if (expected.is_some() || expected_count != frames)
            && matches!(report.outcome, Outcome::Match { .. })
        {
            report.outcome = Outcome::Divergence {
                index: frames,
                fields: vec!["frame_count"],
                expected: expected.map(Box::new),
                actual: None,
            };
        }
    }
    out.flush().map_err(runtime)?;
    Ok(report)
}
