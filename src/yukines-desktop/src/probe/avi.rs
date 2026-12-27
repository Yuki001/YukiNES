use crate::emu_thread::generate_deterministic_frame;
use crate::emu_thread::session_worker::SessionWorker;
use crate::output::avi_recorder::{
    strict_verify_avi_riff, AviCodec, RiffAudit, DEFAULT_MAX_VOLUME_BYTES,
};
use crate::probe::save_rgba_png;
use crate::recording;
use crate::video::readback::{
    AviStreamConfig, DisplayParams, OffscreenGpu, OffscreenRecorder,
};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};
use yukines_bridge::{tools::Palette, BootConfig, LiveConfig};
use yukines_desktop::config::Config;
use yukines_desktop::nsf_screen;
use yukines_desktop::video_frame::NES_SIZE;
use yukines_desktop::video_layout::FrameCrop;
use yukines_desktop::wav_writer::AudioFormat;
use yukines_native_ui::{h264, pause_bits, vfw, PauseWakeHandle};

const AUDIO: AudioFormat = AudioFormat { rate: 48_000, channels: 2 };
const SAMPLES_PER_FRAME: u32 = AUDIO.rate / 60;

// Independent channel values and a continuous ramp expose dropped or reordered packets.
fn probe_pcm(seq: u64) -> Vec<i16> {
    let start = (seq - 1) * u64::from(SAMPLES_PER_FRAME);
    (start..start + u64::from(SAMPLES_PER_FRAME))
        .flat_map(|i| [i as i16, !(i as i16)])
        .collect()
}

/// Extract one stream from a previously audited AVI, skipping interleaved packets and padding.
pub(crate) fn movi_packets<'a>(
    bytes: &'a [u8],
    audit: &RiffAudit,
    kind: &[u8; 4],
) -> Result<Vec<&'a [u8]>, String> {
    let start = audit.movi_start as usize;
    let end = start - 4 + audit.movi_list_size as usize;
    let mut data = bytes.get(start..end).ok_or("Truncated AVI movi list")?;
    let mut packets = Vec::new();
    while !data.is_empty() {
        let (header, rest) = data.split_first_chunk::<8>().ok_or("Truncated AVI chunk header")?;
        let len = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        data = rest.get(len.next_multiple_of(2)..).ok_or("Truncated AVI chunk")?;
        if &header[..4] == kind {
            packets.push(&rest[..len]);
        }
    }
    Ok(packets)
}

fn probe_command(tool: &str) -> Command {
    let mut command = yukines_native_ui::system::background_command(tool);
    command.args(["-v", "error", "-threads", "1"]);
    command
}

fn verify_with_ffprobe_and_ffmpeg(
    path: &Path,
    audit: &RiffAudit,
    first_seq: u64,
) -> Result<(String, Vec<u8>), String> {
    let (expected_w, expected_h) = (audit.width, audit.height);
    let expected_frames = audit.decoded_chunk_count;
    if audit.audio != Some(AUDIO) || audit.audio_frames != expected_frames * SAMPLES_PER_FRAME {
        return Err(format!("Unexpected audio format or sample count on {path:?}: {audit:?}"));
    }
    let ffprobe_out = probe_command("ffprobe")
        .args([
            "-select_streams", "v:0",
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
        || (audit.codec == AviCodec::H264 && !meta.lines().any(|line| line == "codec_name=h264"))
    {
        return Err(format!(
            "ffprobe mismatch on {path:?} (expected {expected_w}x{expected_h} x{expected_frames}):\n{meta}"
        ));
    }

    let ffmpeg_out = probe_command("ffmpeg")
        .args(["-filter_threads", "1", "-i"])
        .arg(path)
        // Count the decoder's actual output. Constant-rate conversion can
        // duplicate the only frame of a short MPEG-4 volume.
        .args(["-map", "0:v:0", "-threads", "1", "-fps_mode", "passthrough", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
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
    let audio = probe_command("ffmpeg")
        .arg("-i")
        .arg(path)
        .args(["-map", "0:a:0", "-f", "s16le", "-"])
        .output()
        .map_err(|e| format!("spawn ffmpeg for PCM on {path:?}: {e}"))?;
    let expected = (first_seq..first_seq + u64::from(expected_frames))
        .flat_map(probe_pcm)
        .flat_map(i16::to_le_bytes);
    if !audio.status.success() || !audio.stderr.is_empty() || !audio.stdout.iter().copied().eq(expected) {
        return Err(format!(
            "Decoded PCM mismatch on {path:?} starting at frame {first_seq} ({} bytes): {}",
            audio.stdout.len(),
            String::from_utf8_lossy(&audio.stderr)
        ));
    }
    Ok((meta.replace('\r', "").replace('\n', ", "), ffmpeg_out.stdout))
}

// The normal sequence marker is two pixels wide and cannot survive chroma
// subsampling. Use a changing block near the top to expose flips and channel swaps.
const MARKER_X: usize = 160;
const MARKER_Y: usize = 32;

fn h264_marker(seq: u64) -> [u8; 3] {
    match seq % 3 {
        0 => [210, 35, 35],
        1 => [35, 210, 35],
        _ => [35, 35, 210],
    }
}

fn verify_h264_markers(rgb: &[u8], factor: u32, first_seq: u64) -> Result<(), String> {
    let width = (NES_SIZE.0 * factor) as usize;
    let frame_bytes = width * (NES_SIZE.1 * factor) as usize * 3;
    let center = (MARKER_Y * width + MARKER_X) * factor as usize * 3;
    for (seq, frame) in (first_seq..).zip(rgb.chunks_exact(frame_bytes)) {
        let actual = &frame[center..center + 3];
        let expected = h264_marker(seq);
        if actual.iter().zip(expected).any(|(&a, b)| a.abs_diff(b) > 40) {
            return Err(format!("H.264 {factor}x frame {seq} marker: expected {expected:?}, got {actual:?}"));
        }
    }
    Ok(())
}

fn record_n_frames(
    base_path: &Path,
    factor: u32,
    frame_count: u64,
    max_volume_bytes: u64,
    codec: AviCodec,
) -> Result<crate::video::readback::WrittenSummary, String> {
    let mark_frames = codec == AviCodec::H264;
    let pw = PauseWakeHandle::new();
    let cfg = AviStreamConfig {
        codec,
        source_size: NES_SIZE,
        base_path: base_path.to_path_buf(),
        factor,
        fps: 60.0,
        max_volume_bytes,
        audio: Some(AUDIO),
        pause_wake: pw.clone(),
        simulated_disk_fail_at_seq: None,
    };
    let mut rec = OffscreenRecorder::new_avi(cfg, None)?;
    for seq in 1..=frame_count {
        let mut frame = generate_deterministic_frame(seq);
        if mark_frames {
            let color = h264_marker(seq);
            for row in frame.chunks_exact_mut(NES_SIZE.0 as usize * 4).skip(MARKER_Y - 16).take(32) {
                for pixel in row.chunks_exact_mut(4).skip(MARKER_X - 16).take(32) {
                    pixel[..3].copy_from_slice(&color);
                }
            }
        }
        loop {
            rec.poll_completions(false)?;
            if pw.is_record_wait_canceled() || rec.check_failure().is_some() {
                break;
            }
            if rec.submit_native_frame(seq, NES_SIZE, &frame, probe_pcm(seq), 60.0)? {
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

fn probe_system_encoder(
    dir: &Path,
    report: &mut String,
    codec: &AviCodec,
    label: &str,
    continuous: bool,
    expected_name: Option<&str>,
) -> Result<(), String> {
    let (prefix, expected) = match codec {
        AviCodec::H264 => ("h264", AviCodec::H264),
        AviCodec::Vfw(_) => ("vfw", AviCodec::Vfw(None)),
        _ => return Err(format!("Unexpected system encoder: {codec:?}")),
    };
    if continuous {
        const FRAMES: u64 = 120;
        for factor in [1, 2] {
            let path = dir.join(format!("{prefix}_continuous_{factor}x.avi"));
            let summary = record_n_frames(&path, factor, FRAMES, DEFAULT_MAX_VOLUME_BYTES, codec.clone())?;
            if summary.total_frames != FRAMES || summary.volumes.len() != 1
                || summary.failure_reason.is_some() || !summary.bad_seq_errors.is_empty()
                || !summary.bad_pixel_errors.is_empty()
            {
                return Err(format!("Incomplete {label} recording: {summary:?}"));
            }
            let audit = strict_verify_avi_riff(&path)?;
            let (meta, rgb) = verify_with_ffprobe_and_ffmpeg(&path, &audit, 1)?;
            if audit.decoded_chunk_count != FRAMES as u32 || audit.codec != expected
                || (audit.width, audit.height) != (NES_SIZE.0 * factor, NES_SIZE.1 * factor)
                || expected_name.is_some_and(|name| !meta.contains(&format!("codec_name={name},")))
            {
                return Err(format!("Unexpected {label} stream: {meta}"));
            }
            if expected == AviCodec::H264 {
                verify_h264_markers(&rgb, factor, 1)?;
            }
            report.push_str(&format!(
                "[PASS] {label} {factor}x: {FRAMES} decoded frames, byte-exact PCM, {} bytes, {meta}\n",
                summary.volumes[0].file_bytes,
            ));
        }
    }
    // Force re-encoding of a rejected packet as the next volume's first frame.
    let split = record_n_frames(&dir.join(format!("{prefix}_split.avi")), 1, 3, 1, codec.clone())?;
    if split.volumes.len() != 3 || split.total_frames != 3 {
        return Err(format!("{label} split failed: {split:?}"));
    }
    for (seq, volume) in (1..).zip(split.volumes) {
        let audit = strict_verify_avi_riff(&volume.path)?;
        if audit.codec != expected || audit.decoded_chunk_count != 1
            || (audit.width, audit.height) != NES_SIZE
            || (volume.first_seq, volume.last_seq) != (seq, seq)
        {
            return Err(format!("Unexpected {label} stream: {audit:?}"));
        }
        let (_, rgb) = verify_with_ffprobe_and_ffmpeg(&volume.path, &audit, seq)?;
        if expected == AviCodec::H264 {
            verify_h264_markers(&rgb, 1, seq)?;
        }
    }
    report.push_str(&format!("[PASS] {label}: three independently decoded keyframes with PCM\n"));
    Ok(())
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
    let (scaled, _, _) = gpu.render_display_once(
        &high_frame,
        hires.0,
        hires.1,
        crop.width,
        crop.height,
        "display.wgsl",
        DisplayParams {
            source_rect: crop.uv(hires),
            output_size: [crop.width as f32, crop.height as f32],
            ..Default::default()
        },
    )?;
    let expected_len = (crop.width * crop.height * 4) as usize;
    if scaled.len() != expected_len {
        return Err("HiRes screenshot dimensions did not match overscan".into());
    }
    save_rgba_png(
        &dir.join("hires_overscan.png"),
        crop.width,
        crop.height,
        &scaled,
    )?;

    let mut formats = vec![(1, AviCodec::Rgb24), (2, AviCodec::Rgb24), (1, AviCodec::Zmbv), (2, AviCodec::Zmbv)];
    if vfw::AVAILABLE {
        let requested = std::env::var("YUKINES_PROBE_VFW").ok();
        let handler = requested.as_deref().unwrap_or("MSVC");
        let fourcc = handler.as_bytes().try_into().map_err(|_| "Expected a four-byte VFW handler")?;
        let codec = AviCodec::Vfw(Some(vfw::Config::from_fourcc(fourcc)));
        let expected_name = match &fourcc.to_ascii_uppercase()[..] {
            b"X264" => Some("h264"),
            b"IYUV" | b"I420" => Some("rawvideo"),
            b"XVID" => Some("mpeg4"),
            b"MSVC" => Some("msvideo1"),
            b"LAGS" => Some("lagarith"),
            _ => None,
        };
        probe_system_encoder(dir, report, &codec, &format!("VFW {handler}"), requested.is_some(), expected_name)?;
        formats.push((1, codec));
    }
    if h264::AVAILABLE {
        probe_system_encoder(dir, report, &AviCodec::H264, "VideoToolbox H.264", true, None)?;
        formats.extend([(1, AviCodec::H264), (2, AviCodec::H264)]);
    }
    for (factor, codec) in formats {
        let (prefix, expected) = match &codec {
            AviCodec::Zmbv => ("zmbv_", AviCodec::Zmbv),
            AviCodec::Rgb24 => ("", AviCodec::Rgb24),
            AviCodec::Vfw(_) => ("vfw_", AviCodec::Vfw(None)),
            AviCodec::H264 => ("h264_", AviCodec::H264),
        };
        let mut recorder = OffscreenRecorder::new_session_avi(
            AviStreamConfig {
                codec,
                base_path: dir.join(format!("{prefix}dynamic_{factor}x.avi")),
                factor,
                source_size: NES_SIZE,
                fps: 60.0,
                max_volume_bytes: DEFAULT_MAX_VOLUME_BYTES,
                audio: Some(AUDIO),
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
            let seq = index as u64 + 1;
            if !recorder.submit_native_frame(seq, size, pixels, probe_pcm(seq), 60.0)? {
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
            if audit.codec != expected || (audit.width, audit.height) != (w, h)
                || (volume.first_seq, volume.last_seq) != (first, last)
                || audit.decoded_chunk_count != (last - first + 1) as u32
            {
                return Err(format!("Invalid dynamic AVI volume: {volume:?}"));
            }
            verify_with_ffprobe_and_ffmpeg(&volume.path, &audit, first)?;
        }
        report.push_str(&format!(
            "[PASS] Dynamic AVI {expected:?} {factor}x: 256x240 -> 512x480 -> 256x240, 4 frames and byte-exact PCM in 3 volumes\n"
        ));
    }
    Ok(())
}

fn probe_nsf_recording(dir: &Path, factor: u32) -> Result<(), String> {
    // Reuse the pulse fixture with distinct titles so a stale track is visible in the AVI.
    let pulse = super::slang_fixtures::nsf_file();
    let mut nsfe = b"NSFE".to_vec();
    let mut info = pulse[8..14].to_vec();
    info.extend([0, 0, 2, 0]);
    for (id, bytes) in [
        (b"INFO", info.as_slice()),
        (b"auth", b"Test Signals\0YukiNES\0"),
        (b"tlbl", b"Square Pulse\0Second Track\0"),
        (b"DATA", &pulse[128..]),
        (b"NEND", &[]),
    ] {
        nsfe.extend((bytes.len() as u32).to_le_bytes());
        nsfe.extend(id);
        nsfe.extend(bytes);
    }
    let source = dir.join("pulse.nsfe");
    fs::write(&source, nsfe).map_err(|e| e.to_string())?;
    let pause = PauseWakeHandle::new();
    pause.set_bits(pause_bits::USER);
    let worker = SessionWorker::start(pause, false, dir)?;
    worker.call(move |engine| {
        let mut live = LiveConfig { sample_rate: 48_000, stereo: true, ..Default::default() };
        let mut cfg = Config::default();
        cfg.set("EnableAudio", false);
        engine.configure_audio(&mut live, &cfg);
        engine.app.open(source, &BootConfig::default(), live, Palette::default(), false)?;
        engine.after_media_change()
    })?;
    let path = dir.join(format!("nsf_{factor}x.avi"));
    let mut rec = recording::start(&worker, path.clone(), factor, AviCodec::Rgb24, Duration::ZERO)?;
    // Fill the FFT window on track 1. Leave track 2 queued for the stop-time drain.
    for (limit, switch_track) in [(16, false), (17, true)] {
        worker.call(move |engine| {
            if switch_track {
                engine.app.host.nsf_select_song(2).map_err(|e| e.to_string())?;
                engine.app.refresh();
                engine.after_media_change()?;
            }
            engine.advance_limit = Some(limit);
            Ok(())
        })?;
        worker.pause.clear_bits(pause_bits::USER);
        let start = Instant::now();
        while !worker.pause.is_paused() || (!switch_track && worker.queue.len_and_ninth().0 != 0) {
            if !switch_track {
                recording::pump(&worker, &mut rec)?;
            }
            if start.elapsed() > Duration::from_secs(5) {
                return Err(format!("NSF {factor}x recording timed out before frame {limit}"));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    let (last, summary) = recording::finish(&worker, rec)?;
    if last != 17 || summary.total_frames != last || summary.volumes.len() != 1
        || summary.failure_reason.is_some() || !summary.bad_seq_errors.is_empty()
    {
        return Err(format!("Incomplete NSF {factor}x recording: {summary:?}"));
    }
    let audit = strict_verify_avi_riff(&path)?;
    let (w, h) = (NES_SIZE.0 * factor, NES_SIZE.1 * factor);
    if (audit.width, audit.height) != (w, h) || audit.codec != AviCodec::Rgb24
        || audit.decoded_chunk_count != 17 || audit.audio != Some(AUDIO)
    {
        return Err(format!("Invalid NSF {factor}x stream: {audit:?}"));
    }
    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
    let pcm = movi_packets(&bytes, &audit, b"01wb")?;
    if pcm.len() != 17 || pcm.iter().any(|packet| packet.iter().all(|&b| b == 0)) {
        return Err(format!("Missing pulse audio in NSF {factor}x recording"));
    }
    // RGB24 rows are bottom-up BGR, with no padding at either supported width.
    let video = movi_packets(&bytes, &audit, b"00dc")?;
    let stride = w as usize * 3;
    if video.len() != 17 || video.iter().any(|frame| frame.len() != stride * h as usize) {
        return Err(format!("Invalid RGB24 packets in NSF {factor}x recording"));
    }
    let (left, top, width, _) = nsf_screen::graph_rect();
    let bars = nsf_screen::bars();
    let row = |y: i32| (h - y as u32 * factor) as usize * stride;
    let graph = row(bars.y_base)..row(bars.y_base - bars.max_height);
    // Look for red and green rising together after FFT warm-up. Static labels
    // and a monochrome green spectrum cannot satisfy this check.
    let column = |x: i32| (x as u32 * factor * 3) as usize;
    // The fixture only drives SQ1. Verify individual voice meters independently
    // of the FFT, including the inactive second pulse and triangle DAC.
    let meters = nsf_screen::MeterLayout::new(0);
    for slot in 0..5 {
        let y = meters.origin(slot).1 + nsf_screen::MeterLayout::HEIGHT / 2;
        for segment in 0..15 {
            let x = meters.bar_x(slot) + segment * meters.step;
            let offset = row(y) + column(x);
            let lit = video[15][offset..offset + 3].iter().any(|&v| v > 145);
            if lit != (slot == 0) {
                return Err(format!("NSF {factor}x AVI meter {slot} segment {segment} mismatch"));
            }
        }
    }
    let colored = graph.clone().step_by(stride).any(|offset| {
        let span = offset + column(left)..offset + column(left + width);
        let silent = video[0][span.clone()].chunks_exact(3);
        let active = video[15][span].chunks_exact(3);
        silent.zip(active).any(|(off, on)| {
            on[2] > 96 && on[1] > 96
                && on[2].saturating_sub(off[2]) > 64 && on[1].saturating_sub(off[1]) > 64
        })
    });
    if !colored {
        return Err(format!("NSF {factor}x AVI has no live multicolor spectrum"));
    }
    let header = |i: usize| &video[i][row(top)..];
    // Both titles need distinct bright strokes. A blank last frame must fail too.
    let brightened = |a: &[u8], b: &[u8]| {
        a.iter().zip(b).filter(|(x, y)| y.saturating_sub(**x) > 64).count()
    };
    if brightened(&video[0][graph.clone()], &video[15][graph]) < 12
        || brightened(header(15), header(16)) < 100
        || brightened(header(16), header(15)) < 100
    {
        return Err(format!("NSF {factor}x AVI lost the live spectrum or track change"));
    }
    // A nearest-neighbour upscale of the 1× player would duplicate every pixel pair.
    if factor == 2 && !header(15).chunks_exact(6).any(|pair| pair[1].abs_diff(pair[4]) > 64) {
        return Err("NSF 2x AVI has no high-resolution text detail".into());
    }
    let rgba: Vec<_> = video[15].chunks_exact(stride).rev()
        .flat_map(|row| row.chunks_exact(3).flat_map(|bgr| [bgr[2], bgr[1], bgr[0], 255]))
        .collect();
    save_rgba_png(&path.with_extension("png"), w, h, &rgba)
}

pub fn run_avi_probe(
    out_dir: &Path,
    cases: &mut yukines_desktop::probe_report::Cases,
) -> Result<(), String> {
    let avi_dir = out_dir.join("avi");
    if avi_dir.exists() {
        let _ = fs::remove_dir_all(&avi_dir);
    }
    fs::create_dir_all(&avi_dir).map_err(|e| format!("create avi dir {avi_dir:?}: {e}"))?;
    let mut report = String::new();

    // 1. 1x and 2x AVI (20 frames each), verifying RGB24 and ZMBV match pixel-for-pixel
    let scale_cases = [
        ("native_1x", 1u32, 256u32, 240u32),
        ("scaled_2x", 2u32, 512u32, 480u32),
    ];

    for (tag, factor, ew, eh) in scale_cases {
        let p = avi_dir.join(format!("{tag}.avi"));
        let summary = record_n_frames(&p, factor, 20, DEFAULT_MAX_VOLUME_BYTES, AviCodec::Rgb24)?;
        if summary.volumes.len() != 1 || summary.total_frames != 20 {
            return Err(format!("{tag}: unexpected summary {summary:?}"));
        }
        let vol = &summary.volumes[0];
        let audit = strict_verify_avi_riff(&vol.path)?;
        if audit.hdrl_size != 292
            || audit.strl_size != 116
            || audit.strh_length_at_140 != 20
            || audit.avih_total_frames != 20
            || audit.decoded_chunk_count != 20
            || audit.strf_chunk_size != 40
            || audit.bi_size != 40
            || audit.idx1_size != 20 * 2 * 16
            || audit.riff_declared_size as u64 + 8 != audit.file_size
            || audit.width != ew
            || audit.height != eh
        {
            return Err(format!("{tag}: RIFF header audit mismatch: {audit:?}"));
        }
        let (ff_meta, raw_rgb) = verify_with_ffprobe_and_ffmpeg(&vol.path, &audit, 1)?;
        let compressed = avi_dir.join(format!("zmbv_{tag}.avi"));
        let z = record_n_frames(&compressed, factor, 20, DEFAULT_MAX_VOLUME_BYTES, AviCodec::Zmbv)?;
        let za = strict_verify_avi_riff(&compressed)?;
        let (meta, compressed_rgb) = verify_with_ffprobe_and_ffmpeg(&compressed, &za, 1)?;
        if z.volumes.len() != 1 || za.codec != AviCodec::Zmbv || !meta.contains("codec_name=zmbv")
            || (za.width, za.height, za.decoded_chunk_count) != (ew, eh, 20)
            || za.file_size >= vol.file_bytes || compressed_rgb != raw_rgb
        {
            return Err(format!("{tag}: ZMBV size, codec or decoded RGB mismatch: {za:?}"));
        }
        report.push_str(&format!(
            "[PASS] {tag} ZMBV matches RGB24 pixel-for-pixel ({} vs {} bytes), 48 kHz stereo PCM verified byte-for-byte\n",
            za.file_size, vol.file_bytes
        ));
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
        cases.pass(
            &format!("recording.{tag}"),
            format!("RGB24 and ZMBV decoded at {ew}x{eh} with byte-exact stereo PCM"),
        );
    }

    // 2. Multi-volume split (>= 3 volumes, >= 2 boundaries), collision avoidance (_part002.avi pre-created -> _part003.avi),
    // and exact boundary stop (no trailing 0-frame empty file).
    let split_base = avi_dir.join("split_test.avi");
    let pre_existing_part2 = avi_dir.join("split_test_part002.avi");
    let sentinel = b"DO_NOT_OVERWRITE_PART002";
    fs::write(&pre_existing_part2, sentinel).map_err(|e| e.to_string())?;

    // Two 512x480 RGB frames plus their PCM fit under the cap, but three do not.
    let split_summary = record_n_frames(&split_base, 2, 6, 2_000_000, AviCodec::Rgb24)?;
    if split_summary.volumes.len() != 3 {
        return Err(format!("Expected 3 split volumes, got {}", split_summary.volumes.len()));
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
    for (i, v) in split_summary.volumes.iter().enumerate() {
        let audit = strict_verify_avi_riff(&v.path)?;
        let first = 2 * i as u64 + 1;
        if (v.first_seq, v.last_seq, v.frame_count) != (first, first + 1, 2)
            || (audit.width, audit.height, audit.decoded_chunk_count) != (512, 480, 2)
        {
            return Err(format!("Split volume frame range mismatch: {v:?}"));
        }
        let (ff_meta, _) = verify_with_ffprobe_and_ffmpeg(&v.path, &audit, first)?;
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

    cases.pass(
        "recording.split",
        "Collision avoidance, volume boundaries and continuous PCM",
    );
    // 3. Simulated disk-full mid-stream abort: wakes emulator via CANCEL_RECORD_WAIT and reports exact first_unwritten_seq
    let fail_disk_base = avi_dir.join("fail_disk.avi");
    let pw = PauseWakeHandle::new();
    let cfg_fail = AviStreamConfig {
        codec: AviCodec::Zmbv,
        source_size: NES_SIZE,
        base_path: fail_disk_base.clone(),
        factor: 2,
        fps: 60.0,
        max_volume_bytes: DEFAULT_MAX_VOLUME_BYTES,
        audio: Some(AUDIO),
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
            if rec_fail.submit_native_frame(seq, NES_SIZE, &f, probe_pcm(seq), 60.0)? {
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

    cases.pass(
        "recording.disk",
        "Disk-full cancellation, first unwritten frame",
    );
    // 4. Simulated GPU DeviceLost during offscreen export
    let devlost_base = avi_dir.join("fail_devlost.avi");
    let pw2 = PauseWakeHandle::new();
    let cfg_dl = AviStreamConfig {
        codec: AviCodec::Rgb24,
        source_size: NES_SIZE,
        base_path: devlost_base,
        factor: 2,
        fps: 60.0,
        max_volume_bytes: DEFAULT_MAX_VOLUME_BYTES,
        audio: None,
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

    cases.pass("recording.device", "Lost device, wakeup and cancellation");
    // 5. Pause screenshot preserves presented snapshot deterministically while emu stays paused
    let mut gpu = OffscreenGpu::new()?;
    let paused_frame = generate_deterministic_frame(42);
    let (shot_rgba, _, _) = gpu.render_display_once(
        &paused_frame,
        256,
        240,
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
        "[PASS] Pause screenshot saved to {} (512x480 offscreen render while paused)\n",
        shot_path.display()
    ));

    probe_native_resolution(&avi_dir, &mut gpu, &mut report)?;

    cases.pass(
        "recording.screenshot",
        "Paused frame capture and native resolution changes",
    );
    for factor in [1, 2] {
        probe_nsf_recording(&avi_dir, factor)?;
        let detail = format!("NSF {factor}x: live spectrum, track switch on final frame and stereo PCM");
        report.push_str(&format!("[PASS] {detail}\n"));
        cases.pass(&format!("recording.nsf_{factor}x"), detail);
    }
    let report_path = out_dir.join("avi_report.txt");
    fs::write(&report_path, &report).map_err(|e| format!("write {report_path:?}: {e}"))?;
    println!("{report}");
    Ok(())
}
