//! VT settings and native frame integration through the Rust host and desktop.

use std::path::PathBuf;
use yukines_bridge::{HostSession, Vt03PaletteStyle, Vt369SoundMode};
use yukines_core::vt::palette::{vt03_colors, vt32_colors};
use yukines_core::Emulator;
use yukines_desktop::avi_recorder::{
    strict_verify_avi_riff, CompanionWavContinuity, SplitAviRecorder,
};
use yukines_desktop::config::{Config, ConfigStore};
use yukines_desktop::native_ui::DialogValue;
use yukines_desktop::ui::settings::{ids, SettingsState};
use yukines_desktop::video_frame::RgbaFrame;
use yukines_desktop::video_layout::{FrameCrop, VideoLayout};
use yukines_tests::{vt369_frame_rom, vt_test_rom};

const STANDARD: (u32, u32) = (256, 240);
const HIRES: (u32, u32) = (512, 480);

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("yukines-vt-m5-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn step(host: &mut HostSession) {
    for _ in 0..2 {
        host.step_frame().unwrap();
    }
}

#[test]
fn native_frames_switch_in_both_directions_and_restore_from_v14() {
    let rom = vt369_frame_rom(false);
    let mut host = HostSession::new();
    assert!(host.frame_view().is_err());
    assert_eq!(host.framebuffer_size(), (256, 240));
    host.load_bytes(&rom, "vt-m5-frame.nes").unwrap();
    step(&mut host);
    let standard_state = host.save_state().unwrap();
    assert_eq!(RgbaFrame::from(host.frame_view().unwrap()).size, STANDARD);

    host.system_ram_slice_mut()[0xFFF] = 4;
    assert_eq!(host.framebuffer_size(), (256, 240));
    step(&mut host);
    let frame = host.frame_view().unwrap();
    assert_eq!(
        (frame.width, frame.height, frame.pitch_pixels),
        (512, 480, 512)
    );
    assert_eq!(frame.pixels.len(), 512 * 480);
    assert_eq!(&frame.pixels[16..18], &[0xFFFF0000, 0xFF00FF00]);
    assert_eq!(&frame.pixels[512 + 16..512 + 18], &[0xFF0000FF, 0xFFFFFFFF]);
    let rgba = RgbaFrame::from(frame);
    let hires_state = host.save_state().unwrap();
    assert_eq!(
        u32::from_le_bytes(hires_state[8..12].try_into().unwrap()),
        14
    );

    host.system_ram_slice_mut()[0xFFF] = 0;
    step(&mut host);
    assert_eq!(host.framebuffer_size(), (256, 240));
    let mut fresh = HostSession::new();
    fresh.load_bytes(&rom, "vt-m5-frame.nes").unwrap();
    fresh.load_state(&hires_state).unwrap();
    let restored = RgbaFrame::from(fresh.frame_view().unwrap());
    assert_eq!(restored.size, HIRES);
    assert_eq!(restored.pixels, rgba.pixels);
    fresh.load_state(&standard_state).unwrap();
    assert_eq!(fresh.framebuffer_size(), (256, 240));
}

#[test]
fn native_screenshot_uses_frame_dimensions_and_overscan_scales_proportionally() {
    let dir = TestDir::new("png");
    let mut host = HostSession::new();
    host.load_bytes(&vt369_frame_rom(false), "vt-m5-shot.nes")
        .unwrap();
    for (size, flag) in [(STANDARD, 0), (HIRES, 4)] {
        host.system_ram_slice_mut()[0xFFF] = flag;
        step(&mut host);
        let frame = RgbaFrame::from(host.frame_view().unwrap());
        let path = dir.0.join(format!("{}.png", size.0));
        frame.save_png(&path).unwrap();
        let png = std::fs::read(path).unwrap();
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), size.0);
        assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), size.1);
    }

    let low = FrameCrop::from_overscan(STANDARD, [8, 7, 3, 9]);
    let high = FrameCrop::from_overscan(HIRES, [8, 7, 3, 9]);
    assert_eq!((low.x, low.y, low.width, low.height), (3, 8, 244, 225));
    assert_eq!((high.x, high.y, high.width, high.height), (6, 16, 488, 450));
    assert_eq!(low.uv(STANDARD), high.uv(HIRES));
    let layout = |crop: FrameCrop| {
        VideoLayout::compute(800, 640, crop.width, crop.height, 8.0 / 7.0, 1, true, false)
    };
    assert_eq!(layout(low).output_rect, layout(high).output_rect);
}

#[test]
fn avi_rotates_volumes_on_native_size_changes_with_contiguous_sequence() {
    let dir = TestDir::new("avi");
    let path = dir.0.join("vt.avi");
    let mut recorder = SplitAviRecorder::new(
        &path,
        256,
        240,
        60,
        u64::MAX,
        CompanionWavContinuity {
            wav_path: None,
            start_frame_seq: 1,
            sample_rate: 48000,
            fps: 60,
        },
    )
    .unwrap();
    // The first frame may arrive at a new size before any frames get written.
    let sequence = [HIRES, HIRES, STANDARD, STANDARD, HIRES];
    for (index, (w, h)) in sequence.into_iter().enumerate() {
        let rgba = vec![index as u8; (w * h * 4) as usize];
        recorder
            .write_frame(index as u64 + 1, (w, h), &rgba)
            .unwrap();
    }
    let volumes = recorder.finish().unwrap();
    assert_eq!(volumes.len(), 3);
    assert_eq!(volumes[0].path, path);
    for (v, (size, first, last)) in
        volumes
            .iter()
            .zip([(HIRES, 1, 2), (STANDARD, 3, 4), (HIRES, 5, 5)])
    {
        assert_eq!(
            ((v.width, v.height), v.first_seq, v.last_seq),
            (size, first, last)
        );
        let riff = strict_verify_avi_riff(&v.path).unwrap();
        assert_eq!((riff.width, riff.height), size);
        assert_eq!(riff.decoded_chunk_count, (last - first + 1) as u32);
    }
}

fn palette_rom(console: u8, mapper: u16, submapper: u8, code: u16) -> Vec<u8> {
    vt_test_rom(
        console,
        mapper,
        submapper,
        &[
            0xA9,
            0x80,
            0x8D,
            0x10,
            0x20, // Enable the extended palette.
            0xA9,
            0x3F,
            0x8D,
            6,
            0x20,
            0xA9,
            0,
            0x8D,
            6,
            0x20,
            0xA9,
            (code & 63) as u8,
            0x8D,
            7,
            0x20,
            0xA9,
            0x3F,
            0x8D,
            6,
            0x20,
            0xA9,
            0x80,
            0x8D,
            6,
            0x20,
            0xA9,
            (code >> 6) as u8,
            0x8D,
            7,
            0x20,
            0xA9,
            0x0A,
            0x8D,
            1,
            0x20,
            0x4C,
            0x28,
            0xE0,
        ],
    )
}

#[test]
fn vt_palette_settings_apply_to_loaded_and_future_cartridges() {
    let mut host = HostSession::new();
    let mut config = host.live_config().clone();
    config.vt03_palette_style = Vt03PaletteStyle::Hardware;
    host.set_live_config(config.clone()).unwrap();
    let rom = palette_rom(7, 256, 3, 0x4D6);
    host.load_bytes(&rom, "vt03.nes").unwrap();
    for style in [
        Vt03PaletteStyle::Hardware,
        Vt03PaletteStyle::EmuVt,
        Vt03PaletteStyle::Ntsc,
    ] {
        config.vt03_palette_style = style;
        host.set_live_config(config.clone()).unwrap();
        step(&mut host);
        assert_eq!(
            host.frame_view().unwrap().pixels[32 * 256 + 32],
            vt03_colors(style, 3)[0x4D6]
        );
    }

    host.load_bytes(&palette_rom(9, 296, 0, 0xAB8), "vt32.nes")
        .unwrap();
    for enabled in [true, false, true] {
        config.vt32_remove_blueish_cast = enabled;
        host.set_live_config(config.clone()).unwrap();
        step(&mut host);
        assert_eq!(
            host.frame_view().unwrap().pixels[32 * 256 + 32],
            vt32_colors(enabled)[0xAB8]
        );
    }

    // Direct core users may set the preference before loading.
    let mut emu = Emulator::new();
    emu.config.vt03_palette_style = Vt03PaletteStyle::EmuVt;
    emu.load_rom_from_bytes(&rom, "vt03.nes").unwrap();
    emu.step_frame();
    emu.step_frame();
    assert_eq!(
        emu.framebuffer()[32 * 256 + 32],
        vt03_colors(Vt03PaletteStyle::EmuVt, 3)[0x4D6]
    );
}

#[test]
fn settings_persist_and_switch_external_bios_and_sound_mode_live() {
    let dir = TestDir::new("settings");
    let config_path = dir.0.join("config.json");
    std::fs::write(&config_path, "{}").unwrap();
    let bios_path = dir.0.join("VT369-00.BIN");
    let mut bios = [0xBA; 4096];
    bios[16..24].copy_from_slice(&[0xA9, 0x57, 0x8D, 0x20, 0x18, 0x4C, 0x15, 0x40]);
    std::fs::write(&bios_path, bios).unwrap();

    let mut settings =
        SettingsState::new_with_devices(&Config::default(), false, None, &dir.0, Vec::new());
    settings.apply_value(ids::VT03_PALETTE, DialogValue::Index(2));
    settings.apply_value(ids::VT32_BLUE_CORRECTION, DialogValue::Bool(false));
    settings.apply_value(ids::VT369_SOUND, DialogValue::Index(1));
    settings.apply_value(
        ids::VT369_BIOS,
        DialogValue::Text(bios_path.to_string_lossy().into_owned()),
    );
    settings.apply().unwrap();
    let mut store = ConfigStore::open(dir.0.clone());
    store.values = settings.config;
    store.save().unwrap();
    assert_eq!(std::fs::read(&config_path).unwrap(), b"{}");
    let mut config = ConfigStore::open(dir.0.clone()).values.live();
    assert_eq!(config.vt03_palette_style, Vt03PaletteStyle::EmuVt);
    assert!(!config.vt32_remove_blueish_cast);
    assert_eq!(config.vt369_sound_mode, Vt369SoundMode::Hle);
    assert_eq!(PathBuf::from(&config.vt369_bios_path), bios_path);

    let mut host = HostSession::new();
    host.set_live_config(config.clone()).unwrap();
    host.load_bytes(&vt369_frame_rom(false), "vt-m5-bios.nes")
        .unwrap();
    step(&mut host);
    assert_eq!(&host.system_ram_slice()[0xFFD..0xFFF], &[0xBA, 0]);
    config.vt369_sound_mode = Vt369SoundMode::Lle;
    host.set_live_config(config.clone()).unwrap();
    step(&mut host);
    assert_eq!(&host.system_ram_slice()[0xFFD..0xFFF], &[0xBA, 0x57]);

    let short_path = dir.0.join("short.bin");
    std::fs::write(&short_path, [0; 16]).unwrap();
    config.vt369_bios_path = short_path.to_string_lossy().into_owned();
    assert!(host.set_live_config(config).is_err());
    assert_eq!(
        PathBuf::from(&host.live_config().vt369_bios_path),
        bios_path
    );
    bios[0] = 0xCD;
    host.set_vt369_bios(Some(&bios)).unwrap();
    step(&mut host);
    assert_eq!(host.system_ram_slice()[0xFFD], 0xCD);
    assert!(host.live_config().vt369_bios_path.is_empty());
}

#[test]
#[ignore = "requires freem's colortest-vt32_onebus.nes (VT32_COLORTEST_ROM)"]
fn vt32_colortest_release_pixels() {
    let path = std::env::var_os("VT32_COLORTEST_ROM").expect("set VT32_COLORTEST_ROM");
    let mut host = HostSession::new();
    host.load_bytes(&std::fs::read(path).unwrap(), "colortest-vt32_onebus.nes")
        .unwrap();
    for _ in 0..30 {
        host.step_frame().unwrap();
    }

    // Centers of the first four background and four sprite palette swatches.
    let frame = host.frame_view().unwrap();
    for (x, y, rgb) in [
        (52, 140, 0xFFFFFF),
        (52, 156, 0xFF0000),
        (52, 172, 0x00FF00),
        (52, 188, 0x0000FF),
        (188, 188, 0x00FFFF),
        (204, 188, 0xFF00FF),
        (220, 188, 0xFFFF00),
        (236, 188, 0x113355),
    ] {
        assert_eq!(
            frame.pixels[y * 256 + x],
            0xFF000000 | rgb,
            "swatch ({x}, {y})"
        );
    }
}
