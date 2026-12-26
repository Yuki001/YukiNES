use flate2::{Decompress, FlushDecompress};
use std::fs;
use std::path::Path;
use yukines_desktop::avi_recorder::{
    strict_verify_avi_riff, AviCodec, SplitAviRecorder, StandardAviWriter,
};
use yukines_desktop::config::ConfigStore;
use yukines_desktop::native_ui::{h264, vfw, DialogValue};
use yukines_desktop::ui::settings::{ids, SettingsState};
use yukines_desktop::wav_writer::AudioFormat;
use yukines_tests::TempDirGuard;

fn recorder(path: &Path, cap: u64) -> SplitAviRecorder {
    SplitAviRecorder::new(path, 35, 33, 2, cap).unwrap()
}

fn packets(bytes: &[u8]) -> Vec<&[u8]> {
    let mut pos = 224;
    let mut frames = Vec::new();
    while &bytes[pos..pos + 4] == b"00dc" {
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        frames.push(&bytes[pos + 8..pos + 8 + len]);
        pos += 8 + len.next_multiple_of(2);
    }
    assert_eq!(&bytes[pos..pos + 4], b"idx1");
    frames
}

fn inflate(stream: &mut Decompress, packet: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(8192);
    let start = stream.total_in();
    stream
        .decompress_vec(packet, &mut raw, FlushDecompress::Sync)
        .unwrap();
    assert_eq!(stream.total_in() - start, packet.len() as u64);
    raw
}

#[test]
fn zmbv_keyframes_motion_and_partial_xor_blocks() {
    let dir = TempDirGuard::new("zmbv");
    let path = dir.join("blocks.avi");
    let mut rec = recorder(&path, u64::MAX);
    let mut rgba: Vec<u8> = (0..33)
        .flat_map(|y| (0..35).flat_map(move |x| [x, y, 42, 255]))
        .collect();
    let mut bgrx: Vec<u8> = rgba
        .chunks_exact(4)
        .flat_map(|p| [p[2], p[1], p[0], 0])
        .collect();
    rec.write_frame(1, (35, 33), &rgba).unwrap();
    rec.write_frame(2, (35, 33), &rgba).unwrap();
    // The bottom-right block is only 3 x 1 pixels.
    let last = rgba.len() - 4;
    rgba[last] ^= 77;
    bgrx[last + 2] ^= 77;
    rec.write_frame(3, (35, 33), &rgba).unwrap();
    for row in rgba.chunks_exact_mut(35 * 4) {
        row.rotate_right(4);
    }
    rec.write_frame(4, (35, 33), &rgba).unwrap();
    for row in rgba.chunks_exact_mut(35 * 4) {
        row.rotate_left(4);
    }
    rec.write_frame(5, (35, 33), &rgba).unwrap();
    rec.finish().unwrap();
    let audit = strict_verify_avi_riff(&path).unwrap();
    assert_eq!(audit.codec, AviCodec::Zmbv);
    let bytes = fs::read(&path).unwrap();
    let p = packets(&bytes);
    assert_eq!(p.len(), 5);
    assert_eq!(&p[0][..7], &[1, 0, 1, 1, 8, 16, 16]);
    let mut stream = Decompress::new(true);
    let mut first = bgrx.clone();
    first[last + 2] ^= 77;
    assert_eq!(inflate(&mut stream, &p[0][7..]), first);
    assert_eq!(inflate(&mut stream, &p[1][1..]), [0; 20]);
    let mut delta = [0; 32];
    delta[16] = 1;
    delta[30] = 77;
    assert_eq!(inflate(&mut stream, &p[2][1..]), delta);
    let scroll = inflate(&mut stream, &p[3][1..]);
    assert_eq!(&scroll[2..4], &[0xfe, 0]); // dx = -1
    assert_eq!(&p[4][..7], &p[0][..7]);
    assert_eq!(inflate(&mut Decompress::new(true), &p[4][7..]), bgrx);
}

#[test]
fn compressed_split_uses_actual_padded_lengths_and_restarts_the_stream() {
    let dir = TempDirGuard::new("zmbv_split");
    let rgba = vec![55; 35 * 33 * 4];
    let mut baseline = recorder(&dir.join("base.avi"), u64::MAX);
    for i in 1..=3 {
        baseline.write_frame(i, (35, 33), &rgba).unwrap();
    }
    let cap = baseline.finish().unwrap()[0].file_bytes;
    assert!(cap < 35 * 33 * 3);
    let mut rec = recorder(&dir.join("split.avi"), cap);
    for i in 1..=6 {
        rec.write_frame(i, (35, 33), &rgba).unwrap();
    }
    rec.write_frame(7, (8, 8), &[1; 8 * 8 * 4]).unwrap();
    let volumes = rec.finish().unwrap();
    assert_eq!(volumes.len(), 3);
    for (volume, range) in volumes.iter().zip([(1, 3), (4, 6), (7, 7)]) {
        assert_eq!((volume.first_seq, volume.last_seq), range);
        let audit = strict_verify_avi_riff(&volume.path).unwrap();
        assert_eq!(audit.codec, AviCodec::Zmbv);
        let bytes = fs::read(&volume.path).unwrap();
        let p = packets(&bytes);
        let key = inflate(&mut Decompress::new(true), &p[0][7..]);
        if volume.width == 35 {
            assert_eq!(volume.file_bytes, cap);
            assert_eq!(key, [55, 55, 55, 0].repeat(35 * 33));
        } else {
            assert_eq!(key, [1, 1, 1, 0].repeat(8 * 8));
        }
    }
}

#[test]
fn avi_codec_settings_default_to_the_first_platform_choice_and_preserve_saved_codecs() {
    let dir = TempDirGuard::new("avi_codec");
    let mut store = ConfigStore::open(dir.path().into());
    let default = if cfg!(windows) {
        AviCodec::Vfw(None)
    } else if cfg!(target_os = "macos") {
        AviCodec::H264
    } else {
        AviCodec::Zmbv
    };
    assert_eq!(AviCodec::from_config(&store.values), default);
    store.values.set("RecordCodec", "unknown");
    assert_eq!(AviCodec::from_config(&store.values), default);
    let zmbv = usize::from(default != AviCodec::Zmbv);
    let mut selected = 0;
    for (index, key, codec) in [
        (zmbv + 1, "RGB24", AviCodec::Rgb24),
        (zmbv, "ZMBV", AviCodec::Zmbv),
    ] {
        let mut settings =
            SettingsState::new_with_devices(&store.values, false, None, dir.path(), vec![]);
        assert_eq!(settings.model.index_at(ids::RECORD_CODEC, 99), selected);
        settings.apply_value(ids::RECORD_CODEC, DialogValue::Index(index));
        settings.apply().unwrap();
        store.values = settings.config;
        store.save().unwrap();
        store.retry();
        assert_eq!(store.values.text("RecordCodec", ""), key);
        assert_eq!(AviCodec::from_config(&store.values), codec);
        selected = index;
    }
    let reopened = SettingsState::new_with_devices(&store.values, false, None, dir.path(), vec![]);
    assert_eq!(reopened.model.index_at(ids::RECORD_CODEC, 99), zmbv);
}

#[test]
fn avi_vfw_setting_round_trips_only_when_the_native_chooser_is_available() {
    let dir = TempDirGuard::new("avi_vfw_codec");
    let mut store = ConfigStore::open(dir.path().into());
    store.values.set("RecordCodec", "vFw");
    let (key, codec) = if vfw::AVAILABLE {
        ("VFW", AviCodec::Vfw(None))
    } else if h264::AVAILABLE {
        ("VideoToolbox", AviCodec::H264)
    } else {
        ("ZMBV", AviCodec::Zmbv)
    };
    assert_eq!(AviCodec::from_config(&store.values), codec);
    let mut settings =
        SettingsState::new_with_devices(&store.values, false, None, dir.path(), vec![]);
    assert_eq!(settings.model.index_at(ids::RECORD_CODEC, 99), 0);
    settings.apply_value(ids::RECORD_CODEC, DialogValue::Index(1));
    settings.apply_value(ids::RECORD_CODEC, DialogValue::Index(0));
    settings.apply().unwrap();
    store.values = settings.config;
    store.save().unwrap();
    let saved = ConfigStore::open(dir.path().into());
    assert_eq!(saved.values.text("RecordCodec", ""), key);
    assert_eq!(AviCodec::from_config(&saved.values), codec);
}

#[test]
fn avi_videotoolbox_setting_is_native_only_and_round_trips() {
    assert_eq!(h264::AVAILABLE, cfg!(target_os = "macos"));
    let dir = TempDirGuard::new("avi_videotoolbox");
    let mut store = ConfigStore::open(dir.path().into());
    store.values.set("RecordCodec", "vIdEoToolBox");
    if !h264::AVAILABLE {
        assert_ne!(AviCodec::from_config(&store.values), AviCodec::H264);
        return;
    }
    assert_eq!(AviCodec::from_config(&store.values), AviCodec::H264);
    store.values.set("RecordCodec", "RGB24");
    let mut settings =
        SettingsState::new_with_devices(&store.values, false, None, dir.path(), vec![]);
    assert_eq!(settings.model.index_at(ids::RECORD_CODEC, 99), 2);
    settings.apply_value(ids::RECORD_CODEC, DialogValue::Index(0));
    settings.apply().unwrap();
    store.values = settings.config;
    store.save().unwrap();
    let saved = ConfigStore::open(dir.path().into());
    assert_eq!(saved.values.text("RecordCodec", ""), "VideoToolbox");
    assert_eq!(AviCodec::from_config(&saved.values), AviCodec::H264);
}

#[cfg(target_os = "macos")]
#[test]
fn avi_h264_starts_each_volume_with_parameter_sets_and_an_idr() {
    let dir = TempDirGuard::new("avi_h264");
    let path = dir.join("video.avi");
    let fps = 60.0988;
    let audio = AudioFormat { rate: 48_000, channels: 1 };
    let mut rec = SplitAviRecorder::with_codec(&path, 256, 240, fps, 1, Some(audio), AviCodec::H264)
        .unwrap();
    for seq in 1..=3 {
        let rgba = vec![seq as u8 * 70; 256 * 240 * 4];
        rec.write_frame_with_audio(seq, (256, 240), &rgba, &[seq as i16; 799], fps)
            .unwrap();
    }
    let volumes = rec.finish().unwrap();
    assert_eq!(volumes.len(), 3);
    for volume in volumes {
        let audit = strict_verify_avi_riff(&volume.path).unwrap();
        assert_eq!(audit.codec, AviCodec::H264);
        assert_eq!(audit.avih_total_frames, 1);
        assert_eq!(audit.audio_frames, 799);
        let mut data = fs::read(&volume.path).unwrap();
        assert_eq!(&data[128..132], &1_000_000u32.to_le_bytes());
        assert_eq!(&data[132..136], &60_098_800u32.to_le_bytes());
        let pos = audit.movi_start as usize;
        assert_eq!(&data[pos + 8..pos + 12], &[0, 0, 0, 1]);
        assert_eq!(data[pos + 12] & 31, 7);
        // Removing just the SPS must invalidate the indexed keyframe.
        data[pos + 12] = 6;
        fs::write(&volume.path, data).unwrap();
        assert!(strict_verify_avi_riff(&volume.path).is_err());
    }
}

#[test]
fn avi_encoder_failures_preserve_existing_files_and_remove_empty_parts() {
    let dir = TempDirGuard::new("avi_codec_failure");
    let path = dir.join("existing.avi");
    fs::write(&path, b"original").unwrap();
    assert!(StandardAviWriter::with_codec(&path, 8, 8, 60, AviCodec::Vfw(None)).is_err());
    assert!(StandardAviWriter::with_codec(&path, 255, 240, 60, AviCodec::H264).is_err());
    assert_eq!(fs::read(path).unwrap(), b"original");

    let path = dir.join("split.avi");
    let mut rec = SplitAviRecorder::new(&path, 8, 8, 60, u64::MAX).unwrap();
    rec.write_frame(1, (8, 8), &[0; 256]).unwrap();
    assert!(rec.write_frame(2, (16, 16), &[0; 256]).is_err());
    drop(rec);
    assert_eq!(strict_verify_avi_riff(&path).unwrap().avih_total_frames, 1);
    assert!(!dir.join("split_part002.avi").exists());
}

#[test]
fn explicit_rgb24_preserves_dib_padding_and_exact_size_prediction() {
    let dir = TempDirGuard::new("avi_rgb24");
    let path = dir.join("raw.avi");
    let mut writer = StandardAviWriter::with_codec(&path, 1, 2, 60, AviCodec::Rgb24).unwrap();
    let pixels = [255, 0, 0, 255, 0, 0, 255, 255];
    writer.write_rgba_top_down(&pixels).unwrap();
    let predicted = writer.predicted_total_bytes_after_next_frame();
    writer.write_rgba_top_down(&pixels).unwrap();
    assert_eq!(writer.finish().unwrap(), predicted);
    assert!(writer.write_rgba_top_down(&pixels).is_err());
    let audit = strict_verify_avi_riff(&path).unwrap();
    assert_eq!(audit.codec, AviCodec::Rgb24);
    let bytes = fs::read(&path).unwrap();
    assert_eq!(packets(&bytes)[0], &[255, 0, 0, 0, 0, 0, 255, 0]);
}

#[test]
fn avi_interleaves_complete_pcm_packets_and_keeps_the_fractional_video_clock() {
    let dir = TempDirGuard::new("avi_pcm");
    let fps = 39_375_000.0 / 655_171.0;
    for stereo in [false, true] {
        let format = AudioFormat::new(if stereo { 48_000 } else { 44_100 }, stereo);
        let path = dir.join(&format!("pcm-{}.avi", format.channels));
        let mut rec =
            SplitAviRecorder::with_codec(&path, 2, 2, fps, 4_000, Some(format), AviCodec::Rgb24)
                .unwrap();
        if stereo {
            assert!(rec
                .write_frame_with_audio(1, (2, 2), &[0; 16], &[1], fps)
                .is_err());
        }
        let mut expected = Vec::new();
        for seq in 1..=7 {
            let size = if seq < 4 { (2, 2) } else { (3, 2) };
            let end = (seq as f64 * f64::from(format.rate) / fps).round() as usize;
            let start = expected.len() / format.frames_to_bytes(1);
            let pcm: Vec<i16> = (start..end)
                .flat_map(|i| {
                    [i as i16, !(i as i16)]
                        .into_iter()
                        .take(format.channels.into())
                })
                .collect();
            rec.write_frame_with_audio(seq, size, &[33; 24], &pcm, fps)
                .unwrap();
            expected.extend(pcm.into_iter().flat_map(i16::to_le_bytes));
        }
        let volumes = rec.finish().unwrap();
        assert!(volumes.len() >= 4);
        let mut actual = Vec::new();
        for volume in volumes {
            let audit = strict_verify_avi_riff(&volume.path).unwrap();
            assert_eq!(audit.audio, Some(format));
            assert_eq!(audit.idx1_size, volume.frame_count * 32);
            assert!(audit.file_size <= 4_000);
            let mut data = fs::read(&volume.path).unwrap();
            let word = |pos| u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap());
            assert!((f64::from(word(132)) / f64::from(word(128)) - fps).abs() < 1e-6);
            let mut pos = audit.movi_start as usize;
            let start = actual.len();
            for _ in 0..volume.frame_count {
                assert_eq!(&data[pos..pos + 4], b"00dc");
                pos += 8 + word(pos + 4) as usize;
                assert_eq!(&data[pos..pos + 4], b"01wb");
                let len = word(pos + 4) as usize;
                actual.extend_from_slice(&data[pos + 8..pos + 8 + len]);
                pos += 8 + len;
            }
            assert_eq!(
                actual.len() - start,
                format.frames_to_bytes(audit.audio_frames as usize)
            );
            assert_eq!(&data[pos..pos + 4], b"idx1");
            data[pos + 8 + 16 + 8] ^= 1; // Corrupt just the audio offset.
            fs::write(&volume.path, data).unwrap();
            assert!(strict_verify_avi_riff(&volume.path).is_err());
        }
        assert_eq!(actual, expected);
    }
}

#[test]
fn avi_restarts_the_timebase_when_a_reset_changes_region() {
    let dir = TempDirGuard::new("avi_region");
    let mut rec = SplitAviRecorder::with_codec(
        &dir.join("region.avi"),
        2,
        2,
        60.0,
        u64::MAX,
        Some(AudioFormat::new(48_000, false)),
        AviCodec::Zmbv,
    )
    .unwrap();
    rec.write_frame_with_audio(1, (2, 2), &[0; 16], &[1; 800], 60.0)
        .unwrap();
    rec.write_frame_with_audio(2, (2, 2), &[0; 16], &[2; 960], 50.0)
        .unwrap();
    let volumes = rec.finish().unwrap();
    assert_eq!(volumes.len(), 2);
    for (v, fps) in volumes.iter().zip([60, 50]) {
        assert_eq!(v.fps, fps);
        let audit = strict_verify_avi_riff(&v.path).unwrap();
        assert_eq!(audit.audio_frames, 48_000 / fps);
    }
}
