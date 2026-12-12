use super::{QueuedRecordFrame, RecordQueueShared};
use crate::app_session::{AppSession, MediaStatus};
use crate::audio::{Audio, AudioStats};
use yukines_desktop::input::InputState;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use yukines_bridge::{LiveConfig, PointerInput};
use yukines_desktop::{video_frame::RgbaFrame, wav_writer::AudioFormat};
use yukines_native_ui::win32::frame_deadline::{FrameDeadlineWaiter, WaitBackend};
use yukines_native_ui::win32::platform::prevent_sleep;
use yukines_native_ui::{pause_bits, PauseWakeHandle};

#[derive(Default)]
pub struct LoopStats {
    pub completed: u64,
    pub published: u64,
    pub core_discontinuities: u64,
    pub record_blocked: u64,
    pub intervals: Vec<FrameInterval>,
    pub wait_backend: Option<WaitBackend>,
    pub scheduling: Option<&'static str>,
    last_completion: Option<Instant>,
    last_post_frame: Duration,
}

pub struct FrameInterval {
    pub ending_frame: u64,
    pub elapsed: Duration,
    pub wake_lateness: Option<Duration>,
    pub start_lateness: Duration,
    pub simulation: Duration,
    pub previous_post_frame: Duration,
}

pub struct Published {
    pub revision: u64,
    pub video_epoch: u64,
    pub video_sequence: u64,
    pub video_count: usize,
    pub video_direction: i32,
    pub frame: RgbaFrame,
    pub media: MediaStatus,
    pub spectrum: [f32; yukines_desktop::nsf_screen::SPECTRUM_BAR_COUNT],
    pub error: Option<String>,
}

impl Default for Published {
    fn default() -> Self {
        Self {
            revision: 0,
            video_epoch: 0,
            video_sequence: 0,
            video_count: 0,
            video_direction: 1,
            frame: RgbaFrame::default(),
            media: MediaStatus::default(),
            spectrum: [0.0; yukines_desktop::nsf_screen::SPECTRUM_BAR_COUNT],
            error: None,
        }
    }
}

enum VideoUpdate {
    Discontinuity,
    Refresh,
    Advance(i32),
}

enum Command {
    Action(Box<dyn FnOnce(&mut Engine) + Send>),
    Shutdown,
}

pub struct SessionWorker {
    tx: mpsc::Sender<Command>,
    join: Option<JoinHandle<()>>,
    pub pause: PauseWakeHandle,
    pub queue: RecordQueueShared,
    pub published: Arc<Mutex<Published>>,
    pub input: Arc<Mutex<InputState>>,
}

impl SessionWorker {
    pub fn start(pause: PauseWakeHandle, measure: bool) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let queue = RecordQueueShared::new();
        let published = Arc::new(Mutex::new(Published::default()));
        let input = Arc::new(Mutex::new(InputState::default()));
        let (worker_pause, worker_queue, frames, controls) = (
            pause.clone(),
            queue.clone(),
            Arc::clone(&published),
            Arc::clone(&input),
        );
        let join = thread::Builder::new()
            .name("yukines-emulation".into())
            .spawn(move || {
                Engine::new(worker_pause, worker_queue, frames, controls, measure).run(&rx)
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            tx,
            join: Some(join),
            pause,
            queue,
            published,
            input,
        })
    }

    pub fn call<T: Send + 'static>(
        &self,
        action: impl FnOnce(&mut Engine) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .send(Command::Action(Box::new(move |engine| {
                let result = action(engine);
                engine.update_status();
                let _ = tx.send(result);
            })))
            .map_err(|_| "Emulation thread stopped".to_owned())?;
        self.pause.unpark_emulator();
        rx.recv()
            .map_err(|_| "Emulation thread stopped".to_owned())?
    }

    pub fn frame(&self) -> RgbaFrame {
        self.published
            .lock()
            .expect("published frame poisoned")
            .frame
            .clone()
    }

    pub fn take_stats(&self) -> Result<(LoopStats, AudioStats), String> {
        self.call(|engine| {
            let audio = std::mem::take(&mut engine.audio.stats);
            engine.audio.stats.generation = audio.generation;
            Ok((std::mem::take(&mut engine.stats), audio))
        })
    }
}

impl Drop for SessionWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        self.pause.unpark_emulator();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

pub struct Engine {
    pub app: AppSession,
    audio: Audio,
    pub fast_speed: u32,
    pub frame_advance: bool,
    pub advance_limit: Option<u64>,
    playback: bool,
    device_name: String,
    audio_scratch: Vec<i16>,
    pause: PauseWakeHandle,
    queue: RecordQueueShared,
    published: Arc<Mutex<Published>>,
    input: Arc<Mutex<InputState>>,
    stats: LoopStats,
    measure: bool,
    deadline: Instant,
    battery_deadline: Instant,
    input_epoch: u64,
    secondary_aim: (i32, i32),
}

impl Engine {
    fn new(
        pause: PauseWakeHandle,
        queue: RecordQueueShared,
        published: Arc<Mutex<Published>>,
        input: Arc<Mutex<InputState>>,
        measure: bool,
    ) -> Self {
        Self {
            app: AppSession::new(),
            audio: Audio::new(),
            fast_speed: 0,
            frame_advance: false,
            playback: false,
            device_name: String::new(),
            advance_limit: None,
            audio_scratch: vec![0; 32_768],
            pause,
            queue,
            published,
            input,
            stats: LoopStats::default(),
            measure,
            deadline: Instant::now(),
            battery_deadline: Instant::now() + Duration::from_secs(30),
            input_epoch: 0,
            secondary_aim: (128, 120),
        }
    }

    pub fn configure_audio(&mut self, live: &mut LiveConfig, playback: bool, device: &str) {
        if let Some(wav) = &self.audio.wav {
            live.sample_rate = wav.format.rate as i32;
            live.stereo = wav.format.channels == 2;
        }
        let format = AudioFormat::new(live.sample_rate, live.stereo);
        let reopen =
            self.audio.format != format || self.playback != playback || self.device_name != device;
        self.audio.format = format;
        self.playback = playback;
        self.device_name = device.into();
        if reopen {
            if let Err(error) = self.restart_audio() {
                self.report_error(error);
            }
        }
    }

    pub fn restart_audio(&mut self) -> Result<(), String> {
        self.deadline = Instant::now();
        self.audio.restart(self.playback, &self.device_name)
    }

    pub fn clear_audio(&mut self) -> Result<(), String> {
        self.deadline = Instant::now();
        self.audio.reset()
    }

    pub fn start_wav(&mut self, path: &Path) -> Result<(), String> {
        self.audio.start_wav(path)
    }
    pub fn stop_wav(&mut self) -> Result<(), String> {
        self.audio.stop_wav()
    }

    pub fn after_media_change(&mut self) -> Result<(), String> {
        self.secondary_aim = (128, 120);
        self.reset_runtime_state(VideoUpdate::Discontinuity)
    }

    pub fn after_reset(&mut self) -> Result<(), String> {
        self.reset_runtime_state(VideoUpdate::Refresh)
    }

    pub fn refresh_frame(&mut self) {
        if self.app.host.is_loaded() {
            self.publish_current(VideoUpdate::Refresh);
        }
    }

    fn reset_runtime_state(&mut self, update: VideoUpdate) -> Result<(), String> {
        self.frame_advance = false;
        self.advance_limit = None;
        self.input_epoch = 0;
        self.app.host.rewind_clear();
        self.battery_deadline = Instant::now() + Duration::from_secs(30);
        self.publish_current(update);
        if let Err(error) = self.clear_audio() {
            self.report_error(error);
        }
        Ok(())
    }

    pub fn begin_recording(&self) {
        self.pause.clear_bits(pause_bits::CANCEL_RECORD_WAIT);
        if let Ok(mut queue) = self.queue.inner.lock() {
            queue.queue.clear();
            queue.held_ninth = None;
            queue.last_produced_seq = 0;
            queue.recording = true;
        }
    }

    pub fn end_recording(&self) -> u64 {
        if let Ok(mut queue) = self.queue.inner.lock() {
            queue.recording = false;
            if let Some(ninth) = queue.held_ninth.take() {
                queue.queue.push_back(ninth);
            }
            queue.last_produced_seq
        } else {
            0
        }
    }

    fn record_blocked(&mut self) -> bool {
        let mut queue = self.queue.inner.lock().expect("record queue poisoned");
        if !queue.recording || queue.held_ninth.is_none() {
            return false;
        }
        if queue.queue.len() < 8 {
            if let Some(ninth) = queue.held_ninth.take() {
                queue.queue.push_back(ninth);
            }
            return false;
        }
        true
    }

    fn update_status(&mut self) {
        self.app.refresh();
        if let Ok(mut frame) = self.published.lock() {
            frame.media = self.app.media.clone();
        }
    }

    fn publish_current(&self, update: VideoUpdate) -> RgbaFrame {
        let current = self
            .app
            .host
            .frame_view()
            .map(RgbaFrame::from)
            .unwrap_or_default();
        if let Ok(mut frame) = self.published.lock() {
            frame.revision += 1;
            match update {
                VideoUpdate::Discontinuity => {
                    frame.video_epoch += 1;
                    frame.video_direction = 0;
                }
                VideoUpdate::Refresh => {
                    frame.video_direction = 0;
                }
                VideoUpdate::Advance(direction) => {
                    frame.video_sequence += 1;
                    frame.video_direction = direction;
                }
            }
            frame.video_count = self.app.host.frame_count() as usize;
            frame.frame = current.clone();
            frame.spectrum = self.audio.spectrum;
            frame.media = self.app.media.clone();
        }
        current
    }

    fn report_error(&self, message: String) {
        if let Ok(mut frame) = self.published.lock() {
            frame.error = Some(message);
        }
    }

    fn step(
        &mut self,
        input: InputState,
        playback: bool,
        start: Instant,
        wake_lateness: Option<Duration>,
    ) -> Result<(), String> {
        let host = &mut self.app.host;
        if input.rewind {
            if host.rewind_step().map_err(|e| e.to_string())? {
                self.app.refresh();
                self.publish_current(VideoUpdate::Advance(-1));
            }
            return Ok(());
        }
        let mut frame_input = input.frame(self.input_epoch);
        if host.has_dual_pointers() {
            let pad = frame_input.pad[1];
            let (x, y) = &mut self.secondary_aim;
            let dx = i32::from(pad & 0x80 != 0) - i32::from(pad & 0x40 != 0);
            let dy = i32::from(pad & 0x20 != 0) - i32::from(pad & 0x10 != 0);
            *x = (*x + 3 * dx).clamp(0, 255);
            *y = (*y + 3 * dy).clamp(0, 239);
            frame_input.pointer2 = PointerInput {
                x: *x,
                y: *y,
                trigger: pad & 1 != 0,
            };
        }
        host.apply_input(&frame_input).map_err(|e| e.to_string())?;
        let before = host.frame_count();
        host.step_frame().map_err(|e| e.to_string())?;
        let complete = Instant::now();
        if self.measure {
            if let Some(previous) = self.stats.last_completion {
                self.stats.intervals.push(FrameInterval {
                    ending_frame: self.stats.completed + 1,
                    elapsed: complete - previous,
                    wake_lateness,
                    start_lateness: start.saturating_duration_since(self.deadline),
                    simulation: complete - start,
                    previous_post_frame: self.stats.last_post_frame,
                });
            }
            self.stats.last_completion = Some(complete);
        }
        if host.frame_count() != before + 1 {
            self.stats.core_discontinuities += 1;
        }
        self.stats.completed += 1;
        self.input_epoch += 1;
        let count = host
            .read_audio_i16(&mut self.audio_scratch)
            .map_err(|e| e.to_string())?;
        if let Err(error) = self.audio.fan_out(
            &self.audio_scratch[..count],
            playback,
            self.app.media.song.is_some(),
        ) {
            self.report_error(error);
        }
        self.app.host.rewind_update().map_err(|e| e.to_string())?;
        let is_recording = self
            .queue
            .inner
            .lock()
            .expect("record queue poisoned")
            .recording;
        self.app
            .host
            .compute_run_ahead(playback && !self.frame_advance && !is_recording)
            .map_err(|e| e.to_string())?;
        self.app.media.tape_status = self.app.host.tape_status();
        self.app.media.playchoice_seconds = self.app.host.playchoice_seconds();
        if self.app.media.fds.is_some() {
            self.app.media.fds = self.app.host.fds_status();
        }
        let current = self.publish_current(VideoUpdate::Advance(1));
        self.stats.published += 1;
        let mut queue = self.queue.inner.lock().expect("record queue poisoned");
        if queue.recording {
            queue.last_produced_seq += 1;
            let frame = QueuedRecordFrame {
                frame_seq: queue.last_produced_seq,
                frame: current,
            };
            if queue.queue.len() < 8 {
                queue.queue.push_back(frame);
            } else {
                queue.held_ninth = Some(frame);
            }
        }
        Ok(())
    }

    fn run(&mut self, rx: &mpsc::Receiver<Command>) {
        self.pause.bind_emulator_thread(thread::current());
        let mut waiter = FrameDeadlineWaiter::new();
        let mut wake_lateness = None;
        let mut was_active = false;
        let mut was_fast_or_rewind = (false, false);
        'run: loop {
            loop {
                match rx.try_recv() {
                    Ok(Command::Action(action)) => action(self),
                    Ok(Command::Shutdown) | Err(mpsc::TryRecvError::Disconnected) => break 'run,
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
            let input = *self.input.lock().expect("input poisoned");
            let active =
                self.app.host.is_loaded() && (!self.pause.is_paused() || self.frame_advance);
            let fds_fast = active && self.app.host.fds_fast_forward_active();
            let effective_fast = input.fast || fds_fast;
            let unlimited = (input.fast && self.fast_speed == 0) || fds_fast;
            waiter.set_active(active && !unlimited);
            if was_fast_or_rewind.1 != input.rewind {
                self.publish_current(VideoUpdate::Discontinuity);
            }
            if was_active != active || was_fast_or_rewind != (effective_fast, input.rewind) {
                if let Err(error) = self.clear_audio() {
                    self.report_error(error);
                }
                self.stats.last_completion = None;
                wake_lateness = None;
                if was_active != active {
                    prevent_sleep(active);
                }
                was_active = active;
                was_fast_or_rewind = (effective_fast, input.rewind);
            }
            if !active {
                thread::park_timeout(Duration::from_millis(25));
                continue;
            }
            if self.record_blocked() {
                self.stats.record_blocked += 1;
                self.deadline = Instant::now();
                wake_lateness = None;
                thread::park_timeout(Duration::from_millis(2));
                continue;
            }
            if Instant::now() < self.deadline {
                waiter.wait_until(self.deadline);
                if self.measure {
                    wake_lateness = Some(Instant::now().saturating_duration_since(self.deadline));
                    self.stats.wait_backend = Some(waiter.backend());
                    self.stats.scheduling = Some(waiter.scheduling());
                }
                // Re-read commands and pause flags before starting the next frame.
                continue;
            }
            // Never skip a simulation step to catch up to the wall clock.
            let rate = self.app.host.target_fps();
            let period = if unlimited {
                Duration::ZERO
            } else {
                Duration::from_secs_f64(
                    1.0 / (rate
                        * f64::from(if input.fast {
                            self.fast_speed.max(1)
                        } else {
                            1
                        })),
                )
            };
            let start = Instant::now();
            let lateness = start.saturating_duration_since(self.deadline);
            let playback = !effective_fast && !input.rewind && !self.frame_advance;
            let input = {
                let mut latest = self.input.lock().expect("input poisoned");
                let input = *latest;
                latest.mouse_dx = 0;
                latest.mouse_dy = 0;
                input
            };
            if let Err(error) = self.step(input, playback, start, wake_lateness.take()) {
                self.report_error(error);
                self.pause.set_bits(pause_bits::USER);
            }
            if lateness > period {
                self.deadline = start;
            }
            self.deadline += period;
            self.frame_advance = false;
            if self
                .advance_limit
                .is_some_and(|limit| self.stats.completed >= limit)
            {
                self.advance_limit = None;
                self.pause.set_bits(pause_bits::USER);
            }
            if start >= self.battery_deadline {
                if self.app.host.has_save_ram() || self.app.host.has_peripheral_storage() {
                    if let Err(error) = self.app.host.save_battery_disk() {
                        self.report_error(error.to_string());
                    }
                }
                self.battery_deadline = start + Duration::from_secs(30);
            }
            if let (true, Some(complete)) = (self.measure, self.stats.last_completion) {
                self.stats.last_post_frame = complete.elapsed();
            }
        }
        if let Err(error) = self.stop_wav() {
            self.report_error(error);
        }
        if let Err(error) = self.app.unload() {
            self.report_error(error);
        }
        prevent_sleep(false);
    }
}
