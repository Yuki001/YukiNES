use crate::emu_thread::session_worker::SessionWorker;
use crate::output::avi_recorder::{AviCodec, CompanionWavContinuity, DEFAULT_MAX_VOLUME_BYTES};
use crate::video::readback::{AviStreamConfig, FilterMode, OffscreenRecorder, WrittenSummary};
use std::path::PathBuf;
use std::time::Duration;

pub fn start(
    worker: &SessionWorker,
    path: PathBuf,
    filter: FilterMode,
    factor: u32,
    codec: AviCodec,
    slow_disk: Duration,
) -> Result<OffscreenRecorder, String> {
    let (fps, source_size) = {
        let published = worker.published.lock().expect("published frame poisoned");
        (published.media.target_fps, published.frame.size)
    };
    if fps == 0.0 {
        return Err("Open media before recording AVI.".into());
    }
    let recorder = OffscreenRecorder::new_session_avi(
        AviStreamConfig {
            codec,
            base_path: path,
            filter,
            factor,
            source_size,
            fps: fps.round() as u32,
            max_volume_bytes: DEFAULT_MAX_VOLUME_BYTES,
            wav_continuity: CompanionWavContinuity {
                wav_path: None,
                start_frame_seq: 1,
                sample_rate: 0,
                fps: fps.round() as u32,
            },
            pause_wake: worker.pause.clone(),
            simulated_disk_fail_at_seq: None,
        },
        slow_disk,
    )?;
    worker.call(|engine| {
        engine.begin_recording();
        Ok(())
    })?;
    Ok(recorder)
}

pub fn pump(worker: &SessionWorker, recorder: &mut OffscreenRecorder) -> Result<(), String> {
    recorder.poll_completions(false)?;
    if let Some((seq, reason)) = recorder.check_failure() {
        return Err(format!("AVI stopped at frame {seq}: {reason}"));
    }
    while recorder.has_free_slot() {
        let Some(frame) = worker.queue.pop_for_gpu(&worker.pause) else {
            break;
        };
        if !recorder.submit_native_frame(frame.frame_seq, frame.frame.size, &frame.frame.pixels)? {
            return Err(format!("AVI could not accept frame {}", frame.frame_seq));
        }
    }
    Ok(())
}

pub fn finish(
    worker: &SessionWorker,
    mut recorder: OffscreenRecorder,
) -> Result<(u64, WrittenSummary), String> {
    // Stop the producer first. Its command loop also runs while paused or holding the ninth frame.
    let last = worker.call(|engine| Ok(engine.end_recording()))?;
    while let Some(frame) = worker.queue.pop_remaining_including_ninth() {
        while !recorder.has_free_slot() {
            recorder.poll_completions(true)?;
        }
        if !recorder.submit_native_frame(frame.frame_seq, frame.frame.size, &frame.frame.pixels)? {
            return Err(format!("AVI could not drain frame {}", frame.frame_seq));
        }
    }
    let summary = recorder.drain_and_close(last)?;
    Ok((last, summary))
}
