//! One bounded timeline for held rewind, preview, takeover and clip export.
//! Positions are frame boundaries. Input at N advances the machine to N+1.
use crate::{
    config::Config,
    i18n::t,
    movie::{Inputs, Movie, Sample},
};
use std::collections::VecDeque;
use yukines_bridge::{FrameInput, HostSession, RewindBuffer};

pub const DURATIONS: [i64; 8] = [0, 30, 60, 180, 300, 600, 900, 1800];
pub const LIMITS: [i64; 6] = [4, 8, 16, 32, 64, 128];
pub const STRIDE: usize = 6;

struct Segment {
    start: usize,
    inputs: Inputs,
    states: RewindBuffer,
}
impl Segment {
    fn bytes(&self) -> usize {
        self.states.memory_bytes() + self.inputs.bytes()
    }
}

pub struct History {
    segments: VecDeque<Segment>,
    sealed_bytes: usize,
    oldest: usize,
    head: usize,
    seconds: usize,
    limit: usize,
    force_split: bool,
}

impl Default for History {
    fn default() -> Self {
        Self::new(300, 16 << 20)
    }
}

fn missing() -> String {
    t("history.empty")
}

impl History {
    pub fn new(seconds: usize, limit: usize) -> Self {
        Self {
            segments: VecDeque::new(),
            sealed_bytes: 0,
            oldest: 0,
            head: 0,
            seconds,
            limit,
            force_split: false,
        }
    }
    pub fn configure(&mut self, cfg: &Config, fps: f64) {
        self.seconds = cfg.int("HistorySeconds", 300).clamp(0, 1800) as usize;
        self.limit = (cfg.int("HistoryMemoryMiB", 16).clamp(4, 128) as usize) << 20;
        if self.seconds == 0 {
            self.clear();
        } else if fps > 0.0 {
            self.trim(fps);
        }
    }
    pub fn clear(&mut self) {
        *self = Self::new(self.seconds, self.limit);
    }
    /// Starts a fresh checkpoint segment on the next frame so a host-side
    /// counter reset (such as clearing the lag counter) survives later seeks.
    pub fn split_next_frame(&mut self) {
        if !self.is_empty() {
            self.force_split = true;
        }
    }
    pub fn len(&self) -> usize {
        self.head - self.oldest
    }
    pub fn is_empty(&self) -> bool {
        self.head == self.oldest
    }
    pub fn bytes(&self) -> usize {
        self.sealed_bytes
            + self.segments.capacity() * std::mem::size_of::<Segment>()
            + self.segments.back().map_or(0, Segment::bytes)
    }
    fn trim(&mut self, fps: f64) {
        self.oldest = self.oldest.max(
            self.head
                .saturating_sub((fps * self.seconds as f64).round() as usize),
        );
        while self.segments.len() > 1
            && (self.segments[1].start <= self.oldest || self.bytes() > self.limit)
        {
            let segment = self.segments.pop_front().unwrap();
            self.sealed_bytes -= segment.bytes();
            self.oldest = self.oldest.max(self.segments[0].start);
        }
        if self.bytes() > self.limit {
            self.clear();
        }
    }

    /// Called before applying real input. Start a new chain every ten seconds
    /// to bound random access cost even with a half-hour history.
    pub fn before_frame(&mut self, host: &HostSession) -> Result<(), String> {
        if self.seconds == 0 {
            return Ok(());
        }
        let span = (host.target_fps() * 10.0).round() as usize;
        // Split large machine states sooner so eviction can retain the
        // newest frames even when ten seconds would exceed the budget.
        if self.force_split
            || self.segments.back().is_none_or(|s| {
                s.inputs.len() >= span || (s.inputs.len() % STRIDE == 0 && s.bytes() > self.limit / 3)
            })
        {
            self.force_split = false;
            if let Some(s) = self.segments.back_mut() {
                s.states.seal();
                self.sealed_bytes += s.bytes();
            }
            self.segments.push_back(Segment {
                start: self.head,
                inputs: Inputs::default(),
                states: RewindBuffer::new(),
            });
        }
        let segment = self.segments.back_mut().unwrap();
        if segment.inputs.len() % STRIDE == 0 {
            let mut buf = segment.states.take_scratch();
            host.save_replay_into(&mut buf).map_err(|e| e.to_string())?;
            segment.states.push(self.head as i64, buf, span + 1);
        }
        Ok(())
    }

    pub fn after_frame(&mut self, input: FrameInput, fps: f64) {
        if let Some(s) = self.segments.back_mut() {
            s.inputs.push(Sample { input, command: 0 });
            self.head += 1;
            self.trim(fps);
        }
    }

    fn seek(&self, host: &mut HostSession, position: usize) -> Result<(), String> {
        if position > self.len() {
            return Err(missing());
        }
        let end = self.oldest + position;
        let segment = self
            .segments
            .iter()
            .rev()
            .find(|s| s.start < end)
            .or_else(|| self.segments.front())
            .ok_or_else(missing)?;
        let (at, state) = segment
            .states
            .snapshot_before(end.max(segment.start + 1) as i64)
            .ok_or_else(missing)?;
        host.load_replay(&state).map_err(|e| e.to_string())?;
        for i in at as usize..end {
            let sample = segment.inputs.at(i - segment.start).ok_or_else(missing)?;
            host.apply_input(&sample.input).map_err(|e| e.to_string())?;
            host.step_frame().map_err(|e| e.to_string())?;
            host.read_audio_stereo_frames().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Read-only operations restore the live machine even on a failed seek.
    pub fn inspect<T>(
        &self,
        host: &mut HostSession,
        position: usize,
        read: impl FnOnce(&HostSession) -> Result<T, String>,
    ) -> Result<T, String> {
        host.inspect_replay(|host| {
            self.seek(host, position)?;
            read(host)
        })
    }

    pub fn clip(&self, host: &mut HostSession, start: usize, end: usize) -> Result<Movie, String> {
        if start >= end || end > self.len() {
            return Err(t("history.range"));
        }
        let mut movie = self.inspect(host, start, |h| Movie::new(h, false))?;
        for s in &self.segments {
            let a = (self.oldest + start).saturating_sub(s.start);
            let b = (self.oldest + end)
                .saturating_sub(s.start)
                .min(s.inputs.len());
            for i in a..b {
                movie.frames.push(s.inputs.at(i).ok_or_else(missing)?);
            }
        }
        Ok(movie)
    }

    /// Commit only after reconstructing the requested frame successfully.
    pub fn takeover(
        &mut self,
        host: &mut HostSession,
        position: usize,
    ) -> Result<FrameInput, String> {
        if position == 0 || position > self.len() {
            return Err(missing());
        }
        let live = host.save_replay().map_err(|e| e.to_string())?;
        if let Err(err) = self.seek(host, position) {
            host.load_replay(&live).map_err(|e| e.to_string())?;
            return Err(err);
        }
        self.head = self.oldest + position;
        while self.segments.back().is_some_and(|s| s.start >= self.head) {
            self.segments.pop_back();
            self.sealed_bytes -= self.segments.back().unwrap().bytes();
        }
        let last = self.segments.back_mut().unwrap();
        let count = self.head - last.start;
        last.inputs.truncate(count);
        last.states.truncate_after(self.head as i64 - 1);
        Ok(last.inputs.at(count - 1).unwrap().input)
    }
}
