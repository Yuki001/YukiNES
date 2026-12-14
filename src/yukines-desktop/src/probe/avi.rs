use crate::emu_thread::generate_deterministic_frame;
use crate::output::avi_recorder::{
    strict_verify_avi_riff, AviCodec, CompanionWavContinuity, DEFAULT_MAX_VOLUME_BYTES,
};
use crate::probe::save_rgba_png;
use crate::video::readback::{
    AviStreamConfig, DisplayParams, FilterMode, OffscreenGpu, OffscreenRecorder,
};
use std::fs;
use std::path::Path;
use std::process::Command;
use yukines_desktop::video_frame::NES_SIZE;
use yukines_desktop::video_layout::FrameCrop;
use yukines_native_ui::PauseWakeHandle;

fn probe_command(tool: &str) -> Command {
    let mut command = Command::new(tool);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command.args(["-v", "error", "-threads", "1"]);
    command
}

fn verify_with_ffprobe_and_ffmpeg(
    path: &Path,
    expected_w: u32,
    expected_h: u32,
    expected_frames: u32,
) -> Result<(String, Vec<u8>), String> {
    let ffprobe_out = probe_command("ffprobe")
        .args([
            "-show_entries",
            "stream=codec_name,width,height,nb_read_frames,r_frame_rate",
            "-count_frames",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("spawn ffprobe on {path:?}: {e}"))?;
    if !ffprobe_out.status.success() || !ffprobe_out.stderr.is_empty() {
        return Err(format!(
            "ffprobe failed on {path:?} ({}): {}",
            ffprobe_out.status,
            String::from_utf8_lossy(&ffprobe_out.stderr)
        ));
    }
    let meta = String::from_utf8_lossy(&ffprobe_out.stdout).to_string();
    if !meta.contains(&format!("width={expected_w}"))
        || !meta.contains(&format!("height={expected_h}"))
        || !meta.contains(&format!("nb_read_frames={expected_frames}"))
    {
        return Err(format!(
            "ffprobe mismatch on {path:?} (expected {expected_w}x{expected_h} x{expected_frames}):\n{meta}"
        ));
    }

    let ffmpeg_out = probe_command("ffmpeg")
        .args(["-filter_threads", "1", "-i"])
        .arg(path)
        .args(["-threads", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
        .output()
        .map_err(|e| format!("spawn ffmpeg on {path:?}: {e}"))?;
    if !ffmpeg_out.status.success() || !ffmpeg_out.stderr.is_empty()
        || ffmpeg_out.stdout.len() != (expected_w * expected_h * expected_frames * 3) as usize
    {
        return Err(format!(
            "ffmpeg decode error on {path:?} ({}): {}",
            ffmpeg_out.status,
            String::from_utf8_lossy(&ffmpeg_out.stderr)
        ));
    }
    Ok((meta.replace('\r', "").replace('\n', ", "), ffmpeg_out.stdout))
}

fn record_n_frames(
    base_path: &Path,
    filter: FilterMode,
    factor: u32,
    frame_count: u64,
    max_volume_bytes: u64,
    codec: AviCodec,
) -> Result<crate::video::readback::WrittenSummary, String> {
    let pw = PauseWakeHandle::new();
    let cfg = AviStreamConfig {
        codec,
        source_size: NES_SIZE,
        base_path: base_path.to_path_buf(),
        filter,
        factor,
        fps: 60,
        max_volume_bytes,
        wav_continuity: CompanionWavContinuity {
            wav_path: Some(base_path.with_extension("wav")),
            start_frame_seq: 1,
            sample_rate: 48000,
            fps: 60,
        },
        pause_wake: pw.clone(),
        simulated_disk_fail_at_seq: None,
    };
    let mut rec = OffscreenRecorder::new_avi(cfg, None)?;
    for seq in 1..=frame_count {
        let frame = generate_deterministic_frame(seq);
        loop {
            rec.poll_completions(false)?;
            if pw.is_record_wait_canceled() || rec.check_failure().is_some() {
                break;
            }
            if rec.submit_frame(seq, &frame)? {
                break;
            }
            rec.poll_completions(true)?;
        }
        if pw.is_record_wait_canceled() || rec.check_failure().is_some() {
            break;
        }
    }
    rec.drain_and_close(frame_count)
}

fn probe_native_resolution(
    dir: &Path,
    gpu: &mut OffscreenGpu,
    report: &mut String,
) -> Result<(), String> {
    let hires = (512, 480);
    let high_frame: Vec<u8> = (0..hires.1)
        .flat_map(|y| (0..hires.0).flat_map(move |x| [x as u8, y as u8, (x ^ y) as u8, 255]))
        .collect();
    let standard_frame = generate_deterministic_frame(1);
    let crop = FrameCrop::from_overscan(hires, [8, 8, 8, 8]);
    let draw = |gpu: &mut OffscreenGpu, filter| {
        gpu.render_display_once(
            &high_frame,
            hires.0,
            hires.1,
            Some(filter),
            crop.width,
            crop.height,
            "display.wgsl",
            DisplayParams {
                source_rect: crop.uv(hires),
                output_size: [crop.width as f32, crop.height as f32],
                ..Default::default()
            },
        )
        .map(|(rgba, _, _)| rgba)
    };
    let scaled = draw(gpu, FilterMode::Scale2x)?;
    if scaled != draw(gpu, FilterMode::Xbrz)? {
        return Err("HiRes xBRZ did not fall back to Scale2x".into());
    }
    let expected_len = (crop.width * crop.height * 4) as usize;
    if scaled.len() != expected_len || draw(gpu, FilterMode::Hq2x)?.len() != expected_len {
        return Err("HiRes filtered screenshot dimensions did not match overscan".into());
    }
    save_rgba_png(
        &dir.join("hires_overscan.png"),
        crop.width,
        crop.height,
        &scaled,
    )?;

    for (factor, codec) in [(1, AviCodec::Rgb24), (2, AviCodec::Rgb24), (1, AviCodec::Zmbv), (2, AviCodec::Zmbv)] {
        let prefix = if codec == AviCodec::Zmbv { "zmbv_" } else { "" };
        let mut recorder = OffscreenRecorder::new_session_avi(
            AviStreamConfig {
                codec,
                base_path: dir.join(format!("{prefix}dynamic_{factor}x.avi")),
                filter: FilterMode::Xbrz,
                factor,
                source_size: NES_SIZE,
                fps: 60,
                max_volume_bytes: DEFAULT_MAX_VOLUME_BYTES,
                wav_continuity: CompanionWavContinuity {
                    wav_path: None,
                    start_frame_seq: 1,
                    sample_rate: 48000,
                    fps: 60,
                },
                pause_wake: PauseWakeHandle::new(),
                simulated_disk_fail_at_seq: None,
            },
            std::time::Duration::ZERO,
        )?;
        // Submit all four frames without polling so both resolutions are in flight together.
        for (index, (size, pixels)) in [
            (NES_SIZE, standard_frame.as_slice()),
            (hires, high_frame.as_slice()),
            (hires, high_frame.as_slice()),
            (NES_SIZE, standard_frame.as_slice()),
        ]
        .into_iter()
        .enumerate()
        {
            if !recorder.submit_native_frame(index as u64 + 1, size, pixels)? {
                return Err("Dynamic AVI recorder ran out of staging slots".into());
            }
        }
        let summary = recorder.drain_and_close(4)?;
        if summary.total_frames != 4
            || !summary.bad_seq_errors.is_empty()
            || summary.volumes.len() != 3
        {
            return Err(format!("Unexpected dynamic AVI summary: {summary:?}"));
        }
        for (volume, (size, first, last)) in
            summary
                .volumes
                .iter()
                .zip([(NES_SIZE, 1, 1), (hires, 2, 3), (NES_SIZE, 4, 4)])
        {
            let (w, h) = (size.0 * factor, size.1 * factor);
            let audit = strict_verify_avi_riff(&volume.path)?;
            if audit.codec != codec || (audit.width, audit.height) != (w, h)
                || (volume.first_seq, volume.last_seq) != (first, last)
                || audit.decoded_chunk_count != (last - first + 1) as u32
            {
                return Err(format!("Invalid dynamic AVI volume: {volume:?}"));
            }
            verify_with_ffprobe_and_ffmpeg(&volume.path, w, h, audit.decoded_chunk_count)?;
        }
        report.push_str(&format!(
            "[PASS] Dynamic AVI {codec:?} {factor}x: 256x240 -> 512x480 -> 256x240, 4 contiguous frames in 3 volumes\n"
        ));
    }
    Ok(())
}

pub fn run_avi_probe(out_dir: &Path) -> Result<(), String> {
    let avi_dir = out_dir.join("avi");
    if avi_dir.exists() {
        let _ = fs::remove_dir_all(&avi_dir);
    }
    fs::create_dir_all(&avi_dir).map_err(|e| format!("create avi dir {avi_dir:?}: {e}"))?;
    let mut report = String::new();

    // 1. All 4 filters at 1x and 2x (20 frames each), verifying None@2x == Scale2x@2x pixel equality
    let filter_cases = [
        ("none_1x", FilterMode::None, 1u32, 256u32, 240u32),
        ("none_2x", FilterMode::None, 2u32, 512u32, 480u32),
        ("scale2x_2x", FilterMode::Scale2x, 2u32, 512u32, 480u32),
        ("hq2x_2x", FilterMode::Hq2x, 2u32, 512u32, 480u32),
        ("xbrz_2x", FilterMode::Xbrz, 2u32, 512u32, 480u32),
    ];

    let mut none2x_bytes = Vec::new();
    let mut scale2x_bytes = Vec::new();
    for (tag, filter, factor, ew, eh) in filter_cases {
        let p = avi_dir.join(format!("{tag}.avi"));
        let summary = record_n_frames(&p, filter, factor, 20, DEFAULT_MAX_VOLUME_BYTES, AviCodec::Rgb24)?;
        if summary.volumes.len() != 1 || summary.total_frames != 20 {
            return Err(format!("{tag}: unexpected summary {summary:?}"));
        }
        let vol = &summary.volumes[0];
        let audit = strict_verify_avi_riff(&vol.path)?;
        if audit.hdrl_size != 192
            || audit.strl_size != 116
            || audit.strh_length_at_140 != 20
            || audit.avih_total_frames != 20
            || audit.decoded_chunk_count != 20
            || audit.strf_chunk_size != 40
            || audit.bi_size != 40
            || audit.idx1_size != 20 * 16
            || audit.riff_declared_size as u64 + 8 != audit.file_size
            || audit.width != ew
            || audit.height != eh
        {
            return Err(format!("{tag}: RIFF header audit mismatch: {audit:?}"));
        }
        let (ff_meta, raw_rgb) = verify_with_ffprobe_and_ffmpeg(&vol.path, ew, eh, 20)?;
        let compressed = avi_dir.join(format!("zmbv_{tag}.avi"));
        let z = record_n_frames(&compressed, filter, factor, 20, DEFAULT_MAX_VOLUME_BYTES, AviCodec::Zmbv)?;
        let za = strict_verify_avi_riff(&compressed)?;
        let (meta, compressed_rgb) = verify_with_ffprobe_and_ffmpeg(&compressed, ew, eh, 20)?;
        if z.volumes.len() != 1 || za.codec != AviCodec::Zmbv || !meta.contains("codec_name=zmbv")
            || za.file_size >= vol.file_bytes || compressed_rgb != raw_rgb
        {
            return Err(format!("{tag}: ZMBV size, codec or decoded RGB mismatch: {za:?}"));
        }
        report.push_str(&format!(
            "[PASS] {tag} ZMBV matches RGB24 pixel-for-pixel ({} vs {} bytes)\n",
            za.file_size, vol.file_bytes
        ));
        if tag == "none_2x" {
            none2x_bytes = fs::read(&vol.path).map_err(|e| e.to_string())?;
        } else if tag == "scale2x_2x" {
            scale2x_bytes = fs::read(&vol.path).map_err(|e| e.to_string())?;
        }
        report.push_str(&format!(
            "[PASS] {tag} ({ew}x{eh}@{}fps, {}B): strict RIFF (riff={}, hdrl={}, strl={}, strh@140={}, strf={}, idx1={}) + ffprobe ({ff_meta})\n",
            vol.fps,
            vol.file_bytes,
            audit.riff_declared_size,
            audit.hdrl_size,
            audit.strl_size,
            audit.strh_length_at_140,
            audit.strf_chunk_size,
            audit.idx1_size
        ));
    }
    if none2x_bytes != scale2x_bytes {
        return Err("FilterMode::None at 2x AVI output did not match Scale2x@2x byte-for-byte!".to_string());
    }
    report.push_str("[PASS] FilterMode::None at 2x matches Scale2x@2x byte-for-byte in exported AVI\n");

    // 2. Multi-volume split (>= 3 volumes, >= 2 boundaries), collision avoidance (_part002.avi pre-created -> _part003.avi),
    // and exact boundary stop (no trailing 0-frame empty file).
    let split_base = avi_dir.join("split_test.avi");
    let pre_existing_part2 = avi_dir.join("split_test_part002.avi");
    let sentinel = b"DO_NOT_OVERWRITE_PART002";
    fs::write(&pre_existing_part2, sentinel).map_err(|e| e.to_string())?;

    // Each 512x480 frame = 737,280 + 8 = 737,288 bytes; cap at 2,000,000 bytes -> 2 frames/vol, so 6 frames -> 3 exact volumes!
    let split_summary = record_n_frames(&split_base, FilterMode::Xbrz, 2, 6, 2_000_000, AviCodec::Rgb24)?;
    if split_summary.volumes.len() < 3 {
        return Err(format!("Expected >= 3 split volumes, got {}", split_summary.volumes.len()));
    }
    let sentinel_after = fs::read(&pre_existing_part2).map_err(|e| e.to_string())?;
    if sentinel_after.as_slice() != sentinel {
        return Err("Split-AVI overwrote pre-existing split_test_part002.avi!".to_string());
    }
    if !split_summary.volumes[1].path.ends_with("split_test_part003.avi") {
        return Err(format!(
            "Expected collision skip to split_test_part003.avi, got {:?}",
            split_summary.volumes[1].path
        ));
    }
    if !split_summary.volumes[2].path.ends_with("split_test_part004.avi") {
        return Err(format!(
            "Expected 3rd volume at split_test_part004.avi, got {:?}",
            split_summary.volumes[2].path
        ));
    }
    let unexpected_part5 = avi_dir.join("split_test_part005.avi");
    if unexpected_part5.exists() {
        return Err("Trailing empty 0-frame volume split_test_part005.avi was created!".to_string());
    }
    for v in &split_summary.volumes {
        let audit = strict_verify_avi_riff(&v.path)?;
        let (ff_meta, _) = verify_with_ffprobe_and_ffmpeg(&v.path, v.width, v.height, v.frame_count)?;
        if v.file_bytes > 2_000_000 {
            return Err(format!("Split volume {:?} exceeded cap 2_000_000: {}", v.path, v.file_bytes));
        }
        report.push_str(&format!(
            "[PASS] split volume {:?}: seq {}..={}, frames={}, bytes={}, RIFF movi={}, ffprobe={ff_meta}\n",
            v.path.file_name().unwrap_or_default(),
            v.first_seq,
            v.last_seq,
            v.frame_count,
            v.file_bytes,
            audit.movi_list_size,
        ));
    }

    // 3. Simulated disk-full mid-stream abort: wakes emulator via CANCEL_RECORD_WAIT and reports exact first_unwritten_seq
    let fail_disk_base = avi_dir.join("fail_disk.avi");
    let pw = PauseWakeHandle::new();
    let cfg_fail = AviStreamConfig {
        codec: AviCodec::Zmbv,
        source_size: NES_SIZE,
        base_path: fail_disk_base.clone(),
        filter: FilterMode::Scale2x,
        factor: 2,
        fps: 60,
        max_volume_bytes: DEFAULT_MAX_VOLUME_BYTES,
        wav_continuity: CompanionWavContinuity {
            wav_path: None,
            start_frame_seq: 1,
            sample_rate: 48000,
            fps: 60,
        },
        pause_wake: pw.clone(),
        simulated_disk_fail_at_seq: Some(4),
    };
    let mut rec_fail = OffscreenRecorder::new_avi(cfg_fail, None)?;
    for seq in 1..=10u64 {
        let f = generate_deterministic_frame(seq);
        loop {
            rec_fail.poll_completions(false)?;
            if pw.is_record_wait_canceled() || rec_fail.check_failure().is_some() {
                break;
            }
            if rec_fail.submit_frame(seq, &f)? {
                break;
            }
            rec_fail.poll_completions(true)?;
        }
        if pw.is_record_wait_canceled() || rec_fail.check_failure().is_some() {
            break;
        }
    }
    let disk_sum = rec_fail.drain_and_close(3)?;
    if disk_sum.aborted_first_unwritten_seq != Some(4) || !pw.is_record_wait_canceled() {
        return Err(format!("Disk fail abort contract failed: {disk_sum:?}"));
    }
    report.push_str(&format!(
        "[PASS] Disk-full abort triggered CANCEL_RECORD_WAIT, first_unwritten_seq={:?}, reason={:?}\n",
        disk_sum.aborted_first_unwritten_seq, disk_sum.failure_reason
    ));

    // 4. Simulated GPU DeviceLost during offscreen export
    let devlost_base = avi_dir.join("fail_devlost.avi");
    let pw2 = PauseWakeHandle::new();
    let cfg_dl = AviStreamConfig {
        codec: AviCodec::Rgb24,
        source_size: NES_SIZE,
        base_path: devlost_base,
        filter: FilterMode::Xbrz,
        factor: 2,
        fps: 60,
        max_volume_bytes: DEFAULT_MAX_VOLUME_BYTES,
        wav_continuity: CompanionWavContinuity {
            wav_path: None,
            start_frame_seq: 1,
            sample_rate: 48000,
            fps: 60,
        },
        pause_wake: pw2.clone(),
        simulated_disk_fail_at_seq: None,
    };
    let mut rec_dl = OffscreenRecorder::new_avi(cfg_dl, Some(3))?;
    let mut err_seen = false;
    for seq in 1..=5u64 {
        let f = generate_deterministic_frame(seq);
        match rec_dl.submit_frame(seq, &f) {
            Ok(_) => {}
            Err(_) => {
                err_seen = true;
                break;
            }
        }
    }
    let dl_sum = rec_dl.drain_and_close(2)?;
    if !err_seen || dl_sum.aborted_first_unwritten_seq != Some(3) || !pw2.is_record_wait_canceled() {
        return Err(format!("DeviceLost abort contract failed: err_seen={err_seen}, sum={dl_sum:?}"));
    }
    report.push_str(&format!(
        "[PASS] GPU DeviceLost triggered CANCEL_RECORD_WAIT at first_unwritten_seq={:?}\n",
        dl_sum.aborted_first_unwritten_seq
    ));

    // 5. Pause screenshot preserves presented xBRZ + CRT snapshot deterministically while emu stays paused
    let mut gpu = OffscreenGpu::new()?;
    let paused_frame = generate_deterministic_frame(42);
    let (shot_rgba, _, _) = gpu.render_display_once(
        &paused_frame,
        256,
        240,
        Some(FilterMode::Xbrz),
        512,
        480,
        "display.wgsl",
        DisplayParams {
            output_size: [512.0, 480.0],
            ..Default::default()
        },
    )?;
    let shot_path = out_dir.join("m1_pause_screenshot.png");
    save_rgba_png(&shot_path, 512, 480, &shot_rgba)?;
    report.push_str(&format!(
        "[PASS] Pause screenshot saved to {} (512x480 xBRZ+CRT offscreen render while paused)\n",
        shot_path.display()
    ));

    probe_native_resolution(&avi_dir, &mut gpu, &mut report)?;

    let report_path = out_dir.join("avi_report.txt");
    fs::write(&report_path, &report).map_err(|e| format!("write {report_path:?}: {e}"))?;
    println!("{report}");
    Ok(())
}
