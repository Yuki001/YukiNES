use super::{QueuedRecordFrame, RecordQueueShared};
use crate::app_session::{AppSession, MediaStatus};
use crate::audio::{Audio, AudioStats, Playback};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use yukines_bridge::TapeStatus;
use yukines_bridge::{LiveConfig, PointerInput};
use yukines_desktop::config::Config;
use yukines_desktop::input::InputState;
use yukines_desktop::osd::MovieOsdStatus;
use yukines_desktop::{
    history::{History, STRIDE},
    i18n::t,
    movie::{Movie, Sample},
};
use yukines_desktop::{video_frame::RgbaFrame, wav_writer::AudioFormat};
use yukines_native_ui::system::{prevent_sleep, FrameDeadlineWaiter, WaitBackend};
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
    pub frame_count: u64,
    pub lag_count: u64,
    pub last_frame_lagged: bool,
    pub movie_osd: MovieOsdStatus,
    pub active_pads: [u8; 4],
    pub active_turbo: [(bool, bool); 4],
    pub video_direction: i32,
    pub frame: RgbaFrame,
    pub media: MediaStatus,
    pub fast: bool,
    pub slow_speed_permille: Option<u32>,
    pub spectrum: [f32; yukines_desktop::nsf_screen::SPECTRUM_BAR_COUNT],
    pub wav_failed: bool,
    pub error: Option<String>,
}

impl Default for Published {
    fn default() -> Self {
        Self {
            revision: 0,
            video_epoch: 0,
            video_sequence: 0,
            video_count: 0,
            frame_count: 0,
            lag_count: 0,
            last_frame_lagged: false,
            movie_osd: MovieOsdStatus::None,
            active_pads: [0; 4],
            active_turbo: [(false, false); 4],
            video_direction: 1,
            frame: RgbaFrame::default(),
            media: MediaStatus::default(),
            fast: false,
            slow_speed_permille: None,
            spectrum: [0.0; yukines_desktop::nsf_screen::SPECTRUM_BAR_COUNT],
            wav_failed: false,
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
    pub fn start(pause: PauseWakeHandle, measure: bool, data_dir: &Path) -> Result<Self, String> {
        let save_dir = data_dir.join("Save");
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
                Engine::new(worker_pause, worker_queue, frames, controls, measure, save_dir).run(&rx)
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

    pub fn set_input(&self, mut input: InputState, accumulate_mouse: bool) {
        let mut previous = self.input.lock().expect("input poisoned");
        let changed = (previous.fast, previous.slow, previous.rewind)
            != (input.fast, input.slow, input.rewind);
        if accumulate_mouse {
            input.mouse_dx = input.mouse_dx.saturating_add(previous.mouse_dx);
            input.mouse_dy = input.mouse_dy.saturating_add(previous.mouse_dy);
        } else {
            input.mouse_dx = 0;
            input.mouse_dy = 0;
        }
        *previous = input;
        drop(previous);
        if changed {
            self.pause.unpark_emulator();
        }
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

enum MovieMode {
    Record(PathBuf, Movie),
    Play(Movie, usize),
}

pub struct Engine {
    pub history: History,
    movie: Option<MovieMode>,
    completed_movie: MovieOsdStatus,
    pending_reset: u8,
    pub app: AppSession,
    audio: Audio,
    fast_speed: u32,
    slow_speed_permille: u32,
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
    last_pads: [u8; 4],
    last_turbo: [(bool, bool); 4],
}

/// Keep the selected multiplier in the transition key, including uncapped FDS loads.
pub fn effective_speed(
    input: &InputState,
    fds_fast: bool,
    fast_speed: u32,
    slow_speed_permille: u32,
) -> (Option<u32>, Option<u32>, bool) {
    let fast = (!input.rewind && (fds_fast || input.fast))
        .then_some(if fds_fast { 0 } else { fast_speed });
    let slow = (!input.rewind && fast.is_none() && input.slow).then_some(slow_speed_permille);
    (fast, slow, input.rewind)
}

impl Engine {
    fn new(
        pause: PauseWakeHandle,
        queue: RecordQueueShared,
        published: Arc<Mutex<Published>>,
        input: Arc<Mutex<InputState>>,
        measure: bool,
        save_dir: PathBuf,
    ) -> Self {
        Self {
            history: History::default(),
            movie: None,
            completed_movie: MovieOsdStatus::None,
            pending_reset: 0,
            app: AppSession::with_save_dir(save_dir),
            audio: Audio::new(),
            fast_speed: 0,
            slow_speed_permille: 500,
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
            last_pads: [0; 4],
            last_turbo: [(false, false); 4],
        }
    }

    pub fn configure_audio(&mut self, live: &mut LiveConfig, cfg: &Config) {
        let playback = cfg.flag("EnableAudio", true);
        let device = cfg.text("OutputDeviceName", "");
        self.slow_speed_permille = cfg.slow_speed_permille();
        self.fast_speed = cfg.int("FastForwardSpeed", 0).clamp(0, 16) as u32;
        // Both file headers describe the same PCM stream. Keep its format
        // stable until the last active recorder has stopped.
        if self.audio.wav.is_some() || self.recording_avi() {
            live.sample_rate = self.audio.format.rate as i32;
            live.stereo = self.audio.format.channels == 2;
        }
        let format = AudioFormat::new(live.sample_rate, live.stereo);
        let reopen =
            self.audio.format != format || self.playback != playback || self.device_name != device;
        self.audio.configure(format, cfg);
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

    pub fn audio_format(&self) -> AudioFormat {
        self.audio.format
    }

    pub fn start_wav(&mut self, path: &Path) -> Result<(), String> {
        self.audio.start_wav(path)?;
        self.published.lock().expect("published frame poisoned").wav_failed = false;
        Ok(())
    }

    pub fn stop_wav(&mut self) -> Result<(), String> {
        // A stop command can arrive before the UI observes a failed writer.
        if self.published.lock().expect("published frame poisoned").wav_failed {
            return Err(t("tip.wav_failed"));
        }
        self.audio.stop_wav()
    }

    pub fn stop_movie(&mut self) -> Result<(), String> {
        if let Some(MovieMode::Record(path, movie)) = &self.movie {
            if !movie.frames.is_empty() {
                movie.save(path)?;
            }
        }
        self.movie = None;
        self.completed_movie = MovieOsdStatus::None;
        self.pending_reset = 0;
        self.app.media.movie_recording = false;
        self.app.media.movie_playing = false;
        Ok(())
    }

    pub fn interrupt_timeline(&mut self) -> Result<(), String> {
        self.stop_movie()?;
        self.history.clear();
        Ok(())
    }

    pub fn reset_lag_count(&mut self) -> Result<(), String> {
        self.app.host.reset_lag_count();
        self.history.split_next_frame();
        Ok(())
    }

    fn movie_osd_status(&self) -> MovieOsdStatus {
        match &self.movie {
            None => self.completed_movie,
            Some(MovieMode::Record(_, movie)) => MovieOsdStatus::Recording {
                frame: movie.frames.len(),
            },
            Some(MovieMode::Play(movie, index)) => MovieOsdStatus::Playing {
                frame: *index,
                total: movie.frames.len(),
            },
        }
    }

    pub fn start_movie(&mut self, path: PathBuf, record: bool, fm2: bool) -> Result<Option<String>, String> {
        if self.movie.is_some()
            || self.app.host.tape_status() != TapeStatus::Stopped
            || self.app.media.song.is_some()
        {
            return Err(t("movie.unsupported"));
        }
        let movie = if record {
            Movie::new(&self.app.host, fm2)?
        } else {
            Movie::read(&self.app.host, &path)?
        };
        if !record || fm2 {
            movie.start(&mut self.app.host)?;
            self.reset_runtime_state(VideoUpdate::Discontinuity)?;
        }
        let warning = movie.warning();
        self.completed_movie = MovieOsdStatus::None;
        self.movie = Some(if record {
            MovieMode::Record(path, movie)
        } else {
            MovieMode::Play(movie, 0)
        });
        self.app.media.movie_recording = record;
        self.app.media.movie_playing = !record;
        Ok(warning)
    }

    pub fn takeover(&mut self, position: usize, held: bool) -> Result<(), String> {
        let distance = self
            .history
            .len()
            .checked_sub(position)
            .ok_or_else(|| t("history.empty"))?;
        if matches!(&self.movie, Some(MovieMode::Record(_, m)) if m.frames.len() < distance) {
            self.stop_movie()?;
        }
        let input = self.history.takeover(&mut self.app.host, position)?;
        self.input_epoch = self.input_epoch.saturating_sub(distance as u64);
        if self.app.host.has_dual_pointers() {
            self.secondary_aim = (input.pointer2.x, input.pointer2.y);
        }
        if let Some(MovieMode::Record(_, m)) = &mut self.movie {
            m.frames.truncate(m.frames.len() - distance);
        } else {
            self.stop_movie()?;
        }
        self.last_pads = input.pad;
        self.last_turbo = [(false, false); 4];
        self.app.refresh();
        if !held {
            self.clear_audio()?;
        }
        self.publish_current(if held {
            VideoUpdate::Advance(-1)
        } else {
            VideoUpdate::Discontinuity
        });
        Ok(())
    }

    pub fn after_media_change(&mut self) -> Result<(), String> {
        self.secondary_aim = (128, 120);
        self.reset_runtime_state(VideoUpdate::Discontinuity)
    }

    pub fn reset_from_menu(&mut self, soft: bool) -> Result<(), String> {
        if matches!(self.movie, Some(MovieMode::Play(..))) || self.pending_reset != 0 {
            self.stop_movie()?;
        }
        if soft {
            self.app.host.soft_reset()
        } else {
            self.app.host.reset()
        }
        .map_err(|e| e.to_string())?;
        // The next input row owns the reset command. Do not join two
        // histories across a reset, even while recording a single movie.
        let recording = self.movie.take();
        self.after_reset()?;
        if let Some(mode) = recording {
            self.movie = Some(mode);
            self.app.media.movie_recording = true;
            self.pending_reset = if soft { 1 } else { 2 };
        }
        Ok(())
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
        self.last_pads = [0; 4];
        self.last_turbo = [(false, false); 4];
        self.interrupt_timeline()?;
        self.app.host.rewind_clear();
        self.battery_deadline = Instant::now() + Duration::from_secs(30);
        self.publish_current(update);
        if let Err(error) = self.clear_audio() {
            self.report_error(error);
        }
        Ok(())
    }

    fn recording_avi(&self) -> bool {
        self.queue.inner.lock().expect("record queue poisoned").recording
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
        let frame_count = self.app.host.frame_count().max(0) as u64;
        let lag_count = self.app.host.lag_count();
        let last_frame_lagged = self.app.host.last_frame_lagged();
        let movie_osd = self.movie_osd_status();
        if let Ok(mut frame) = self.published.lock() {
            frame.frame_count = frame_count;
            frame.lag_count = lag_count;
            frame.last_frame_lagged = last_frame_lagged;
            frame.movie_osd = movie_osd;
            frame.active_pads = self.last_pads;
            frame.active_turbo = self.last_turbo;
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
            let frame_count = self.app.host.frame_count().max(0) as u64;
            frame.video_count = frame_count as usize;
            frame.frame_count = frame_count;
            frame.lag_count = self.app.host.lag_count();
            frame.last_frame_lagged = self.app.host.last_frame_lagged();
            frame.movie_osd = self.movie_osd_status();
            frame.active_pads = self.last_pads;
            frame.active_turbo = self.last_turbo;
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
        playback: Playback,
        start: Instant,
        wake_lateness: Option<Duration>,
    ) -> Result<(), String> {
        if input.rewind {
            let count = self.history.len();
            if count > 1 {
                self.takeover(count.saturating_sub(STRIDE).max(1), true)?;
            }
            return Ok(());
        }
        let host = &mut self.app.host;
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
        let playing = matches!(self.movie, Some(MovieMode::Play(..)));
        if let Some(MovieMode::Play(movie, index)) = &self.movie {
            let sample = movie.frames.at(*index).ok_or_else(|| t("movie.invalid"))?;
            if sample.command != 0 {
                sample.prepare(host).map_err(yukines_desktop::movie::localized)?;
                self.history.clear();
            }
            frame_input = sample.input;
        }
        if self.app.media.song.is_none() && host.tape_status() == TapeStatus::Stopped {
            self.history.before_frame(host)?;
        } else {
            self.history.clear();
        }
        host.apply_input(&frame_input).map_err(|e| e.to_string())?;
        let before = host.frame_count();
        host.step_frame().map_err(|e| e.to_string())?;
        if host.frame_count() != before {
            self.completed_movie = MovieOsdStatus::None;
        }
        if self.completed_movie == MovieOsdStatus::None {
            self.last_pads = frame_input.pad;
            self.last_turbo = if playing {
                [(false, false); 4]
            } else {
                input.pad.map(|buttons| (buttons & 0x100 != 0, buttons & 0x200 != 0))
            };
        }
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
        let recording_wav = self.audio.wav.is_some();
        if let Err(error) = self.audio.fan_out(
            &mut self.audio_scratch[..count],
            playback,
            input.background,
            self.app.media.song.is_some(),
        ) {
            if let Ok(mut frame) = self.published.lock() {
                // Playback failures leave the WAV writer attached.
                frame.wav_failed |= recording_wav && self.audio.wav.is_none();
                frame.error = Some(error);
            }
        }
        if self.app.host.frame_count() == before + 1 {
            self.history
                .after_frame(frame_input, self.app.host.target_fps());
        } else {
            self.history.clear();
        }
        let mut movie_finished = false;
        match &mut self.movie {
            Some(MovieMode::Record(_, movie)) => {
                let input = if movie.is_fm2() {
                    yukines_bridge::FrameInput {
                        pad: frame_input.pad,
                        ..Default::default()
                    }
                } else {
                    frame_input
                };
                movie.frames.push(Sample {
                    input,
                    command: std::mem::take(&mut self.pending_reset),
                });
            }
            Some(MovieMode::Play(movie, index)) => {
                *index += 1;
                if *index == movie.frames.len() {
                    movie_finished = true;
                }
            }
            None => {}
        }
        let is_recording = self.recording_avi();
        self.app
            .host
            .compute_run_ahead(!playing && matches!(playback, Playback::Normal) && !is_recording)
            .map_err(|e| e.to_string())?;
        if let Some((song, elapsed)) = self.app.host.nsf_progress() {
            if self.app.media.song.map(|(current, _)| current) != Some(song) {
                self.app.refresh();
            }
            self.app.media.nsf_elapsed_ms = elapsed;
        }
        self.app.media.tape_status = self.app.host.tape_status();
        self.app.media.playchoice_seconds = self.app.host.playchoice_seconds();
        if self.app.media.fds.is_some() {
            self.app.media.fds = self.app.host.fds_status();
        }
        if movie_finished {
            let last = self.movie_osd_status();
            self.stop_movie()?;
            self.completed_movie = last;
            self.pause.set_bits(pause_bits::USER);
        }
        let current = self.publish_current(VideoUpdate::Advance(1));
        self.stats.published += 1;
        if movie_finished {
            self.report_error(t("movie.finished"));
        }
        let mut queue = self.queue.inner.lock().expect("record queue poisoned");
        // A stopped PlayChoice timer can return without advancing the machine.
        if queue.recording && self.app.host.frame_count() != before {
            queue.last_produced_seq += 1;
            let frame = QueuedRecordFrame {
                frame_seq: queue.last_produced_seq,
                frame: current,
                fps: self.app.host.target_fps(),
                // fan_out applies effects in place. Playback mute and speed
                // changes affect the device only, just as for WAV output.
                pcm: self.audio_scratch[..count].to_vec(),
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
        let mut previous_speed = (None, None, false);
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
            let (effective_fast, effective_slow, rewind) = effective_speed(
                &input, fds_fast, self.fast_speed, self.slow_speed_permille,
            );
            let speed = (effective_fast, effective_slow, rewind);
            waiter.set_active(active && effective_fast != Some(0));
            if previous_speed.2 != rewind {
                self.publish_current(VideoUpdate::Discontinuity);
            }
            if was_active != active || previous_speed != speed || self.frame_advance {
                self.deadline = Instant::now();
                if let Err(error) = self.audio.clear_playback() {
                    self.report_error(error);
                }
                if let Ok(mut frame) = self.published.lock() {
                    frame.fast = effective_fast.is_some();
                    frame.slow_speed_permille = effective_slow;
                }
                self.stats.last_completion = None;
                wake_lateness = None;
                if was_active != active {
                    prevent_sleep(active);
                }
                was_active = active;
                previous_speed = speed;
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
                waiter.wait_until(self.deadline, &self.pause);
                if self.measure && Instant::now() >= self.deadline {
                    wake_lateness = Some(Instant::now().saturating_duration_since(self.deadline));
                    self.stats.wait_backend = Some(waiter.backend());
                    self.stats.scheduling = Some(waiter.scheduling());
                }
                // Re-read commands and pause flags before starting the next frame.
                continue;
            }
            // Never skip a simulation step to catch up to the wall clock.
            let rate = self.app.host.target_fps();
            let (period, playback) = if rewind || self.frame_advance {
                (Duration::from_secs_f64(1.0 / rate), Playback::Silent)
            } else if let Some(fast) = effective_fast {
                let period = if fast == 0 {
                    Duration::ZERO
                } else {
                    Duration::from_secs_f64(1.0 / (rate * f64::from(fast)))
                };
                (period, Playback::Fast(fast))
            } else if let Some(slow) = effective_slow {
                let ratio = f64::from(slow) / 1000.0;
                (Duration::from_secs_f64(1.0 / (rate * ratio)), Playback::Slow(ratio as f32))
            } else {
                (Duration::from_secs_f64(1.0 / rate), Playback::Normal)
            };
            let start = Instant::now();
            let lateness = start.saturating_duration_since(self.deadline);
            let input = {
                let mut latest = self.input.lock().expect("input poisoned");
                if (latest.fast, latest.slow, latest.rewind) != (input.fast, input.slow, input.rewind) {
                    continue;
                }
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
        if let Err(error) = self.stop_movie() {
            self.report_error(error);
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
