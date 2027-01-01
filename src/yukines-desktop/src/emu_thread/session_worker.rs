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
    i18n::{t, tf},
    movie::{Movie, MovieInfo, MoviePreview, MovieSource, MovieStartOptions, Sample},
};
use yukines_desktop::{video_frame::RgbaFrame, wav_writer::AudioFormat};
use yukines_native_ui::system::{
    prevent_sleep, FrameDeadlineWaiter, VideoSignal, VideoWaiter, WaitBackend,
};
use yukines_native_ui::{pause_bits, PauseWakeHandle};

/// Number of simulated frames per preview during uncapped fast-forward.
const FAST_FORWARD_PREVIEW_INTERVAL: u64 = 20;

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
    /// Normal (non-turbo) button sources matching the displayed frame.
    pub active_regular: [u8; 4],
    /// Incremented on media load and soft/hard reset to trigger the RTA banner.
    pub media_epoch: u64,
    pub video_direction: i32,
    pub frame: RgbaFrame,
    pub media: MediaStatus,
    pub fast: bool,
    pub slow_speed_permille: Option<u32>,
    pub spectrum: [f32; yukines_desktop::nsf_screen::SPECTRUM_BAR_COUNT],
    pub wav_failed: bool,
    pub error: Option<String>,
    /// Transient informational tip emitted by the worker (e.g. movie end / stop frame).
    pub tip: Option<(String, bool)>,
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
            active_regular: [0; 4],
            media_epoch: 0,
            video_direction: 1,
            frame: RgbaFrame::default(),
            media: MediaStatus::default(),
            fast: false,
            slow_speed_permille: None,
            spectrum: [0.0; yukines_desktop::nsf_screen::SPECTRUM_BAR_COUNT],
            wav_failed: false,
            error: None,
            tip: None,
        }
    }
}

enum VideoUpdate {
    Discontinuity,
    Refresh,
    Advance { direction: i32, steps: u64 },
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
        self.request(action)?
            .recv()
            .map_err(|_| "Emulation thread stopped".to_owned())?
    }

    /// Queue work on the same serialized worker, with a single result that
    /// never blocks it when the caller closes a dialog or changes position.
    pub fn request<T: Send + 'static>(
        &self,
        action: impl FnOnce(&mut Engine) -> Result<T, String> + Send + 'static,
    ) -> Result<mpsc::Receiver<Result<T, String>>, String> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .send(Command::Action(Box::new(move |engine| {
                let result = action(engine);
                engine.update_status();
                let _ = tx.send(result);
            })))
            .map_err(|_| "Emulation thread stopped".to_owned())?;
        self.pause.unpark_emulator();
        Ok(rx)
    }

    /// The UI needs only a wake-up. Frames and their metadata continue to
    /// come from the latest publication, even if the UI was busy for a while.
    pub fn video_notifications(&self) -> Result<VideoWaiter, String> {
        let (tx, rx) = VideoWaiter::channel();
        self.call(move |engine| {
            engine.video_ready = Some(tx);
            Ok(())
        })?;
        Ok(rx)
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

struct MovieSession {
    path: PathBuf,
    movie: Movie,
    /// Playback cursor; for an active recording this tracks the next frame.
    index: usize,
    record: bool,
    read_only: bool,
    stop_frame: Option<usize>,
    /// Host frame counter / movie timeline pair recorded when the session was anchored.
    base_frame: i64,
    base_index: usize,
}

pub struct Engine {
    pub history: History,
    movie: Option<MovieSession>,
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
    video_scratch: Option<RgbaFrame>,
    video_ready: Option<VideoSignal>,
    pause: PauseWakeHandle,
    queue: RecordQueueShared,
    published: Arc<Mutex<Published>>,
    input: Arc<Mutex<InputState>>,
    stats: LoopStats,
    measure: bool,
    deadline: Instant,
    pending_fast_frames: u64,
    battery_deadline: Instant,
    input_epoch: u64,
    secondary_aim: (i32, i32),
    last_pads: [u8; 4],
    last_turbo: [(bool, bool); 4],
    last_regular: [u8; 4],
    media_epoch: u64,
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
            video_scratch: None,
            video_ready: None,
            pause,
            queue,
            published,
            input,
            stats: LoopStats::default(),
            measure,
            deadline: Instant::now(),
            pending_fast_frames: 0,
            battery_deadline: Instant::now() + Duration::from_secs(30),
            input_epoch: 0,
            secondary_aim: (128, 120),
            last_pads: [0; 4],
            last_turbo: [(false, false); 4],
            last_regular: [0; 4],
            media_epoch: 0,
        }
    }

    pub fn configure_audio(&mut self, live: &mut LiveConfig, cfg: &Config) {
        let playback = cfg.flag("EnableAudio", true);
        let device = cfg.text("OutputDeviceName", "");
        self.slow_speed_permille = cfg.slow_speed_permille();
        self.fast_speed = cfg.fast_forward_speed();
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
            self.deadline = Instant::now();
            if let Err(error) = self.audio.set_output(playback, device) {
                self.report_error(error);
            }
        }
    }

    pub fn restart_audio(&mut self) -> Result<(), String> {
        if !self.playback {
            return Ok(());
        }
        let result = self.audio.refresh_output(&self.device_name);
        // Keep the next paced frame on time when the device is ready early.
        self.deadline = self.deadline.max(Instant::now());
        result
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
        if let Some(session) = &self.movie {
            if session.record && !session.movie.frames.is_empty() {
                session.movie.save(&session.path)?;
            }
        }
        self.movie = None;
        self.completed_movie = MovieOsdStatus::None;
        self.pending_reset = 0;
        self.sync_movie_media();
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

    /// Live metadata and mode snapshot for the FCEUX-style movie windows.
    pub fn movie_info(&self) -> Option<MovieInfo> {
        let session = self.movie.as_ref()?;
        let movie = &session.movie;
        Some(MovieInfo {
            path: session.path.clone(),
            format: movie.format(),
            frames: movie.frames.len(),
            index: if session.record {
                movie.frames.len()
            } else {
                session.index
            },
            record: session.record,
            read_only: session.read_only,
            rerecord_count: movie.rerecord_count,
            source: movie.source,
            rom_name: movie.rom_name.clone(),
            rom_checksum: movie.rom_checksum(),
            emulator: movie.emulator.clone(),
            pal: movie.pal,
            author: movie.author.clone(),
            comment: movie.comment.clone(),
        })
    }

    /// True when the current media and controller setup supports FM2 movies.
    pub fn movie_fm2_supported(&self) -> bool {
        Movie::new(&self.app.host, true).is_ok()
    }

    /// Inspect a movie file for the Play Movie dialog without starting it.
    pub fn inspect_movie(&self, path: &Path) -> Result<MoviePreview, String> {
        let movie = Movie::read(&self.app.host, path)?;        Ok(MoviePreview {
            info: MovieInfo {
                path: path.to_path_buf(),
                format: movie.format(),
                frames: movie.frames.len(),
                index: 0,
                record: false,
                read_only: true,
                rerecord_count: movie.rerecord_count,
                source: movie.source,
                rom_name: movie.rom_name.clone(),
                rom_checksum: movie.rom_checksum(),
                emulator: movie.emulator.clone(),
                pal: movie.pal,
                author: movie.author.clone(),
                comment: movie.comment.clone(),
            },
            current_rom_checksum: self.app.host.cart_info().and_then(|cart| cart.fm2_rom_md5),
            new_ppu: false,
        })
    }

    fn movie_osd_status(&self) -> MovieOsdStatus {
        match &self.movie {
            None => self.completed_movie,
            Some(session) if session.record => MovieOsdStatus::Recording {
                frame: session.movie.frames.len(),
            },
            Some(session) => MovieOsdStatus::Playing {
                frame: session.index,
                total: session.movie.frames.len(),
            },
        }
    }

    fn sync_movie_media(&mut self) {
        match &self.movie {
            Some(session) => {
                self.app.media.movie_recording = session.record;
                self.app.media.movie_playing = !session.record;
                self.app.media.movie_read_only = session.read_only;
            }
            None => {
                self.app.media.movie_recording = false;
                self.app.media.movie_playing = false;
                self.app.media.movie_read_only = false;
            }
        }
    }

    pub fn start_movie(
        &mut self,
        path: PathBuf,
        record: bool,
        fm2: bool,
    ) -> Result<Option<String>, String> {
        // New recordings start Read+Write; playback starts Read-Only.
        self.start_movie_with(
            path,
            MovieStartOptions {
                record,
                fm2,
                source: if fm2 {
                    MovieSource::PowerOn
                } else {
                    MovieSource::Savestate
                },
                read_only: !record,
                stop_frame: None,
                author: String::new(),
            },
        )
    }

    pub fn start_movie_mode(
        &mut self,
        path: PathBuf,
        record: bool,
        fm2: bool,
        read_only: bool,
    ) -> Result<Option<String>, String> {
        self.start_movie_with(
            path,
            MovieStartOptions {
                record,
                fm2,
                source: if fm2 {
                    MovieSource::PowerOn
                } else {
                    MovieSource::Savestate
                },
                read_only,
                stop_frame: None,
                author: String::new(),
            },
        )
    }

    pub fn start_movie_with(
        &mut self,
        path: PathBuf,
        options: MovieStartOptions,
    ) -> Result<Option<String>, String> {
        if self.movie.is_some()
            || self.app.host.tape_status() != TapeStatus::Stopped
            || self.app.media.song.is_some()
        {
            return Err(t("movie.unsupported"));
        }
        let source = options.source;
        let fm2 = options.fm2;
        let mut movie = if options.record {
            Movie::create_recording(&mut self.app.host, fm2, source)?
        } else {
            Movie::read(&self.app.host, &path)?
        };
        if options.record {
            movie.author = options.author.trim().to_string();
        }
        if !options.record || fm2 {
            movie.start(&mut self.app.host)?;
        }
        if !options.record
            || fm2
            || matches!(source, MovieSource::PowerOn | MovieSource::SaveRam)
        {
            self.reset_runtime_state(VideoUpdate::Discontinuity)?;
        }
        let warning = movie.warning();
        let base_frame = self.app.host.frame_count();
        self.completed_movie = MovieOsdStatus::None;
        self.movie = Some(MovieSession {
            path,
            movie,
            index: 0,
            record: options.record,
            read_only: options.read_only,
            stop_frame: if options.record {
                None
            } else {
                options.stop_frame.filter(|&frame| frame > 0)
            },
            base_frame,
            base_index: 0,
        });
        self.sync_movie_media();
        Ok(warning)
    }

    /// Flips between Read-Only and Read+Write for the active movie session.
    /// Returns `Some(read_only)` when a movie is active, `None` otherwise.
    pub fn toggle_movie_read_only(&mut self) -> Result<Option<bool>, String> {
        let Some(session) = &mut self.movie else {
            return Ok(None);
        };
        if session.read_only {
            session.read_only = false;
            // A read-write playback at the end continues as a new recording.
            if !session.record && session.index >= session.movie.frames.len() {
                session.record = true;
            }
            self.sync_movie_media();
            return Ok(Some(false));
        }
        if session.record {
            if !session.movie.frames.is_empty() {
                session.movie.save(&session.path)?;
            }
            session.record = false;
            session.read_only = true;
            session.index = session.movie.frames.len();
            self.sync_movie_media();
            return Ok(Some(true));
        }
        session.read_only = true;
        self.sync_movie_media();
        Ok(Some(true))
    }

    /// Shared Save/Load State entry. Loading while a movie is active either
    /// seeks playback (Read-Only) or branches/edits the recording (Read+Write).
    pub fn state(&mut self, path: Option<PathBuf>, slot: u8, save: bool) -> Result<(), String> {
        if save {
            self.app.state(path, slot, true)?;
            return Ok(());
        }
        let movie_active = self.movie.is_some();
        self.app.state(path, slot, false)?;
        if !movie_active {
            self.secondary_aim = (128, 120);
            // A state load replaces the timeline, but keeps the current race.
            return self.reset_runtime_state(VideoUpdate::Discontinuity);
        }
        let host_frame = self.app.host.frame_count();
        if let Some(session) = &mut self.movie {
            let pos = (session.base_index as i64 + host_frame - session.base_frame)
                .clamp(0, session.movie.frames.len() as i64) as usize;
            if session.read_only {
                // Read-Only: loading only jumps playback to the state's position.
                session.index = pos;
            } else if session.record {
                // Read+Write recording: load truncates the movie at the state
                // timeline so subsequent input is appended/edited.
                session.movie.frames.truncate(pos);
                session.movie.increment_rerecord();
                session.index = pos;
            } else {
                // Read+Write playback: loading branches into editing mode.
                session.movie.frames.truncate(pos);
                session.movie.increment_rerecord();
                session.record = true;
                session.read_only = false;
                session.index = pos;
            }
        }
        self.sync_movie_media();
        self.reset_runtime_preserving_movie()?;
        Ok(())
    }

    fn reset_runtime_preserving_movie(&mut self) -> Result<(), String> {
        self.frame_advance = false;
        self.advance_limit = None;
        self.pending_reset = 0;
        self.input_epoch = 0;
        self.last_pads = [0; 4];
        self.last_turbo = [(false, false); 4];
        self.last_regular = [0; 4];
        self.history.clear();
        self.app.host.rewind_clear();
        self.battery_deadline = Instant::now() + Duration::from_secs(30);
        self.secondary_aim = (128, 120);
        self.publish_current(VideoUpdate::Discontinuity);
        if let Err(error) = self.clear_audio() {
            self.report_error(error);
        }
        Ok(())
    }

    pub fn takeover(&mut self, position: usize, held: bool) -> Result<(), String> {
        let distance = self
            .history
            .len()
            .checked_sub(position)
            .ok_or_else(|| t("history.empty"))?;
        if matches!(&self.movie, Some(session) if session.record && session.movie.frames.len() < distance) {
            self.stop_movie()?;
        }
        let input = self.history.takeover(&mut self.app.host, position)?;
        self.input_epoch = self.input_epoch.saturating_sub(distance as u64);
        if self.app.host.has_dual_pointers() {
            self.secondary_aim = (input.pointer2.x, input.pointer2.y);
        }
        let mut stop = false;
        if let Some(session) = &mut self.movie {
            if session.record {
                let keep = session.movie.frames.len() - distance;
                session.movie.frames.truncate(keep);
            } else {
                stop = true;
            }
        }
        if stop {
            self.stop_movie()?;
        }
        self.last_pads = input.pad;
        self.last_turbo = [(false, false); 4];
        self.last_regular = input.pad;
        self.app.refresh();
        if !held {
            self.clear_audio()?;
        }
        self.publish_current(if held {
            VideoUpdate::Advance {
                direction: -1,
                steps: 1,
            }
        } else {
            VideoUpdate::Discontinuity
        });
        Ok(())
    }

    pub fn after_media_change(&mut self) -> Result<(), String> {
        self.media_epoch += 1;
        self.secondary_aim = (128, 120);
        self.reset_runtime_state(VideoUpdate::Discontinuity)
    }

    pub fn reset_from_menu(&mut self, soft: bool) -> Result<(), String> {
        let playing = self.movie.as_ref().is_some_and(|session| !session.record);
        if playing || self.pending_reset != 0 {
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
            let base_frame = self.app.host.frame_count();
            let base_index = mode.movie.frames.len();
            self.movie = Some(MovieSession {
                base_frame,
                base_index,
                ..mode
            });
            self.sync_movie_media();
            self.pending_reset = if soft { 1 } else { 2 };
        }
        Ok(())
    }

    pub fn after_reset(&mut self) -> Result<(), String> {
        self.media_epoch += 1;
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
        self.last_regular = [0; 4];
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
            frame.active_regular = self.last_regular;
            frame.media_epoch = self.media_epoch;
            let mut media = self.app.media.clone();
            let session = self.movie.as_ref();
            media.movie_recording = session.is_some_and(|s| s.record);
            media.movie_playing = session.is_some_and(|s| !s.record);
            media.movie_read_only = session.is_some_and(|s| s.read_only);
            frame.media = media;
        }
    }

    fn flush_fast_video(&mut self) {
        let steps = std::mem::take(&mut self.pending_fast_frames);
        if steps != 0 {
            self.app.host.refresh_composite_frame();
            self.publish_current(VideoUpdate::Advance { direction: 1, steps });
            self.stats.published += 1;
        }
    }

    fn publish_current(&mut self, update: VideoUpdate) -> RgbaFrame {
        let current = self
            .app
            .host
            .frame_view()
            .map(|view| RgbaFrame::from_recycled(view, self.video_scratch.take()))
            .unwrap_or_default();
        if let Ok(mut frame) = self.published.lock() {
            // FPS and the shader timeline count emulated steps, including
            // intermediate frames that never needed their own desktop image.
            let revisions = match update {
                VideoUpdate::Discontinuity => {
                    frame.video_epoch += 1;
                    frame.video_direction = 0;
                    1
                }
                VideoUpdate::Refresh => {
                    frame.video_direction = 0;
                    1
                }
                VideoUpdate::Advance { direction, steps } => {
                    frame.video_sequence += steps;
                    frame.video_direction = direction;
                    steps
                }
            };
            frame.revision += revisions;
            let frame_count = self.app.host.frame_count().max(0) as u64;
            frame.video_count = frame_count as usize;
            frame.frame_count = frame_count;
            frame.lag_count = self.app.host.lag_count();
            frame.last_frame_lagged = self.app.host.last_frame_lagged();
            frame.movie_osd = self.movie_osd_status();
            frame.active_pads = self.last_pads;
            frame.active_turbo = self.last_turbo;
            frame.active_regular = self.last_regular;
            frame.media_epoch = self.media_epoch;
            self.video_scratch = Some(std::mem::replace(&mut frame.frame, current.clone()));
            frame.spectrum = self.audio.spectrum;
            let mut media = self.app.media.clone();
            let session = self.movie.as_ref();
            media.movie_recording = session.is_some_and(|s| s.record);
            media.movie_playing = session.is_some_and(|s| !s.record);
            media.movie_read_only = session.is_some_and(|s| s.read_only);
            frame.media = media;
        }
        // Never wait for presentation or signal while holding the frame lock.
        if let Some(ready) = &self.video_ready {
            ready.notify();
        }
        current
    }

    fn report_error(&self, message: String) {
        if let Ok(mut frame) = self.published.lock() {
            frame.error = Some(message);
        }
    }

    fn report_tip(&self, message: String, error: bool) {
        if let Ok(mut frame) = self.published.lock() {
            frame.tip = Some((message, error));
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
        let is_recording = self.recording_avi();
        let defer_video = playback == Playback::Fast(0) && !is_recording;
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
        // A movie converted to playback at its end has nothing left to play.
        if self
            .movie
            .as_ref()
            .is_some_and(|s| !s.record && s.index >= s.movie.frames.len())
        {
            let total = self
                .movie
                .as_ref()
                .map_or(0, |s| s.movie.frames.len());
            self.stop_movie()?;
            self.completed_movie = MovieOsdStatus::Playing { frame: total, total };
            self.pause.set_bits(pause_bits::USER);
            return Ok(());
        }
        let playing = self.movie.as_ref().is_some_and(|s| !s.record);
        if let Some(session) = &self.movie {
            if !session.record {
                let sample = session
                    .movie
                    .frames
                    .at(session.index)
                    .ok_or_else(|| t("movie.invalid"))?;
                if sample.command != 0 {
                    let before = host.frame_count();
                    sample.prepare(host).map_err(yukines_desktop::movie::localized)?;
                    self.history.clear();
                    if host.frame_count() != before {
                        let timeline = session.index;
                        if let Some(session) = &mut self.movie {
                            session.base_index = timeline;
                            session.base_frame = host.frame_count();
                        }
                    }
                }
                frame_input = sample.input;
            }
        }
        if self.app.media.song.is_none() && host.tape_status() == TapeStatus::Stopped {
            self.history.before_frame(host)?;
        } else {
            self.history.clear();
        }
        host.apply_input(&frame_input).map_err(|e| e.to_string())?;
        let before = host.frame_count();
        host.step_frame_with_video(!defer_video)
            .map_err(|e| e.to_string())?;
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
            // Record the normal (non-turbo) source separately so the RTA HUD can
            // distinguish white normal presses, yellow turbo and orange both.
            self.last_regular = if playing {
                frame_input.pad
            } else {
                input.pad.map(|buttons| {
                    let mut normal = (buttons & 0xFF) as u8;
                    if !input.allow_opposite {
                        for mask in [0x30, 0xc0] {
                            if normal & mask == mask {
                                normal &= !mask;
                            }
                        }
                    }
                    normal
                })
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
        let mut switch_to_record = false;
        let mut paused_at_stop = false;
        match &mut self.movie {
            Some(session) if session.record => {
                let input = if session.movie.is_fm2() {
                    yukines_bridge::FrameInput {
                        pad: frame_input.pad,
                        ..Default::default()
                    }
                } else {
                    frame_input
                };
                session.movie.frames.push(Sample {
                    input,
                    command: std::mem::take(&mut self.pending_reset),
                });
            }
            Some(session) => {
                session.index += 1;
                if session.stop_frame == Some(session.index) {
                    session.stop_frame = None;
                    paused_at_stop = true;
                }
                if session.index == session.movie.frames.len() {
                    if session.read_only {
                        movie_finished = true;
                    } else {
                        switch_to_record = true;
                    }
                }
            }
            None => {}
        }
        if switch_to_record {
            if let Some(session) = &mut self.movie {
                session.record = true;
                session.read_only = false;
            }
            self.sync_movie_media();
        }
        self.app
            .host
            .compute_run_ahead(!playing && matches!(playback, Playback::Normal) && !is_recording)
            .map_err(|e| e.to_string())?;
        if let Some((song, elapsed)) = self.app.host.nsf_progress() {
            if self.app.media.song.map(|(current, _)| current) != Some(song) {
                self.app.refresh();
            }
            self.app.media.nsf_elapsed_ms = elapsed;
            self.app.media.nsf_channel_levels = self.app.host.nsf_channel_levels();
        }
        self.app.media.tape_status = self.app.host.tape_status();
        self.app.media.playchoice_seconds = self.app.host.playchoice_seconds();
        if self.app.media.fds.is_some() {
            self.app.media.fds = self.app.host.fds_status();
        }
        let stop_frame_index = paused_at_stop
            .then(|| self.movie.as_ref().map_or(0, |session| session.index));
        if paused_at_stop {
            self.pause.set_bits(pause_bits::USER);
        }
        if movie_finished {
            let last = self.movie_osd_status();
            self.stop_movie()?;
            self.completed_movie = last;
            self.pause.set_bits(pause_bits::USER);
        }
        if defer_video {
            // Save composite decoding, texture uploads and multi-pass shader
            // work between previews. Always show the exact frame we stop on.
            self.pending_fast_frames += 1;
            if self.pending_fast_frames >= FAST_FORWARD_PREVIEW_INTERVAL
                || self.pause.is_paused()
                || self.at_advance_limit()
            {
                self.flush_fast_video();
            }
        } else {
            let current = self.publish_current(VideoUpdate::Advance {
                direction: 1,
                steps: 1,
            });
            self.stats.published += 1;
            // A stopped PlayChoice timer can return without advancing the machine.
            if is_recording && self.app.host.frame_count() != before {
                self.queue_record_frame(current, count);
            }
        }
        if let Some(frame) = stop_frame_index {
            self.report_tip(
                tf("tip.movie.stop_frame", &[("frame", &frame.to_string())]),
                false,
            );
        }
        if movie_finished {
            self.report_error(t("movie.finished"));
            self.report_tip(t("movie.finished"), false);
        }
        Ok(())
    }

    fn at_advance_limit(&self) -> bool {
        self.advance_limit
            .is_some_and(|limit| self.stats.completed >= limit)
    }

    fn queue_record_frame(&self, current: RgbaFrame, count: usize) {
        let mut queue = self.queue.inner.lock().expect("record queue poisoned");
        if queue.recording {
            queue.last_produced_seq += 1;
            let frame = QueuedRecordFrame {
                frame_seq: queue.last_produced_seq,
                frame: current,
                nsf: self.app.media.nsf_frame(&self.audio.spectrum),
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
                    Ok(Command::Action(action)) => {
                        // Commands may inspect or replace the current timeline.
                        self.flush_fast_video();
                        action(self);
                    }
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
            // With no PlayChoice credit the machine is frozen. Poll coin
            // inputs at normal speed instead of spinning on empty steps.
            let effective_fast = effective_fast
                .filter(|&speed| speed != 0 || self.app.media.playchoice_seconds != Some(0));
            let speed = (effective_fast, effective_slow, rewind);
            waiter.set_active(active && effective_fast != Some(0));
            if was_active != active || previous_speed != speed || self.frame_advance {
                self.flush_fast_video();
                if previous_speed.2 != rewind {
                    self.publish_current(VideoUpdate::Discontinuity);
                }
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
            if self.at_advance_limit() {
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
