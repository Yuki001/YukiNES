use sevenz_rust2::{ArchiveEntry, ArchiveWriter, SourceReader};
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use yukines_bridge::tools::Palette;
use yukines_bridge::{BootConfig, LiveConfig};
use yukines_desktop::app_session::{battery_filename, palette, AppSession};
use yukines_desktop::config::Config;
use yukines_desktop::ui::header_dialog::HeaderState;
use yukines_desktop::wav_writer::{AudioFormat, WavWriter};

#[path = "desktop_session/profiles.rs"]
mod profiles;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let index = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("yukines-desktop-{}-{nonce}-{index}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn nes_image() -> Vec<u8> {
    let mut image = vec![0; 16 + 16384];
    image[..16].copy_from_slice(b"NES\x1a\x01\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00");
    image[16..19].copy_from_slice(&[0x4c, 0x00, 0x80]);
    image[16 + 0x3ffc..16 + 0x3ffe].copy_from_slice(&[0, 0x80]);
    image
}

fn open_game(session: &mut AppSession, path: &std::path::Path) {
    session
        .open(
            path.to_owned(),
            &BootConfig::default(),
            LiveConfig::default(),
            Palette::default(),
            false,
        )
        .unwrap();
}

#[test]
fn desktop_battery_imports_once_and_separates_same_named_games() {
    let dir = TempDir::new();
    let saves = dir.0.join("app/Save");
    let first = dir.0.join("a/game.v1.nes");
    let second = dir.0.join("b/game.v1.nes");
    let mut image = nes_image();
    fs::create_dir(dir.0.join("a")).unwrap();
    fs::create_dir(dir.0.join("b")).unwrap();
    fs::write(&first, &image).unwrap();
    image[5000] = 1;
    fs::write(&second, image).unwrap();
    let legacy = first.with_extension("sav");
    fs::write(&legacy, [0x42; 8192]).unwrap();
    let mut session = AppSession::with_save_dir(saves.clone());
    open_game(&mut session, &first);
    assert_eq!(session.host.direct_save_ram().unwrap()[0], 0x42);
    session.host.direct_save_ram_mut().unwrap()[0] = 0x88;
    session.host.reset().unwrap();
    assert!(saves.join("game.v1-fcb984ed490c38e2.sav").is_file());
    open_game(&mut session, &second);
    assert_eq!(session.host.direct_save_ram().unwrap()[0], 0);
    session.host.direct_save_ram_mut().unwrap()[0] = 0x99;
    session.unload().unwrap();

    let mut reopened = AppSession::with_save_dir(saves.clone());
    open_game(&mut reopened, &first);
    assert_eq!(reopened.host.direct_save_ram().unwrap()[0], 0x88);
    open_game(&mut reopened, &second);
    assert_eq!(reopened.host.direct_save_ram().unwrap()[0], 0x99);
    reopened.unload().unwrap();
    assert_eq!(fs::read_dir(saves).unwrap().count(), 2);
    assert_eq!(fs::read(legacy).unwrap(), [0x42; 8192]);
    assert!(!second.with_extension("sav").exists());
}

#[test]
fn large_rom_save_name_uses_size_and_distributed_samples() {
    let path = PathBuf::from("demo.nes");
    let mut small = vec![0u8; 1024 * 1024];
    let full = battery_filename(&path, &small);
    small[5000] = 1;
    assert_ne!(full, battery_filename(&path, &small));

    let mut raw = vec![0u8; 128 * 1024 * 1024];
    let name = battery_filename(&path, &raw);
    for index in [0, raw.len() / 4, raw.len() / 2, raw.len() - 1] {
        raw[index] = 1;
        assert_ne!(name, battery_filename(&path, &raw));
        raw[index] = 0;
    }
    raw.pop();
    assert_ne!(name, battery_filename(&path, &raw));
}

#[test]
fn desktop_failed_battery_flush_keeps_game_for_retry_without_writing_beside_rom() {
    let dir = TempDir::new();
    let path = dir.0.join("game.nes");
    let saves = dir.0.join("Save");
    fs::write(&path, nes_image()).unwrap();
    let mut session = AppSession::with_save_dir(saves.clone());
    open_game(&mut session, &path);
    session.host.direct_save_ram_mut().unwrap()[0] = 0xa5;
    fs::write(&saves, b"blocked").unwrap();
    assert!(session.unload().unwrap_err().contains("Save"));
    assert_eq!(session.host.direct_save_ram().unwrap()[0], 0xa5);
    assert!(!path.with_extension("sav").exists());
    fs::remove_file(&saves).unwrap();
    session.unload().unwrap();
    assert!(saves.join("game-fcb984ed490c38e2.sav").is_file());
}

#[test]
fn quick_slots_prefer_portable_saves_and_preserve_legacy_and_manual_files() {
    let dir = TempDir::new();
    let saves = dir.0.join("app/Save");
    let path = dir.0.join("game.v1.nes");
    let legacy = dir.0.join("game.v1.nes.slot9.state");
    let quick = saves.join("game.v1-fcb984ed490c38e2.slot9.state");
    let manual = dir.0.join("manual.state");
    fs::write(&path, nes_image()).unwrap();
    let mut app = AppSession::with_save_dir(saves.clone());
    open_game(&mut app, &path);
    assert_eq!(app.media.slots_used(), [false; 10]);
    app.host.direct_save_ram_mut().unwrap()[0] = 0x11;
    let old_bytes = app.host.save_state().unwrap();
    fs::write(&legacy, &old_bytes).unwrap();
    assert!(app.media.slots_used()[9]);
    assert!(!app.media.slot_is_empty(9));
    assert!(app.media.slot_is_empty(0));
    app.host.direct_save_ram_mut().unwrap()[0] = 0x22;
    app.state(Some(manual.clone()), 9, true).unwrap();
    assert!(!saves.exists());
    app.state(None, 9, false).unwrap();
    assert_eq!(app.host.direct_save_ram().unwrap()[0], 0x11);
    app.host.direct_save_ram_mut().unwrap()[0] = 0x33;
    app.state(None, 9, true).unwrap();
    assert!(quick.is_file());
    assert_eq!(fs::read(&legacy).unwrap(), old_bytes);
    app.state(Some(manual), 9, false).unwrap();
    assert_eq!(app.host.direct_save_ram().unwrap()[0], 0x22);
    app.state(None, 9, false).unwrap();
    assert_eq!(app.host.direct_save_ram().unwrap()[0], 0x33);
    assert!(app.state(None, 0, false).is_err());
    fs::write(&quick, b"broken").unwrap();
    assert!(!app.media.slot_is_empty(9));
    assert!(app.state(None, 9, false).is_err());
    app.unload().unwrap();
    assert_eq!(app.media.slots_used(), [false; 10]);
}

#[test]
fn per_game_video_follows_quick_slots_without_a_battery() {
    let dir = TempDir::new();
    let saves = dir.0.join("app/Save");
    let path = dir.0.join("game.v1.nes");
    let mut image = nes_image();
    image[6] = 0;
    fs::write(&path, &image).unwrap();
    let file = saves.join(battery_filename(&path, &image)).with_extension("settings.json");
    let mut app = AppSession::with_save_dir(saves.clone());
    let boot = BootConfig::default();
    let mut cfg = Config::default();
    cfg.set("OverclockScanlines", 20);
    cfg.set("OverscanCrop", true);
    cfg.set("UnlimitedSprites", true);
    cfg.set("AdaptiveSpriteLimit", true);
    cfg.set("OverscanTop", 5);
    cfg.set("PaletteName", "Green");
    cfg.set("AlwaysOnTop", true);
    assert_eq!(app.open_configured(path.clone(), &boot, &cfg, false).unwrap(), None);
    assert!(!saves.exists());
    app.media.update_game_profile(&cfg, true).unwrap();
    assert!(file.is_file());
    assert!(!fs::read_to_string(&file).unwrap().contains("AlwaysOnTop"));
    assert!(!dir.0.join(file.file_name().unwrap()).exists());
    assert!(cfg.value("PerGameSettings").is_null());
    app.state(None, 3, true).unwrap();
    app.unload().unwrap();

    let mut app = AppSession::with_save_dir(saves);
    let defaults = Config::default();
    assert_eq!(app.open_configured(path.clone(), &boot, &defaults, false).unwrap(), None);
    assert_eq!(app.host.live_config().overclock_extra_lines, 20);
    assert_eq!(app.host.palette(), &palette(&cfg).unwrap());
    assert!(app.host.live_config().unlimited_sprites);
    assert!(app.host.live_config().adaptive_sprite_limit);
    let active = app.media.effective(&defaults, Some(("skin", Some(2))));
    assert!(!active.always_on_top());
    assert!(active.flag("OverscanCrop", false));
    assert_eq!(active.int("OverscanTop", 0), 5);
    assert_eq!(active.int("AspectRatio", 0), 2);

    image[5000] = 1;
    fs::write(&path, &image).unwrap();
    app.open_configured(path.clone(), &boot, &defaults, false).unwrap();
    assert!(!app.media.has_game_profile());
    assert_eq!(app.host.live_config().overclock_extra_lines, 0);
    assert!(!app.media.slots_used()[3]);
    image[5000] = 0;
    fs::write(&path, image).unwrap();
    app.open_configured(path, &boot, &defaults, false).unwrap();
    app.media.update_game_profile(&defaults, false).unwrap();
    assert!(!file.exists());
    assert!(!app.media.has_game_profile());
    assert!(app.media.slots_used()[3]);
}

#[test]
fn per_game_clear_masks_only_the_current_image_in_legacy_config() {
    let dir = TempDir::new();
    let path = dir.0.join("demo.nes");
    let mut image = nes_image();
    fs::write(&path, &image).unwrap();
    let mut app = AppSession::with_save_dir(dir.0.join("Save"));
    let mut cfg = Config::default();
    cfg.set("PerGameSettings", std::collections::BTreeMap::from([("demo", "10,1,3,4,Green")]));
    let boot = BootConfig::default();
    app.open_configured(path.clone(), &boot, &cfg, false).unwrap();
    assert_eq!(app.host.live_config().overclock_extra_lines, 10);
    app.media.update_game_profile(&cfg, true).unwrap();
    app.open_configured(path.clone(), &boot, &Config::default(), false).unwrap();
    assert_eq!(app.host.live_config().overclock_extra_lines, 10);
    app.media.update_game_profile(&cfg, false).unwrap();
    app.open_configured(path.clone(), &boot, &cfg, false).unwrap();
    assert_eq!(app.host.live_config().overclock_extra_lines, 0);
    image[5000] = 1;
    fs::write(&path, image).unwrap();
    app.open_configured(path, &boot, &cfg, false).unwrap();
    assert_eq!(app.host.live_config().overclock_extra_lines, 10);
}

#[test]
fn per_game_io_errors_do_not_replace_active_settings_or_block_playback() {
    let dir = TempDir::new();
    let saves = dir.0.join("Save");
    let file = saves.join("game-fcb984ed490c38e2.settings.json");
    let path = dir.0.join("game.nes");
    fs::write(&path, nes_image()).unwrap();
    let mut app = AppSession::with_save_dir(saves.clone());
    let cfg = Config::default();
    let boot = BootConfig::default();
    app.open_configured(path.clone(), &boot, &cfg, false).unwrap();
    fs::write(&saves, b"blocked").unwrap();
    assert!(app.media.update_game_profile(&cfg, true).is_err());
    assert!(!app.media.has_game_profile());
    fs::remove_file(&saves).unwrap();
    fs::create_dir(&saves).unwrap();
    fs::write(&file, b"broken").unwrap();
    let warning = app.open_configured(path, &boot, &cfg, false).unwrap();
    assert!(warning.unwrap().contains("settings.json"));
    assert!(app.host.is_loaded());
    assert!(!app.media.has_game_profile());
    assert_eq!(fs::read(file).unwrap(), b"broken");
}

#[test]
fn quick_slots_without_battery_are_isolated_by_original_rom() {
    let dir = TempDir::new();
    let saves = dir.0.join("app/Save");
    let path = dir.0.join("game.nes");
    let mut image = nes_image();
    image[6] = 0;
    fs::write(&path, &image).unwrap();
    let mut app = AppSession::with_save_dir(saves.clone());
    open_game(&mut app, &path);
    assert!(!app.host.has_save_ram());
    app.state(None, 0, true).unwrap();
    assert!(app.media.slots_used()[0]);
    assert!(!dir.0.join("game.nes.slot0.state").exists());
    image[5000] = 1;
    fs::write(&path, &image).unwrap();
    open_game(&mut app, &path);
    assert!(!app.media.slots_used()[0]);
    assert!(app.state(None, 0, false).is_err());
    app.state(None, 0, true).unwrap();
    app.unload().unwrap();
    assert_eq!(fs::read_dir(saves).unwrap().count(), 2);
}

#[test]
fn core_and_desktop_load_zip_compression_methods() {
    use zip::CompressionMethod::{Bzip2, Deflate64, Deflated, Lzma, Ppmd, Stored, Xz, Zstd};

    let dir = TempDir::new();
    let image = nes_image();
    for method in [Stored, Deflated, Deflate64, Bzip2, Lzma, Zstd, Xz, Ppmd] {
        let path = dir.0.join(format!("{method:?}.zip"));
        // ZipWriter cannot encode Deflate64 or LZMA. Both fixtures contain
        // nes_image() as game.nes, packed with 7-Zip (-tzip -mm=<method>).
        match method {
            Deflate64 => {
                fs::write(&path, include_bytes!("../fixtures/zip/game-deflate64.zip")).unwrap()
            }
            Lzma => fs::write(&path, include_bytes!("../fixtures/zip/game-lzma.zip")).unwrap(),
            _ => {
                let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
                let options = zip::write::SimpleFileOptions::default().compression_method(method);
                zip.start_file("game.nes", options).unwrap();
                zip.write_all(&image).unwrap();
                zip.finish().unwrap();
            }
        }

        let bytes = yukines_core::rom::loader::read_rom_bytes(&path).unwrap();
        assert_eq!(bytes, image, "{method:?}");
        let mut session = AppSession::with_save_dir(dir.0.join("Save"));
        open_game(&mut session, &path);
        assert!(session.media.archived);
        assert_eq!(session.raw_bytes(), image, "{method:?}");
        session.host.step_frame().unwrap();
    }
}

#[test]
fn patch_uses_cached_zip_payload_and_preserves_sidecar_identity() {
    let dir = TempDir::new();
    let path = dir.0.join("original.zip");
    let first = dir.0.join("first.ips");
    let second = dir.0.join("second.ips");
    let empty = dir.0.join("empty.ips");
    let bad = dir.0.join("bad.ips");
    fs::write(&first, b"PATCH\x00\x00\x20\x00\x01\xa5EOF").unwrap();
    fs::write(&second, b"PATCH\x00\x00\x21\x00\x01\x5aEOF").unwrap();
    fs::write(&empty, b"PATCHEOF").unwrap();
    fs::write(&bad, b"PATCH").unwrap();
    let image = nes_image();
    let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.add_directory("directory.nes/", options).unwrap();
    zip.start_file("empty.nes", options).unwrap();
    zip.start_file("README.txt", options).unwrap();
    zip.write_all(b"README").unwrap();
    zip.start_file("inside/Z.NES", options).unwrap();
    zip.write_all(&image).unwrap();
    zip.start_file("A.nes", options).unwrap();
    zip.write_all(b"later ROM entry").unwrap();
    zip.finish().unwrap();

    let saves = dir.0.join("Save");
    let mut session = AppSession::with_save_dir(saves.clone());
    session
        .open(
            path.clone(),
            &BootConfig::default(),
            LiveConfig::default(),
            Palette::default(),
            false,
        )
        .unwrap();
    assert_eq!(session.raw_bytes(), image);
    assert!(session.media.archived);
    let original = session.host.cart_info().unwrap().rom_crc32;
    let rom_path = session.host.rom_path().unwrap().to_owned();
    session.host.direct_save_ram_mut().unwrap()[17] = 42;
    session.host.step_frame().unwrap();
    session.state(None, 3, true).unwrap();
    assert!(saves.join("original-fcb984ed490c38e2.slot3.state").is_file());
    assert!(!dir.0.join("original.zip.slot3.state").exists());

    // No additional read of the original archive is needed to apply a patch.
    fs::remove_file(&path).unwrap();
    session.patch(&first).unwrap();
    assert!(session.media.slots_used()[3]);
    session.media.update_game_profile(&Config::default(), true).unwrap();
    assert!(saves.join("original-fcb984ed490c38e2.settings.json").is_file());
    let first_crc = session.host.cart_info().unwrap().rom_crc32;
    assert_ne!(first_crc, original);
    assert!(session.media.patched);
    assert_eq!(session.host.direct_save_ram().unwrap()[17], 42);
    assert!(saves.join("original-fcb984ed490c38e2.sav").is_file());
    assert!(!dir.0.join("original.sav").exists());
    assert!(session.patch(&bad).is_err());
    assert_eq!(session.host.cart_info().unwrap().rom_crc32, first_crc);

    session.patch(&second).unwrap();
    assert!(session.media.has_game_profile());
    session.media.update_game_profile(&Config::default(), false).unwrap();
    let second_crc = session.host.cart_info().unwrap().rom_crc32;
    assert_ne!(second_crc, first_crc);
    assert_ne!(second_crc, original);
    session.patch(&empty).unwrap();
    assert_eq!(session.host.cart_info().unwrap().rom_crc32, original);
    assert_eq!(session.host.rom_path(), Some(rom_path.as_str()));
    session.state(None, 3, false).unwrap();
    session.unload().unwrap();
    assert_eq!(fs::read_dir(saves).unwrap().count(), 2);
    assert!(!session.host.is_loaded());
    assert!(session.media.path.is_none());
}

#[test]
fn seven_zip_loads_first_rom_from_solid_and_non_solid_archives() {
    let dir = TempDir::new();
    let image = nes_image();
    let entries = [
        ("README.txt", &b"README"[..]),
        ("nested/Z.NES", image.as_slice()),
        ("A.nes", &b"later ROM entry"[..]),
    ];
    for solid in [true, false] {
        let path = dir.0.join(format!("game-{solid}.7Z"));
        let mut archive = ArchiveWriter::new(File::create(&path).unwrap()).unwrap();
        archive
            .push_archive_entry(ArchiveEntry::new_directory("directory.nes"), None::<&[u8]>)
            .unwrap();
        archive
            .push_archive_entry(ArchiveEntry::new_file("empty.nes"), None::<&[u8]>)
            .unwrap();
        if solid {
            archive
                .push_archive_entries(
                    entries
                        .iter()
                        .map(|(name, _)| ArchiveEntry::new_file(name))
                        .collect(),
                    entries
                        .iter()
                        .map(|(_, data)| SourceReader::new(*data))
                        .collect(),
                )
                .unwrap();
        } else {
            for (name, data) in entries {
                archive
                    .push_archive_entry(ArchiveEntry::new_file(name), Some(data))
                    .unwrap();
            }
        }
        archive.finish().unwrap();

        let mut session = AppSession::with_save_dir(dir.0.join("Save"));
        session
            .open(
                path.clone(),
                &BootConfig::default(),
                LiveConfig::default(),
                Palette::default(),
                false,
            )
            .unwrap();
        assert_eq!(session.raw_bytes(), image);
        assert_eq!(session.media.path.as_ref(), Some(&path));
        assert!(session.media.archived);
        let mut header = HeaderState::open(&path, image.clone(), session.media.archived).unwrap();
        assert!(header.read_only);
        assert!(header.write_back().is_err());
    }
}

#[test]
fn wav_disk_writer_keeps_pcm_rate_alignment_and_data_length() {
    let dir = TempDir::new();
    for (rate, stereo) in [(22050, false), (48000, true)] {
        let path = dir.0.join(format!("audio-{rate}.wav"));
        let format = AudioFormat::new(rate, stereo);
        let wav = WavWriter::start(&path, format).unwrap();
        let samples: Vec<i16> = (0..6 * i16::try_from(format.channels).unwrap())
            .map(|n| n * -3)
            .collect();
        wav.append(&samples).unwrap();
        wav.append(&samples).unwrap();
        wav.finish().unwrap();
        let bytes = fs::read(path).unwrap();
        let u16_at = |i| u16::from_le_bytes(bytes[i..i + 2].try_into().unwrap());
        let u32_at = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(u32_at(4), (bytes.len() - 8) as u32);
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(u16_at(20), 1);
        assert_eq!(u16_at(22), format.channels);
        assert_eq!(u32_at(24), format.rate);
        assert_eq!(u32_at(28), format.rate * u32::from(format.channels) * 2);
        assert_eq!(u16_at(32), format.channels * 2);
        assert_eq!(u16_at(34), 16);
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(u32_at(40), format.frames_to_bytes(12) as u32);
        let expected: Vec<_> = samples
            .iter()
            .chain(&samples)
            .flat_map(|s| s.to_le_bytes())
            .collect();
        assert_eq!(&bytes[44..], expected);
    }
}

fn xdelta_byte(value: u8) -> Vec<u8> {
    // COPY the first 32 bytes, ADD a replacement, COPY the remaining 16,367 bytes.
    vec![
        0xd6, 0xc3, 0xc4, 0, 0, 1, 0x81, 0x80, 16, 0, 16, 0x81, 0x80, 16, 0, 1, 6, 2, value, 19,
        32, 2, 19, 0xff, 111, 0, 33,
    ]
}

#[test]
fn manual_xdelta_aliases_always_use_the_original_image() {
    let dir = yukines_tests::TempDirGuard::new("manual-xdelta");
    let path = dir.join("original.nes");
    fs::write(&path, nes_image()).unwrap();
    let mut app = AppSession::with_save_dir(dir.join("Save"));
    open_game(&mut app, &path);
    let original = app.host.cart_info().unwrap().rom_crc32;
    for ext in ["XDELTA", "xdelta3", "Vcdiff"] {
        let patch = path.with_extension(ext);
        fs::write(&patch, xdelta_byte(42)).unwrap();
        app.patch(&patch).unwrap();
        assert!(app.media.patched);
        assert_eq!(app.media.path.as_ref(), Some(&path));
        let patched = app.host.cart_info().unwrap().rom_crc32;
        assert_ne!(patched, original);
        fs::write(&patch, [0xd6]).unwrap();
        assert!(app.patch(&patch).is_err());
        assert_eq!(app.host.cart_info().unwrap().rom_crc32, patched);
        assert_eq!(app.raw_bytes(), nes_image());
    }
}

#[test]
fn sidecar_picker_stages_choose_skip_cancel_and_failure_for_rom_and_zip() {
    use yukines_desktop::app_session::PreparedMedia;
    use yukines_desktop::ui::dialogs::{PatchPicker, PATCH_LIST};
    use yukines_desktop::ui::layout_check::{validate_footer, validate_spec};

    for ext in ["nes", "zip"] {
        let dir = yukines_tests::TempDirGuard::new("choose-xdelta");
        let path = dir.join("Game.v2.nes").with_extension(ext);
        if ext == "zip" {
            let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
            zip.start_file("inside.nes", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&nes_image()).unwrap();
            zip.finish().unwrap();
        } else {
            fs::write(&path, nes_image()).unwrap();
        }
        let boot = BootConfig {
            auto_patch: true,
            ..BootConfig::default()
        };
        let read = || PreparedMedia::read(path.clone(), &boot, false).unwrap();
        let cfg = Config::default();
        let mut app = AppSession::with_save_dir(dir.join("Save"));
        fs::write(dir.join("Game.ips"), b"wrong stem").unwrap();
        assert!(read().patches().is_empty());
        app.open_prepared(read(), &cfg).unwrap();
        assert!(!app.media.patched);
        let original = app.host.cart_info().unwrap().rom_crc32;

        fs::write(path.with_extension("ips"), b"PATCH\0\0\x20\0\x01\x12EOF").unwrap();
        assert_eq!(read().patches().len(), 1);
        app.open_prepared(read(), &cfg).unwrap();
        let ips = app.host.cart_info().unwrap().rom_crc32;
        assert_ne!(ips, original);
        fs::write(path.with_extension("xdelta"), xdelta_byte(42)).unwrap();
        assert_eq!(read().patches().len(), 2);
        assert!(
            PreparedMedia::read(path.clone(), &BootConfig::default(), false)
                .unwrap()
                .patches()
                .is_empty()
        );
        let picker = || {
            let mut picker = PatchPicker::new(read(), None);
            picker.model.set_index(PATCH_LIST, 1);
            picker
        };
        let spec = picker().spec();
        for dpi in [96, 144, 192] {
            assert!(validate_spec(&spec, dpi).iter().all(|tab| tab.ok()));
            assert!(validate_footer(&spec, dpi).is_empty());
        }
        app.host.direct_save_ram_mut().unwrap()[7] = 99;
        assert!(picker().finish(false, false).unwrap().is_none());
        assert_eq!(app.host.direct_save_ram().unwrap()[7], 99);
        assert_eq!(app.host.cart_info().unwrap().rom_crc32, ips);
        app.open_prepared(picker().finish(true, false).unwrap().unwrap(), &cfg)
            .unwrap();
        let selected = app.host.cart_info().unwrap().rom_crc32;
        assert_ne!(selected, ips);
        assert_ne!(selected, original);
        assert_eq!(app.media.archived, ext == "zip");
        fs::write(path.with_extension("xdelta"), b"broken").unwrap();
        assert!(app
            .open_prepared(picker().finish(true, false).unwrap().unwrap(), &cfg)
            .is_err());
        assert_eq!(app.host.cart_info().unwrap().rom_crc32, selected);
        app.open_prepared(picker().finish(true, true).unwrap().unwrap(), &cfg)
            .unwrap();
        assert!(!app.media.patched);
        assert_eq!(app.host.cart_info().unwrap().rom_crc32, original);
    }
}

#[test]
fn uncapped_fast_forward_honors_playback_volume_without_a_recorder() {
    use yukines_desktop::audio::{Audio, Playback};

    let mut cfg = Config::default();
    let mut audio = Audio::new();
    let fast = Playback::Fast(0);
    let format = AudioFormat::new(48_000, false);
    cfg.set("FastForwardVolume", 0);
    audio.configure(format, &cfg);
    assert_eq!(audio.playback_params(fast, false, 800), None);

    cfg.set("FastForwardVolume", 25);
    audio.configure(format, &cfg);
    audio.fan_out(&mut [0; 800], fast, false, false).unwrap();
    // The first packet seeds the speed estimate, even without a device.
    // A long synthetic second packet makes the update observable without sleeping.
    let (gain, ratio, _) = audio.playback_params(fast, false, 48_000 * 60).unwrap();
    assert_eq!(gain, 0.25);
    assert!(ratio > 1.0, "uncapped playback skipped the first packet");
}

#[test]
fn slow_motion_scales_playback_watermarks_without_resetting_recorded_dsp() {
    use yukines_desktop::audio::{Audio, Playback};
    use yukines_desktop::audio_effects::{Effects, Processor};

    let dir = TempDir::new();
    let path = dir.0.join("continuous.wav");
    let mut cfg = Config::default();
    let format = AudioFormat::new(48_000, true);
    let mut audio = Audio::new();
    audio.configure(format, &cfg);
    for ratio in [0.125, 0.25, 0.5, 0.75] {
        assert_eq!(
            audio.playback_params(Playback::Slow(ratio), false, 1600),
            Some((1.0, ratio, 192.0 * ratio))
        );
    }
    cfg.set("SlowMotionVolume", 75);
    cfg.set("BackgroundVolume", 25);
    audio.configure(format, &cfg);
    assert_eq!(
        audio.playback_params(Playback::Slow(0.5), true, 1600),
        Some((0.25, 0.5, 96.0))
    );
    cfg.set("SlowMotionVolume", 0);
    cfg.set("EqBassDb", 6);
    audio.configure(format, &cfg);
    assert_eq!(
        audio.playback_params(Playback::Slow(0.5), false, 1600),
        None
    );
    let mut pcm = vec![5000i16; 4800];
    let mut reference = pcm.clone();
    Processor::new(Effects::new(&cfg, format)).process(&mut reference);
    audio.start_wav(&path).unwrap();
    for (block, mode) in
        pcm.chunks_mut(1600)
            .zip([Playback::Normal, Playback::Slow(0.5), Playback::Fast(2)])
    {
        audio.clear_playback().unwrap();
        audio.fan_out(block, mode, false, true).unwrap();
    }
    audio.stop_wav().unwrap();
    let bytes = fs::read(path).unwrap();
    assert_eq!(&bytes[24..28], &48_000u32.to_le_bytes());
    assert_eq!(
        &bytes[44..],
        reference
            .into_iter()
            .flat_map(i16::to_le_bytes)
            .collect::<Vec<_>>()
    );
}

#[test]
fn finished_movie_survives_paused_commands_until_the_next_live_frame() {
    use std::time::{Duration, Instant};
    use yukines_desktop::emu_thread::session_worker::{Engine, SessionWorker};
    use yukines_desktop::input::InputState;
    use yukines_desktop::movie::{Movie, Sample};
    use yukines_desktop::native_ui::{pause_bits, PauseWakeHandle};
    use yukines_desktop::osd::MovieOsdStatus;

    let dir = TempDir::new();
    let path = dir.0.join("end.nes");
    let movie_path = dir.0.join("end.ymv");
    fs::write(&path, nes_image()).unwrap();
    let pause = PauseWakeHandle::new();
    pause.set_bits(pause_bits::USER);
    let worker = SessionWorker::start(pause.clone(), false, &dir.0).unwrap();
    worker.set_input(InputState { pad: [0x100, 0, 0, 0], ..Default::default() }, false);
    worker.call(move |engine| {
        open_game(&mut engine.app, &path);
        engine.after_media_change()?;
        let mut movie = Movie::new(&engine.app.host, false)?;
        movie.frames.push(Sample {
            input: yukines_bridge::FrameInput { pad: [2, 1, 0, 0], ..Default::default() },
            command: 0,
        });
        movie.save(&movie_path)?;
        engine.start_movie(movie_path, false, false)?;
        Ok(())
    }).unwrap();
    let wait = |seq| {
        let start = Instant::now();
        while worker.published.lock().unwrap().video_sequence < seq {
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    pause.clear_bits(pause_bits::USER);
    wait(1);
    assert!(pause.is_paused());
    worker.call(Engine::reset_lag_count).unwrap();
    worker.call(|engine| engine.app.state(None, 1, true)).unwrap();
    {
        let frame = worker.published.lock().unwrap();
        assert_eq!(frame.movie_osd, MovieOsdStatus::Playing { frame: 1, total: 1 });
        assert!(!frame.media.movie_playing && !frame.media.movie_recording);
        assert_eq!(frame.active_pads, [2, 1, 0, 0]);
        assert_eq!(frame.active_turbo, [(false, false); 4]);
        assert_eq!(frame.lag_count, 0);
    }
    worker.call(|engine| {
        engine.frame_advance = true;
        Ok(())
    }).unwrap();
    wait(2);
    let frame = worker.published.lock().unwrap();
    assert_eq!(frame.movie_osd, MovieOsdStatus::None);
    assert_eq!(frame.active_turbo[0], (true, false));
    assert_eq!(frame.active_pads, [0; 4]);
}

fn run_worker_steps(
    worker: &yukines_desktop::emu_thread::session_worker::SessionWorker,
    steps: u64,
) {
    use std::time::{Duration, Instant};
    use yukines_desktop::native_ui::pause_bits;

    worker.take_stats().unwrap();
    worker
        .call(move |engine| {
            engine.advance_limit = Some(steps);
            Ok(())
        })
        .unwrap();
    let start = Instant::now();
    worker.pause.clear_bits(pause_bits::USER);
    while !worker.pause.is_paused() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn frame_notifications_coalesce_without_blocking_publication() {
    use std::time::Duration;
    use yukines_desktop::emu_thread::session_worker::SessionWorker;
    use yukines_desktop::native_ui::{pause_bits, PauseWakeHandle};

    let dir = TempDir::new();
    let path = dir.0.join("publish.nes");
    fs::write(&path, nes_image()).unwrap();
    let pause = PauseWakeHandle::new();
    pause.set_bits(pause_bits::USER);
    let worker = SessionWorker::start(pause, true, &dir.0).unwrap();
    worker
        .call(move |engine| {
            open_game(&mut engine.app, &path);
            engine.after_media_change()
        })
        .unwrap();
    let mut ready = worker.video_notifications().unwrap();
    let timeout = Duration::from_millis(2);
    let empty = ready.wait(timeout);
    assert_ne!(empty, Some(true));
    for steps in [4, 1] {
        run_worker_steps(&worker, steps);
        assert_eq!(worker.take_stats().unwrap().0.published, steps);
        // On hosts without a high resolution timer the UI keeps polling.
        assert_eq!(ready.wait(timeout), empty.map(|_| true));
        assert_eq!(ready.wait(timeout), empty);
    }
    drop(ready);
    run_worker_steps(&worker, 2);
    assert_eq!(worker.published.lock().unwrap().video_sequence, 7);
}

#[test]
fn queued_avi_frames_keep_their_nsf_track_and_pcm_across_a_paused_song_change() {
    use yukines_desktop::emu_thread::session_worker::SessionWorker;
    use yukines_desktop::native_ui::{pause_bits, PauseWakeHandle};

    let dir = TempDir::new();
    let path = dir.0.join("tracks.nsf");
    let mut nsf = vec![0; 128];
    nsf[..14].copy_from_slice(b"NESM\x1a\x01\x02\x01\x00\x80\x00\x80\x01\x80");
    nsf[14..20].copy_from_slice(b"Tracks");
    nsf.extend([0x60, 0x60]); // INIT and PLAY both return immediately.
    fs::write(&path, nsf).unwrap();
    let pause = PauseWakeHandle::new();
    pause.set_bits(pause_bits::USER);
    let worker = SessionWorker::start(pause, false, &dir.0).unwrap();
    worker
        .call(move |engine| {
            let mut live = LiveConfig::default();
            let mut cfg = Config::default();
            cfg.set("EnableAudio", false);
            engine.configure_audio(&mut live, &cfg);
            engine.app.open(path, &BootConfig::default(), live, Palette::default(), false)?;
            engine.after_media_change()?;
            engine.begin_recording();
            Ok(())
        })
        .unwrap();
    run_worker_steps(&worker, 2);
    worker
        .call(|engine| {
            let mut live = engine.app.host.live_config().clone();
            live.nsf_playback.shuffle = true;
            live.nsf_playback.repeat = true;
            live.nsf_playback.silence_ms = 45;
            engine.app.host.set_live_config(live).map_err(|e| e.to_string())?;
            engine.app.host.nsf_select_song(2).map_err(|e| e.to_string())?;
            engine.app.refresh();
            engine.after_media_change()
        })
        .unwrap();
    run_worker_steps(&worker, 3);
    worker
        .call(|engine| {
            // Silence restarted the manually selected song with both modes on.
            assert_eq!(engine.app.host.nsf_progress(), Some((2, 0)));
            let mut live = engine.app.host.live_config().clone();
            live.nsf_playback.repeat = false;
            engine.app.host.set_live_config(live).map_err(|e| e.to_string())
        })
        .unwrap();
    run_worker_steps(&worker, 1);
    assert_eq!(worker.call(|engine| Ok(engine.end_recording())).unwrap(), 6);

    // Drain after changing tracks and modes to catch any use of current UI state.
    for (song, shuffle, repeat) in [
        (1, false, false),
        (1, false, false),
        (2, true, true),
        (2, true, true),
        (2, true, true),
        (2, true, false),
    ] {
        let packet = worker.queue.pop_remaining_including_ninth().unwrap();
        assert!(!packet.pcm.is_empty());
        let panel = packet.nsf.unwrap().panel;
        assert_eq!((panel.state.song, panel.state.total_songs), (song, 2));
        assert_eq!((panel.state.shuffle, panel.state.repeat), (shuffle, repeat));
        assert_eq!(panel.state.title, "Tracks");
        assert!(!panel.state.paused && panel.tip.is_none());
    }
    assert!(worker.queue.pop_remaining_including_ninth().is_none());
}

#[test]
fn unlimited_tab_preserves_simulation_stop_frame_and_every_avi_frame() {
    use yukines_bridge::CompositeVideoMode;
    use yukines_desktop::emu_thread::session_worker::SessionWorker;
    use yukines_desktop::input::InputRouter;
    use yukines_desktop::native_ui::{pause_bits, sdl_input::winforms_key, PauseWakeHandle};
    use yukines_desktop::video_frame::RgbaFrame;

    let dir = TempDir::new();
    let path = dir.0.join("color.nes");
    let mut image = nes_image();
    // Increment the backdrop colour once per vblank so a stale decode is visible.
    let program = [
        0xa2, 0, 0x2c, 2, 0x20, 0x10, 0xfb, // LDX #0 / BIT $2002 / BPL
        0xa9, 0x3f, 0x8d, 6, 0x20, 0xa9, 0, 0x8d, 6, 0x20, // PPUADDR = $3F00
        0xe8, 0x8e, 7, 0x20, // INX / STX $2007
        0x8d, 6, 0x20, 0x8d, 6, 0x20, 0x4c, 2, 0x80, // PPUADDR = 0 / JMP $8002
    ];
    image[16..16 + program.len()].copy_from_slice(&program);
    fs::write(&path, image).unwrap();

    let mut cfg = Config::default();
    cfg.set("EnableAudio", false);
    let mut router = InputRouter::default();
    let tab = winforms_key("Tab").unwrap();
    router.key(tab, 0, true);
    let held = router.update(&cfg, [None; 4], true).0;
    assert!(held.fast);
    let pause = PauseWakeHandle::new();
    pause.set_bits(pause_bits::USER);
    let worker = SessionWorker::start(pause, true, &dir.0).unwrap();
    worker.set_input(held, false);
    let live = LiveConfig {
        composite_mode: CompositeVideoMode::NtscComposite,
        ..Default::default()
    };
    let mut reference = AppSession::with_save_dir(dir.0.join("reference"));
    reference
        .open(
            path.clone(),
            &BootConfig::default(),
            live.clone(),
            Palette::default(),
            false,
        )
        .unwrap();
    let prefs = cfg.clone();
    worker
        .call(move |engine| {
            let mut live = live;
            engine.configure_audio(&mut live, &prefs);
            engine.app.open(
                path,
                &BootConfig::default(),
                live,
                Palette::default(),
                false,
            )?;
            engine.after_media_change()
        })
        .unwrap();
    let initial = worker.published.lock().unwrap().revision;
    let mut audio = [0; 4096];
    let mut reference_frame = |step| {
        reference.host.apply_input(&held.frame(step)).unwrap();
        reference.host.step_frame().unwrap();
        reference.host.read_audio_i16(&mut audio).unwrap();
        RgbaFrame::from(reference.host.frame_view().unwrap())
    };
    run_worker_steps(&worker, 23);
    for step in 0..21 {
        reference_frame(step);
    }
    let previous = reference_frame(21);
    let expected = reference_frame(22);
    assert!(previous.pixels != expected.pixels);
    {
        let frame = worker.published.lock().unwrap();
        assert_eq!(frame.revision, initial + 23);
        assert_eq!(frame.video_sequence, 23);
        assert_eq!(frame.video_count, 23);
        assert_eq!(frame.frame.size, (512, 240));
        assert!(frame.frame.pixels == expected.pixels);
    }
    let (stats, _) = worker.take_stats().unwrap();
    assert_eq!((stats.completed, stats.core_discontinuities), (23, 0));
    assert!(stats.wait_backend.is_none());
    // One scheduled preview at frame 20, then a partial batch ending at 23.
    assert_eq!(stats.published, 2);
    assert_eq!(worker.call(|e| Ok(e.history.len())).unwrap(), 23);

    worker
        .call(|e| {
            e.begin_recording();
            Ok(())
        })
        .unwrap();
    run_worker_steps(&worker, 6);
    assert_eq!(worker.call(|e| Ok(e.end_recording())).unwrap(), 6);
    for seq in 1..=6 {
        let packet = worker.queue.pop_remaining_including_ninth().unwrap();
        assert_eq!(packet.frame_seq, seq);
        assert!(packet.frame.pixels == reference_frame(22 + seq).pixels);
        assert!(!packet.pcm.is_empty());
    }
    assert_eq!(worker.take_stats().unwrap().0.published, 6);
    router.key(tab, 0, false);
    worker.set_input(router.update(&cfg, [None; 4], true).0, false);
    run_worker_steps(&worker, 3);
    assert!(!worker.published.lock().unwrap().fast);
    assert_eq!(worker.take_stats().unwrap().0.published, 3);
}

#[test]
fn unlimited_fast_forward_polls_playchoice_coins_without_spinning() {
    use yukines_desktop::emu_thread::session_worker::SessionWorker;
    use yukines_desktop::input::InputState;
    use yukines_desktop::native_ui::{pause_bits, PauseWakeHandle};

    let dir = TempDir::new();
    let rom = dir.0.join("credit.nes");
    let mut bytes = nes_image();
    bytes[7] |= 2;
    fs::write(&rom, bytes).unwrap();
    let pause = PauseWakeHandle::new();
    pause.set_bits(pause_bits::USER);
    let worker = SessionWorker::start(pause, true, &dir.0).unwrap();
    worker
        .call(move |engine| {
            open_game(&mut engine.app, &rom);
            engine.after_media_change()
        })
        .unwrap();
    let mut input = InputState {
        fast: true,
        ..Default::default()
    };
    worker.set_input(input, false);
    run_worker_steps(&worker, 3);
    assert_eq!(
        worker.published.lock().unwrap().media.playchoice_seconds,
        Some(0)
    );
    assert!(!worker.published.lock().unwrap().fast);

    input.pad[1] = 4; // P2 Select inserts a coin.
    worker.set_input(input, false);
    run_worker_steps(&worker, 3);
    let frame = worker.published.lock().unwrap();
    assert!(frame.fast);
    assert_eq!(frame.media.playchoice_seconds, Some(180));
    assert_eq!(frame.frame_count, 3);
}

#[test]
fn slow_motion_wait_is_interrupted_for_commands_pause_step_and_release() {
    use std::time::{Duration, Instant};
    use yukines_desktop::emu_thread::session_worker::SessionWorker;
    use yukines_desktop::input::InputState;
    use yukines_desktop::native_ui::{pause_bits, PauseWakeHandle};

    let dir = TempDir::new();
    let path = dir.0.join("pacing.nes");
    fs::write(&path, nes_image()).unwrap();
    let pause = PauseWakeHandle::new();
    pause.set_bits(pause_bits::USER);
    let worker = SessionWorker::start(pause.clone(), false, &dir.0).unwrap();
    worker
        .call(move |engine| {
            let mut cfg = Config::default();
            cfg.set("SlowMotionSpeedPermille", 125);
            cfg.set("EnableAudio", false);
            let mut live = LiveConfig::default();
            engine.configure_audio(&mut live, &cfg);
            let boot = BootConfig {
                region_mode: 2,
                ..Default::default()
            };
            engine
                .app
                .open(path, &boot, live, Palette::default(), false)?;
            engine.after_media_change()
        })
        .unwrap();
    let count = || worker.published.lock().unwrap().video_sequence;
    let wait_frame = |last, timeout| {
        let start = Instant::now();
        while count() == last {
            assert!(
                start.elapsed() < timeout,
                "worker missed wakeup at frame {last}"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let timeout = Duration::from_millis(110);
    worker.set_input(
        InputState {
            slow: true,
            ..Default::default()
        },
        false,
    );
    pause.clear_bits(pause_bits::USER);
    wait_frame(0, Duration::from_secs(2));
    assert_eq!(
        worker.published.lock().unwrap().slow_speed_permille,
        Some(125)
    );
    std::thread::sleep(Duration::from_millis(5));
    let start = Instant::now();
    worker.call(|_| Ok(())).unwrap();
    assert!(start.elapsed() < timeout);
    pause.set_bits(pause_bits::USER);
    let paused = count();
    worker
        .call(|engine| {
            engine.frame_advance = true;
            Ok(())
        })
        .unwrap();
    wait_frame(paused, timeout);
    std::thread::sleep(Duration::from_millis(40));
    assert_eq!(count(), paused + 1);
    pause.clear_bits(pause_bits::USER);
    wait_frame(paused + 1, timeout);
    let slow = count();
    std::thread::sleep(Duration::from_millis(5));
    worker.set_input(InputState::default(), false);
    wait_frame(slow, timeout);
    assert_eq!(worker.published.lock().unwrap().slow_speed_permille, None);
}

#[test]
fn wav_writer_failure_survives_stop_until_recording_restarts() {
    use std::time::{Duration, Instant};
    use yukines_desktop::emu_thread::session_worker::{Engine, SessionWorker};
    use yukines_desktop::native_ui::{pause_bits, PauseWakeHandle};

    let dir = TempDir::new();
    let rom = dir.0.join("mono.nes");
    let wav = dir.0.join("failed.wav");
    fs::write(&rom, nes_image()).unwrap();
    let pause = PauseWakeHandle::new();
    pause.set_bits(pause_bits::USER);
    let worker = SessionWorker::start(pause.clone(), false, &dir.0).unwrap();
    assert!(!worker.published.lock().unwrap().wav_failed);
    worker.call(move |engine| {
        // Feed a stereo writer mono blocks. An odd sample count forces
        // append to fail without relying on disk speed or a full device.
        let mut cfg = Config::default();
        cfg.set("EnableAudio", false);
        let mut live = cfg.live();
        engine.app.open(rom, &BootConfig::default(), live.clone(), Palette::default(), false)?;
        engine.after_media_change()?;
        live.stereo = true;
        engine.configure_audio(&mut live, &cfg);
        engine.start_wav(&wav)
    }).unwrap();
    pause.clear_bits(pause_bits::USER);
    let start = Instant::now();
    while !worker.published.lock().unwrap().wav_failed {
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(1));
    }
    pause.set_bits(pause_bits::USER);
    assert!(worker.call(Engine::stop_wav).is_err());
    let blocked = dir.0.join("missing").join("blocked.wav");
    assert!(worker.call(move |engine| engine.start_wav(&blocked)).is_err());
    assert!(worker.published.lock().unwrap().wav_failed);
    let retry = dir.0.join("retry.wav");
    worker.call(move |engine| engine.start_wav(&retry)).unwrap();
    assert!(!worker.published.lock().unwrap().wav_failed);
    worker.call(Engine::stop_wav).unwrap();
}

#[test]
fn failed_movie_stop_keeps_recorded_input_for_retry() {
    use yukines_desktop::emu_thread::session_worker::{Engine, SessionWorker};
    use yukines_desktop::movie::{Movie, Sample};
    use yukines_desktop::native_ui::{pause_bits, PauseWakeHandle};

    let dir = TempDir::new();
    let rom = dir.0.join("retry.nes");
    let path = dir.0.join("retry.ymv");
    fs::write(&rom, nes_image()).unwrap();
    let pause = PauseWakeHandle::new();
    pause.set_bits(pause_bits::USER);
    let worker = SessionWorker::start(pause, false, &dir.0).unwrap();
    let movie_path = path.clone();
    worker
        .call(move |engine| {
            open_game(&mut engine.app, &rom);
            engine.after_media_change()?;
            let mut movie = Movie::new(&engine.app.host, false)?;
            let mut first = Sample::default();
            first.input.pad[0] = 0x42;
            movie.frames.push(first);
            movie.frames.push(Sample::default());
            movie.save(&movie_path)?;

            // Branch after the first frame without unpausing the worker.
            engine.start_movie_mode(movie_path, false, false, false)?;
            engine.app.host.step_frame().map_err(|e| e.to_string())?;
            engine.state(None, 0, true)?;
            engine.state(None, 0, false)
        })
        .unwrap();

    // A directory blocks atomic replacement even when running as administrator.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(worker.call(Engine::stop_movie).is_err());
    let info = worker
        .call(|engine| Ok(engine.movie_info()))
        .unwrap()
        .expect("failed save must keep the recording active");
    assert!(info.record);
    assert_eq!(info.frames, 1);
    assert!(worker.published.lock().unwrap().media.movie_recording);

    fs::remove_dir(&path).unwrap();
    worker.call(Engine::stop_movie).unwrap();
    assert!(!worker.published.lock().unwrap().media.movie_recording);
    let saved = worker
        .call(move |engine| Movie::read(&engine.app.host, &path))
        .unwrap();
    assert_eq!(saved.frames.len(), 1);
    assert_eq!(saved.frames.at(0).unwrap().input.pad[0], 0x42);
}

#[test]
fn movie_read_only_jumps_state_and_read_write_branches_into_recording() {
    use yukines_desktop::emu_thread::session_worker::SessionWorker;
    use yukines_desktop::movie::{Movie, Sample};
    use yukines_desktop::native_ui::{pause_bits, PauseWakeHandle};

    let dir = TempDir::new();
    let rom = dir.0.join("movie-modes.nes");
    let movie_path = dir.0.join("modes.ymv");
    let state_path = dir.0.join("jump.state");
    fs::write(&rom, nes_image()).unwrap();
    let pause = PauseWakeHandle::new();
    pause.set_bits(pause_bits::USER);
    let worker = SessionWorker::start(pause, false, &dir.0).unwrap();

    let (rom0, movie0) = (rom.clone(), movie_path.clone());
    worker
        .call(move |engine| {
            open_game(&mut engine.app, &rom0);
            engine.after_media_change()?;
            let mut movie = Movie::new(&engine.app.host, false)?;
            for _ in 0..5 {
                movie.frames.push(Sample {
                    input: Default::default(),
                    command: 0,
                });
            }
            movie.save(&movie0)?;
            engine.start_movie(movie0.clone(), false, false)?;
            Ok(())
        })
        .unwrap();

    {
        let frame = worker.published.lock().unwrap();
        assert!(frame.media.movie_playing);
        assert!(!frame.media.movie_recording);
        assert!(frame.media.movie_read_only);
    }

    let (movie1, state1) = (movie_path.clone(), state_path.clone());
    worker
        .call(move |engine| {
            let info = engine.movie_info().expect("active movie");
            assert_eq!(info.format, "YMV");
            assert_eq!(info.frames, 5);
            assert!(!info.record && info.read_only);

            // Advance two host frames, then save a state in Read-Only mode.
            engine.app.host.step_frame().map_err(|e| e.to_string())?;
            engine.app.host.step_frame().map_err(|e| e.to_string())?;
            engine.state(Some(state1.clone()), 0, true)?;

            // Read-Only load jumps playback position without changing the movie.
            engine.app.host.step_frame().map_err(|e| e.to_string())?;
            engine.app.host.step_frame().map_err(|e| e.to_string())?;
            engine.state(Some(state1.clone()), 0, false)?;
            let info = engine.movie_info().expect("movie after jump");
            assert!(info.read_only && !info.record);
            assert_eq!(info.frames, 5, "read-only state load must not edit frames");
            assert_eq!(info.index, 2, "read-only load seeks playback to state frame");

            // Switching to Read+Write still is playback until a state branches it.
            assert_eq!(engine.toggle_movie_read_only()?, Some(false));
            let info = engine.movie_info().expect("read-write playback");
            assert!(!info.read_only && !info.record);
            assert_eq!(info.frames, 5);

            // Read+Write load truncates at the state frame and resumes recording.
            engine.state(Some(state1.clone()), 0, false)?;
            let info = engine.movie_info().expect("recording branch");
            assert!(info.record && !info.read_only);
            assert_eq!(info.frames, 2);
            assert_eq!(info.index, 2);
            assert_eq!(info.rerecord_count, 1);

            // Stop saves the edited movie (same stop path as playback).
            engine.stop_movie()?;
            assert!(engine.movie_info().is_none());
            let saved = Movie::read(&engine.app.host, &movie1)?;
            assert_eq!(saved.frames.len(), 2);

            // New recordings default to Read+Write; playback defaults to Read-Only.
            let rec_path = movie1.with_file_name("new.ymv");
            engine.start_movie(rec_path.clone(), true, false)?;
            let info = engine.movie_info().expect("recording");
            assert!(info.record && !info.read_only);
            assert_eq!(info.rerecord_count, 0);
            engine.stop_movie()?;
            engine.start_movie(movie1.clone(), false, false)?;
            let info = engine.movie_info().expect("playback");
            assert!(!info.record && info.read_only);
            assert!(engine
                .movie_info()
                .expect("info")
                .summary()
                .contains(&yukines_desktop::i18n::t("movie.mode.play_read_only")));
            engine.stop_movie()?;
            Ok(())
        })
        .unwrap();

    {
        let frame = worker.published.lock().unwrap();
        assert!(!frame.media.movie_playing);
        assert!(!frame.media.movie_recording);
        assert!(!frame.media.movie_read_only);
    }
}


#[test]
fn movie_start_options_pause_at_stop_frame_and_inspect_file() {
    use std::time::{Duration, Instant};
    use yukines_desktop::emu_thread::session_worker::SessionWorker;
    use yukines_desktop::movie::{Movie, MovieSource, MovieStartOptions, Sample};
    use yukines_desktop::native_ui::{pause_bits, PauseWakeHandle};

    let dir = TempDir::new();
    let rom = dir.0.join("stop-frame.nes");
    let movie_path = dir.0.join("stop-frame.ymv");
    fs::write(&rom, nes_image()).unwrap();
    let pause = PauseWakeHandle::new();
    pause.set_bits(pause_bits::USER);
    let worker = SessionWorker::start(pause.clone(), false, &dir.0).unwrap();

    let (rom0, movie0) = (rom.clone(), movie_path.clone());
    worker
        .call(move |engine| {
            open_game(&mut engine.app, &rom0);
            engine.after_media_change()?;
            let mut movie = Movie::new(&engine.app.host, false)?;
            for _ in 0..5 {
                movie.frames.push(Sample::default());
            }
            movie.save(&movie0)
        })
        .unwrap();

    let inspect_path = movie_path.clone();
    let preview = worker
        .call(move |engine| engine.inspect_movie(&inspect_path))
        .unwrap();
    assert_eq!(preview.info.frames, 5);
    assert_eq!(preview.info.format, "YMV");
    assert!(!preview.info.record);
    assert!(preview.info.read_only);
    assert!(preview.current_rom_checksum.is_some());

    let start_path = movie_path.clone();
    worker
        .call(move |engine| {
            engine.start_movie_with(
                start_path,
                MovieStartOptions {
                    record: false,
                    fm2: false,
                    source: MovieSource::Savestate,
                    read_only: true,
                    stop_frame: Some(2),
                    author: String::new(),
                },
            )?;
            Ok(())
        })
        .unwrap();
    {
        let frame = worker.published.lock().unwrap();
        assert!(frame.media.movie_playing);
        assert!(!frame.media.movie_recording);
        assert!(frame.media.movie_read_only);
    }

    pause.clear_bits(pause_bits::USER);
    let deadline = Instant::now() + Duration::from_secs(3);
    while pause.load() & pause_bits::USER == 0 {
        assert!(
            Instant::now() < deadline,
            "playback did not pause at the requested frame"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let info = worker
        .call(|engine| Ok(engine.movie_info()))
        .unwrap()
        .expect("movie still active after stop frame");
    assert_eq!(info.index, 2);
    assert_eq!(info.frames, 5);
    assert!(info.read_only);
    {
        let frame = worker.published.lock().unwrap();
        assert_eq!(
            frame.tip.as_ref().map(|(message, error)| (message.as_str(), *error)),
            Some((yukines_desktop::i18n::tf("tip.movie.stop_frame", &[("frame", "2")]).as_str(), false))
        );
    }

    // Resuming plays the remaining frames and finishes in Read-Only mode.
    pause.clear_bits(pause_bits::USER);
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if worker
            .call(|engine| Ok(engine.movie_info()))
            .unwrap()
            .is_none()
        {
            break;
        }
        assert!(Instant::now() < deadline, "playback did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(pause.load() & pause_bits::USER != 0);
    {
        let frame = worker.published.lock().unwrap();
        assert_eq!(
            frame.tip.as_ref().map(|(message, error)| (message.as_str(), *error)),
            Some((yukines_desktop::i18n::t("movie.finished").as_str(), false))
        );
    }
}

#[test]
fn recycling_video_respects_stride_and_keeps_shared_frames_immutable() {
    use std::sync::Arc;
    use yukines_bridge::FrameView;
    use yukines_desktop::video_frame::RgbaFrame;

    let view = FrameView {
        width: 1,
        height: 2,
        pitch_pixels: 2,
        pixels: &[0x12345678, 0xdeadbeef, 0x009abcde],
    };
    let first = RgbaFrame::from(view);
    assert_eq!(&*first.pixels, &[0x34, 0x56, 0x78, 255, 0x9a, 0xbc, 0xde, 255]);
    let address = first.pixels.as_ptr();
    let next = RgbaFrame::from_recycled(
        FrameView {
            width: 2,
            height: 1,
            pitch_pixels: 2,
            pixels: &[0x00010203, 0x00040506],
        },
        Some(first),
    );
    assert_eq!(next.size, (2, 1));
    assert_eq!(address, next.pixels.as_ptr());
    let recording = next.clone();
    let current = RgbaFrame::from_recycled(view, Some(next));
    assert!(!Arc::ptr_eq(&recording.pixels, &current.pixels));
    assert_eq!(&*recording.pixels, &[1, 2, 3, 255, 4, 5, 6, 255]);
    assert_eq!(&*current.pixels, &[0x34, 0x56, 0x78, 255, 0x9a, 0xbc, 0xde, 255]);
    let resized = RgbaFrame::from_recycled(FrameView { height: 1, ..view }, Some(current));
    assert_eq!(&*resized.pixels, &[0x34, 0x56, 0x78, 255]);
}
