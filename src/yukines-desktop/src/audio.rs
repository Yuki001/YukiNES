use std::path::Path;
use std::time::Instant;
use yukines_desktop::audio_effects::{Effects, Processor, RateControl};
use yukines_desktop::config::Config;
use yukines_desktop::nsf_screen::{NsfSpectrumAnalyzer, SPECTRUM_BAR_COUNT};
use yukines_desktop::wav_writer::{AudioFormat, WavWriter};
use yukines_native_ui::sdl_audio::{AudioStream, AudioSubsystem};

#[derive(Debug, Default)]
pub struct AudioStats {
    pub generation: u64,
    pub min_bytes: Option<usize>,
    pub max_bytes: usize,
    pub low_hits: u64,
    pub high_hits: u64,
    pub underruns: u64,
    pub rate_adjustments: u64,
    pub opens: u64,
    pub resumes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Playback {
    Silent,
    Normal,
    Fast(u32),
    Slow(f32),
}

pub struct Audio {
    pub stats: AudioStats,
    pub format: AudioFormat,
    pub spectrum: [f32; SPECTRUM_BAR_COUNT],
    pub wav: Option<WavWriter>,
    analyzer: NsfSpectrumAnalyzer,
    stream: Option<AudioStream>,
    subsystem: Option<AudioSubsystem>,
    processor: Processor,
    rate_control: RateControl,
    dynamic_rate: bool,
    target_ms: f32,
    background_gain: f32,
    fast_gain: f32,
    slow_gain: f32,
    last_fast: Option<Instant>,
    fast_ratio: f32,
    resumed: bool,
    underrun_active: bool,
}

impl Default for Audio {
    fn default() -> Self {
        Self::new()
    }
}

impl Audio {
    pub fn new() -> Self {
        Self {
            stats: AudioStats::default(),
            format: AudioFormat::new(48_000, false),
            spectrum: [0.0; SPECTRUM_BAR_COUNT],
            wav: None,
            analyzer: NsfSpectrumAnalyzer::new(),
            stream: None,
            subsystem: None,
            processor: Processor::new(Effects::new(
                &Config::default(),
                AudioFormat::new(48_000, false),
            )),
            rate_control: RateControl::default(),
            dynamic_rate: false,
            target_ms: 50.0,
            background_gain: 1.0,
            fast_gain: 0.0,
            slow_gain: 1.0,
            last_fast: None,
            fast_ratio: 1.0,
            resumed: false,
            underrun_active: false,
        }
    }

    pub fn configure(&mut self, format: AudioFormat, cfg: &Config) {
        self.format = format;
        self.processor.configure(Effects::new(cfg, format));
        self.dynamic_rate = cfg.flag("VideoVSync", false) && cfg.flag("DynamicRateControl", false);
        self.target_ms = 50.0 * cfg.number("BufferFactor", 1.0).clamp(0.5, 4.0) as f32;
        self.background_gain = cfg.int("BackgroundVolume", 100).clamp(0, 100) as f32 / 100.0;
        self.slow_gain = cfg.int("SlowMotionVolume", 100).clamp(0, 100) as f32 / 100.0;
        self.fast_gain = cfg.int("FastForwardVolume", 0).clamp(0, 100) as f32 / 100.0;
        self.rate_control = RateControl::default();
    }

    pub fn set_output(&mut self, enabled: bool, name: &str) -> Result<(), String> {
        let _ = self.reset();
        self.stream = None;
        if enabled {
            self.open(name)?;
        }
        Ok(())
    }

    /// Refresh an unchanged output after a device notification. Both logical
    /// streams are paused, so SDL can keep a shared physical device open
    /// without playing any queued samples from the previous stream.
    pub fn refresh_output(&mut self, name: &str) -> Result<(), String> {
        if self.reset().is_err() {
            self.stream = None;
        }
        match self.open(name) {
            Err(_) if self.stream.is_some() => {
                // Exclusive backends may need the original close-first order.
                self.stream = None;
                self.open(name)
            }
            result => result,
        }
    }

    fn open(&mut self, name: &str) -> Result<(), String> {
        if self.subsystem.is_none() {
            self.subsystem = Some(AudioSubsystem::init()?);
        }
        let subsystem = self.subsystem.as_ref().expect("SDL audio initialized");
        self.stream = Some(subsystem.open(
            self.format.rate as i32,
            i32::from(self.format.channels),
            name,
        )?);
        self.stats.opens += 1;
        Ok(())
    }

    pub fn reset(&mut self) -> Result<(), String> {
        self.processor.reset();
        self.analyzer.reset();
        self.spectrum.fill(0.0);
        self.clear_playback()
    }

    pub fn clear_playback(&mut self) -> Result<(), String> {
        self.stats.generation += 1;
        self.rate_control = RateControl::default();
        self.last_fast = None;
        self.fast_ratio = 1.0;
        self.resumed = false;
        self.underrun_active = false;
        self.stream
            .as_ref()
            .map_or(Ok(()), AudioStream::clear_and_pause)
    }

    pub fn start_wav(&mut self, path: &Path) -> Result<(), String> {
        self.stop_wav()?;
        self.wav = Some(
            WavWriter::start(path, self.format).map_err(|e| format!("{}: {e}", path.display()))?,
        );
        Ok(())
    }

    pub fn stop_wav(&mut self) -> Result<(), String> {
        self.wav.take().map_or(Ok(()), WavWriter::finish)
    }

    /// Playback gain, frequency ratio and queued input bytes per millisecond.
    pub fn playback_params(
        &mut self,
        playback: Playback,
        background: bool,
        sample_count: usize,
    ) -> Option<(f32, f32, f32)> {
        let mut gain = if background {
            self.background_gain
        } else {
            1.0
        };
        let speed = match playback {
            Playback::Silent => return None,
            Playback::Normal => 1.0,
            Playback::Slow(ratio) => {
                if self.slow_gain == 0.0 {
                    return None;
                }
                gain = gain.min(self.slow_gain);
                ratio
            }
            Playback::Fast(speed) => {
                if self.fast_gain == 0.0 {
                    return None;
                }
                gain = gain.min(self.fast_gain);
                if speed != 0 {
                    speed as f32
                } else {
                    // Uncapped fast-forward and disk loads have no fixed multiplier.
                    let now = Instant::now();
                    if let Some(last) = self.last_fast.replace(now) {
                        let duration = sample_count as f32
                            / f32::from(self.format.channels)
                            / self.format.rate as f32;
                        let elapsed = (now - last).as_secs_f32().max(f32::EPSILON);
                        let measured = (duration / elapsed).clamp(1.0, 100.0);
                        self.fast_ratio += 0.15 * (measured - self.fast_ratio);
                    }
                    self.fast_ratio
                }
            }
        };
        // SDL reports queued input bytes, before gain and resampling.
        let bytes_per_ms =
            self.format.frames_to_bytes(self.format.rate as usize) as f32 * speed / 1000.0;
        Some((gain, speed, bytes_per_ms))
    }

    pub fn fan_out(
        &mut self,
        samples: &mut [i16],
        playback: Playback,
        background: bool,
        nsf: bool,
    ) -> Result<(), String> {
        self.processor.process(samples);
        if let Some(wav) = &self.wav {
            if let Err(error) = wav.append(samples) {
                self.stop_wav()?;
                return Err(error);
            }
        }
        if nsf {
            self.analyze(samples);
        }
        let Some((gain, speed, bytes_per_ms)) =
            self.playback_params(playback, background, samples.len())
        else {
            return Ok(());
        };
        let Some(stream) = &self.stream else {
            return Ok(());
        };

        let queued = stream.queued_bytes()?;
        self.stats.min_bytes = Some(self.stats.min_bytes.map_or(queued, |min| min.min(queued)));
        self.stats.max_bytes = self.stats.max_bytes.max(queued);
        let queued_ms = queued as f32 / bytes_per_ms;
        // At 1/8 speed one frame alone can exceed the entire normal buffer.
        // Leave room for the next frame and the device callback before resuming.
        let target_ms = if matches!(playback, Playback::Slow(_)) {
            self.target_ms
                .max(1.5 * std::mem::size_of_val(samples) as f32 / bytes_per_ms)
        } else {
            self.target_ms
        };
        let ratio = if self.dynamic_rate && self.resumed && matches!(playback, Playback::Normal) {
            self.rate_control.ratio(queued_ms, self.target_ms)
        } else {
            speed
        };
        stream.set_frequency_ratio(ratio)?;
        if matches!(playback, Playback::Normal) && ratio != 1.0 {
            self.stats.rate_adjustments += 1;
        }
        stream.set_gain(gain)?;
        if queued_ms < target_ms * 0.5 {
            self.stats.low_hits += 1;
        }
        // A speed change can put the paused prefill above the new limit.
        // Always let it start draining before dropping incoming frames.
        if self.resumed && queued_ms >= target_ms * 1.9 {
            self.stats.high_hits += 1;
            // Bound playback latency. WAV and the analyzer have already received the frame.
            return Ok(());
        }
        let underrun = self.resumed && queued == 0;
        if underrun && !self.underrun_active {
            self.stats.underruns += 1;
        }
        self.underrun_active = underrun;

        stream.put(samples)?;
        if !self.resumed && stream.queued_bytes()? as f32 >= target_ms * bytes_per_ms {
            stream.resume()?;
            self.stats.resumes += 1;
            self.resumed = true;
        }
        Ok(())
    }

    fn analyze(&mut self, samples: &[i16]) {
        self.analyzer
            .push(samples, self.format.rate, self.format.channels);
        self.spectrum = *self.analyzer.levels();
    }
}
