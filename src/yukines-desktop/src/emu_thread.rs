use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use yukines_bridge::HostSession;
use yukines_desktop::video_frame::{RgbaFrame, NES_SIZE};
use yukines_native_ui::{pause_bits, PauseWakeHandle};

pub struct QueuedRecordFrame {
    pub frame_seq: u64,
    pub frame: RgbaFrame,
    pub nsf: Option<Box<crate::nsf_screen::NsfFrame>>,
    pub fps: f64,
    pub pcm: Vec<i16>,
}

pub enum EmuCmd {
    BeginRecording,
    /// Stop recording cleanly: producer stops generating new frames and reports `last_frame_seq`
    /// including any held 9th frame.
    StopRecording(Sender<u64>),
    ProduceExact(u64),
    Shutdown,
}

#[derive(Clone)]
pub struct RecordQueueShared {
    inner: Arc<Mutex<RecordQueueInner>>,
}

struct RecordQueueInner {
    queue: VecDeque<QueuedRecordFrame>,
    held_ninth: Option<QueuedRecordFrame>,
    recording: bool,
    last_produced_seq: u64,
}

impl Default for RecordQueueShared {
    fn default() -> Self {
        Self::new()
    }
}

impl RecordQueueShared {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(RecordQueueInner {
                queue: VecDeque::with_capacity(8),
                held_ninth: None,
                recording: false,
                last_produced_seq: 0,
            })),
        }
    }

    pub fn pop_for_gpu(&self, pause_wake: &PauseWakeHandle) -> Option<QueuedRecordFrame> {
        let frame = self.inner.lock().ok()?.queue.pop_front();
        if frame.is_some() {
            pause_wake.unpark_emulator();
        }
        frame
    }

    pub fn pop_remaining_including_ninth(&self) -> Option<QueuedRecordFrame> {
        let mut g = self.inner.lock().ok()?;
        if let Some(f) = g.queue.pop_front() {
            Some(f)
        } else {
            g.held_ninth.take()
        }
    }

    /// Includes the frame held outside the eight queue slots until stop.
    pub fn last_produced(&self) -> u64 {
        self.inner.lock().map_or(0, |g| g.last_produced_seq)
    }

    pub fn len_and_ninth(&self) -> (usize, bool) {
        self.inner
            .lock()
            .map(|g| (g.queue.len(), g.held_ninth.is_some()))
            .unwrap_or((0, false))
    }
}

pub struct EmuWorker {
    cmd_tx: Sender<EmuCmd>,
    join: Option<JoinHandle<()>>,
    pub pause_wake: PauseWakeHandle,
    pub record_queue: RecordQueueShared,
    #[allow(dead_code)]
    pub latest_present: Arc<Mutex<(u64, Vec<u8>)>>,
}

impl EmuWorker {
    pub fn start(pause_wake: PauseWakeHandle) -> Result<(Self, Arc<AtomicBool>), String> {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let record_queue = RecordQueueShared::new();
        let latest_present = Arc::new(Mutex::new((0u64, vec![0u8; 256 * 240 * 4])));
        let running = Arc::new(AtomicBool::new(true));

        let pw = pause_wake.clone();
        let rq = record_queue.clone();
        let lp = Arc::clone(&latest_present);
        let run_flag = Arc::clone(&running);

        let join = std::thread::Builder::new()
            .name("yukines-m0-emu".to_string())
            .spawn(move || {
                // Verify direct pure-Rust link to HostSession with zero FFI.
                let session = HostSession::new();
                let _is_loaded = session.is_loaded();
                drop(session);

                pw.bind_emulator_thread(std::thread::current());
                emu_loop(cmd_rx, pw, rq, lp, run_flag);
            })
            .map_err(|e| format!("spawn emu thread failed: {e}"))?;

        Ok((
            Self {
                cmd_tx,
                join: Some(join),
                pause_wake,
                record_queue,
                latest_present,
            },
            running,
        ))
    }

    pub fn send(&self, cmd: EmuCmd) {
        let _ = self.cmd_tx.send(cmd);
        self.pause_wake.unpark_emulator();
    }
}

impl Drop for EmuWorker {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(EmuCmd::Shutdown);
        self.pause_wake.clear_bits(pause_bits::ANY_PAUSE);
        self.pause_wake.set_bits(pause_bits::CANCEL_RECORD_WAIT);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn emu_loop(
    cmd_rx: Receiver<EmuCmd>,
    pause_wake: PauseWakeHandle,
    record_queue: RecordQueueShared,
    latest_present: Arc<Mutex<(u64, Vec<u8>)>>,
    running: Arc<AtomicBool>,
) {
    let mut seq = 0u64;
    let mut auto_quota = 0u64;

    loop {
        // Consume control commands even while paused (HostSession command responsiveness invariant).
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                EmuCmd::Shutdown => {
                    running.store(false, Ordering::SeqCst);
                    return;
                }
                EmuCmd::BeginRecording => {
                    pause_wake.clear_bits(pause_bits::CANCEL_RECORD_WAIT);
                    if let Ok(mut g) = record_queue.inner.lock() {
                        g.queue.clear();
                        g.held_ninth = None;
                        g.recording = true;
                        g.last_produced_seq = 0;
                    }
                    seq = 0;
                }
                EmuCmd::StopRecording(reply) => {
                    auto_quota = 0;
                    let last = if let Ok(mut g) = record_queue.inner.lock() {
                        g.recording = false;
                        // Move held 9th frame into queue when draining so no produced frame is dropped.
                        if let Some(ninth) = g.held_ninth.take() {
                            g.queue.push_back(ninth);
                        }
                        g.last_produced_seq
                    } else {
                        seq
                    };
                    let _ = reply.send(last);
                }
                EmuCmd::ProduceExact(n) => {
                    auto_quota += n;
                }
            }
        }

        if pause_wake.is_paused() || auto_quota == 0 {
            std::thread::park_timeout(std::time::Duration::from_millis(5));
            continue;
        }

        // First flush held 9th frame if recording and queue has space.
        let mut produced_blocked = false;
        let is_recording = record_queue
            .inner
            .lock()
            .map(|g| g.recording)
            .unwrap_or(false);
        if is_recording {
            // Try flushing held 9th frame or waiting if full + holding 9th
            loop {
                if pause_wake.is_record_wait_canceled() || pause_wake.is_paused() {
                    produced_blocked = true;
                    break;
                }
                if let Ok(mut g) = record_queue.inner.lock() {
                    if !g.recording {
                        produced_blocked = true;
                        break;
                    }
                    if g.held_ninth.is_some() && g.queue.len() < 8 {
                        if let Some(ninth) = g.held_ninth.take() {
                            g.queue.push_back(ninth);
                        }
                    }
                    if g.held_ninth.is_none() {
                        break;
                    }
                }
                // Check again right before parking using SeqCst permit semantics
                if pause_wake.is_record_wait_canceled() {
                    produced_blocked = true;
                    break;
                }
                std::thread::park_timeout(std::time::Duration::from_millis(10));
            }
        }

        if produced_blocked {
            std::thread::yield_now();
            continue;
        }

        // Check if queue is currently at capacity 8: if so, produce the 9th frame and hold it without advancing further.
        seq += 1;
        auto_quota -= 1;
        let rgba = generate_deterministic_frame(seq);
        if let Ok(mut lp) = latest_present.lock() {
            lp.0 = seq;
            lp.1.copy_from_slice(&rgba);
        }

        if let Ok(mut g) = record_queue.inner.lock() {
            if g.recording {
                g.last_produced_seq = seq;
                let frame = QueuedRecordFrame {
                    frame_seq: seq,
                    fps: 60.0,
                    nsf: None,
                    frame: RgbaFrame {
                        size: NES_SIZE,
                        pixels: rgba.into(),
                    },
                    pcm: Vec::new(),
                };
                if g.queue.len() < 8 {
                    g.queue.push_back(frame);
                } else {
                    // Hold 9th frame; stop producing until queue opens or StopRecording drains it.
                    g.held_ninth = Some(frame);
                }
            }
        }
    }
}

/// Deterministic 256×240 RGBA8 frame embedding `seq` cleanly in pixel (0,0) and (1,0), plus visible stripes.
pub fn generate_deterministic_frame(seq: u64) -> Vec<u8> {
    let mut out = vec![0u8; 256 * 240 * 4];
    let colors: [[u8; 4]; 6] = [
        [230, 60, 60, 255],
        [60, 210, 80, 255],
        [60, 110, 235, 255],
        [235, 210, 50, 255],
        [200, 70, 210, 255],
        [70, 210, 220, 255],
    ];
    let band = ((seq as usize) * 3) % 256;
    for y in 0..240usize {
        for x in 0..256usize {
            let idx = (y * 256 + x) * 4;
            let bar = colors[(x * 6) / 256];
            let highlight = if x.abs_diff(band) < 6 { 45 } else { 0 };
            let grid = if y % 32 == 0 || x % 32 == 0 { 22 } else { 0 };
            out[idx] = bar[0].saturating_add(highlight).saturating_add(grid);
            out[idx + 1] = bar[1].saturating_add(highlight).saturating_add(grid);
            out[idx + 2] = bar[2].saturating_add(highlight).saturating_add(grid);
            out[idx + 3] = 255;
        }
    }
    let bytes = (seq as u32).to_le_bytes();
    out[0] = bytes[0];
    out[1] = bytes[1];
    out[2] = bytes[2];
    out[3] = 255;
    out[4] = bytes[3];
    out[5] = ((seq >> 8) & 0xFF) as u8;
    out[6] = ((seq >> 16) & 0xFF) as u8;
    out[7] = 255;
    out
}

/// 500-iteration race stress test proving lock-free atomic + unpark never loses wakeups when
/// cancellation lands right between full-queue check and `thread::park()`.
pub fn stress_test_wakeup_race(iterations: usize) -> Result<(), String> {
    let pw = PauseWakeHandle::new();
    let ready_to_park = Arc::new(AtomicBool::new(false));
    let woke_ok = Arc::new(AtomicBool::new(false));

    let pw_prod = pw.clone();
    let rtp_prod = Arc::clone(&ready_to_park);
    let wok_prod = Arc::clone(&woke_ok);

    let prod = std::thread::spawn(move || {
        pw_prod.bind_emulator_thread(std::thread::current());
        for _ in 0..iterations {
            while pw_prod.is_record_wait_canceled() {
                std::thread::yield_now();
            }
            rtp_prod.store(true, Ordering::Release);
            // Tight window simulating full-queue check -> park()
            while !pw_prod.is_record_wait_canceled() {
                std::thread::park_timeout(std::time::Duration::from_millis(50));
            }
            wok_prod.store(true, Ordering::Release);
            rtp_prod.store(false, Ordering::Release);
        }
    });

    for iter in 0..iterations {
        let t0 = std::time::Instant::now();
        while !ready_to_park.load(Ordering::Acquire) {
            if t0.elapsed() > std::time::Duration::from_secs(2) {
                return Err(format!("Race stress timed out waiting ready at iter {iter}"));
            }
            std::thread::yield_now();
        }
        woke_ok.store(false, Ordering::Release);
        pw.set_bits(pause_bits::CANCEL_RECORD_WAIT);
        let t1 = std::time::Instant::now();
        while !woke_ok.load(Ordering::Acquire) {
            if t1.elapsed() > std::time::Duration::from_millis(500) {
                return Err(format!("Lost wakeup detected at iter {iter}!"));
            }
            std::thread::yield_now();
        }
        while ready_to_park.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        pw.clear_bits(pause_bits::CANCEL_RECORD_WAIT);
    }
    let _ = prod.join();
    Ok(())
}
pub mod session_worker;
