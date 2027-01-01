//! Builds one representative spec for every business window.
//!
//! Shared by `--probe-ui` and the M4 headless tests so that both validate the
//! exact same declarative layouts.

use crate::config::Config;
use crate::movie::{MovieInfo, MoviePreview, MovieSource};
use crate::ui::barcode_dialog::BarcodeState;
use crate::ui::cheats_dialog::{CheatEditState, CheatsState};
use crate::ui::color_dialog::ColorTuningState;
use crate::ui::header_dialog::HeaderState;
use crate::ui::input_dialog::InputState;
use crate::ui::log_dialog::{LogState, NsfState};
use crate::ui::movie_dialog;
use crate::ui::palette_dialog::PaletteState;
use crate::ui::peripheral_guide::PeripheralGuideState;
use crate::ui::settings::SettingsState;
use crate::ui::shader_parameters::{ParameterSpec, ShaderParameterState};
use crate::ui::stereo_dialog::StereoState;
use crate::ui::timer_manager::TimerManagerState;
use std::path::Path;
use yukines_bridge::tools::palette_preset;
use yukines_native_ui::DialogSpec;

/// A synthetic 16-byte iNES header + 16 KiB PRG + 8 KiB CHR image.
pub fn synthetic_ines() -> Vec<u8> {
    let mut bytes = vec![
        b'N', b'E', b'S', 0x1A, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    bytes.extend(std::iter::repeat_n(0xAAu8, 16 * 1024));
    bytes.extend(std::iter::repeat_n(0x55u8, 8 * 1024));
    bytes
}

/// Name + spec for every dialog the M4 milestone must render.
pub fn all_specs(dir: &Path) -> Vec<(&'static str, DialogSpec)> {
    let mut config = Config::default();
    config.set("Pad1", serde_json::json!({
        "A": "LShiftKey", "B": "RShiftKey", "Select": "Separator", "Start": "Enter"
    }));
    config.set("ShortcutKeys", serde_json::json!({
        "SaveState": "Ctrl+Enter", "LoadState": "Ctrl+Separator",
        "SlotPrev": "LControlKey", "SlotNext": "RControlKey",
        "VsInsertCoin1": "LMenu", "VsInsertCoin2": "RMenu"
    }));
    let rom = dir.join("sample.nes");

    let mut cheats = CheatsState::new(Some(&rom));
    cheats.add(yukines_bridge::tools::Cheat {
        enabled: true,
        description: "Infinite lives".to_string(),
        address: 0x8123,
        value: 0x45,
        has_compare: false,
        compare: 0,
    });
    cheats.add(yukines_bridge::tools::Cheat {
        enabled: false,
        description: "RAM patch".to_string(),
        address: 0x0010,
        value: 0x99,
        has_compare: true,
        compare: 0x01,
    });

    let cheat_edit = CheatEditState::new(cheats.cheats.first().map(|cheat| (0, cheat)));

    let palette = palette_preset(0).unwrap_or_default();
    let mut log = LogState::new(200);
    for index in 0..24 {
        log.append(format!("log line {index}: boot, configure audio, load media"));
    }

    let music = yukines_bridge::NsfInfo {
        title: "Night Journey".into(),
        total_songs: 3,
        current_song: 2,
        metadata: yukines_bridge::NsfMetadata {
            tracks: ["Prelude", "Starfield", "Finale"].into_iter().enumerate()
                .map(|(index, label)| yukines_bridge::NsfTrack {
                    label: label.into(),
                    author: "Moon Ensemble".into(),
                    time_ms: Some(83_000 + index as u32 * 41_000),
                    fade_ms: Some(if index == 2 { 0 } else { 5_000 }),
                    ..Default::default()
                }).collect(),
            ..Default::default()
        },
        ..Default::default()
    };
    let header = HeaderState::open(&rom, synthetic_ines(), false)
        .expect("synthetic iNES image must parse");

    let mut settings = SettingsState::new(&config, false, Some("sample".to_string()), dir);
    settings.attached = crate::ui::settings::AttachedDevices {
        mice: [None, Some(yukines_bridge::MouseKind::BbkPs2)],
        keyboard: Some(yukines_bridge::ExpansionDevice::SuborKeyboard),
        passthrough: true,
    };
    let movie_record = movie_dialog::MovieWindow::record(dir.join("sample.fm2"));
    let mut movie_play = movie_dialog::MovieWindow::play();
    movie_play.set_play_result(
        Path::new("demo.fm2"),
        Ok(MoviePreview {
            info: MovieInfo {
                path: Path::new("demo.fm2").to_path_buf(),
                format: "FM2",
                frames: 1234,
                index: 0,
                record: false,
                read_only: true,
                rerecord_count: 7,
                source: MovieSource::PowerOn,
                rom_name: "sample.nes".into(),
                rom_checksum: Some([0xAB; 16]),
                emulator: "FCEUX 2.6.6".into(),
                pal: false,
                author: "Author".into(),
                comment: "Sample movie".into(),
            },
            current_rom_checksum: Some([0xCD; 16]),
            new_ppu: false,
        }),
    );
    vec![
        ("Settings", settings.spec()),
        ("TimerManager", TimerManagerState::new(Vec::new(), String::new()).spec()),
        (
            "InputConfig",
            InputState::new(&config, "sample.nes").spec(),
        ),
        ("History", crate::ui::history_dialog::Viewer::new(108178, 60.0988, 3 << 20).spec()),
        ("Cheats", cheats.spec()),
        ("CheatEdit", cheat_edit.spec()),
        ("PaletteEditor", PaletteState::new(palette).spec()),
        ("ColorTuning", ColorTuningState::new(&config).spec()),
        ("StereoSetup", StereoState::new(&config).spec()),
        ("HeaderEditor", header.spec()),
        ("DatachBarcode", BarcodeState::default().spec()),
        ("PeripheralGuide", PeripheralGuideState::new().spec()),
        ("Log", log.spec()),
        ("NsfTrackList", NsfState::from_info(&music).spec()),
        ("MovieRecord", movie_record.spec()),
        ("MoviePlay", movie_play.spec()),
    ]
}

/// Same as [`all_specs`] but with a fixed-aspect (skin-locked) settings dialog.
pub fn settings_spec_locked(dir: &Path) -> DialogSpec {
    SettingsState::new(&Config::default(), true, None, dir).spec()
}

pub fn shader_parameter_demo(count: usize) -> ShaderParameterState {
    ShaderParameterState::new(
        "demo.slangp".into(),
        1,
        false,
        (0..count).map(|index| ParameterSpec {
            name: format!("GAIN_{index}"),
            description: format!("Gain for pass {}", index + 1),
            minimum: -1.0,
            maximum: 1.0,
            step: 0.025,
            preset_default: 0.125,
        }),
        &Default::default(),
    )
}
