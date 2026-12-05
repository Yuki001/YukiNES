use std::path::Path;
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
    pub opens: u64,
}

pub struct Audio {
    pub stats: AudioStats,
    pub format: AudioFormat,
    pub spectrum: [f32; SPECTRUM_BAR_COUNT],
    pub wav: Option<WavWriter>,
    analyzer: NsfSpectrumAnalyzer,
    stream: Option<AudioStream>,
    subsystem: Option<AudioSubsystem>,
    pending: Vec<i16>,
    resumed: bool,
    underrun_active: bool,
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
            pending: Vec::new(),
            resumed: false,
            underrun_active: false,
        }
    }

    pub fn restart(&mut self, enabled: bool, name: &str) -> Result<(), String> {
        let _ = self.reset();
        self.stream = None;
        if enabled {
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
        }
        Ok(())
    }

    pub fn reset(&mut self) -> Result<(), String> {
        self.stats.generation += 1;
        self.pending.clear();
        self.analyzer.reset();
        self.spectrum.fill(0.0);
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

    pub fn fan_out(&mut self, samples: &[i16], playback: bool, nsf: bool) -> Result<(), String> {
        if let Some(wav) = &self.wav {
            if let Err(error) = wav.append(samples) {
                self.stop_wav()?;
                return Err(error);
            }
        }
        if nsf {
            self.analyze(samples);
        }
        if !playback {
            return Ok(());
        }
        let Some(stream) = &self.stream else {
            return Ok(());
        };

        let queued = stream.queued_bytes()?;
        self.stats.min_bytes = Some(self.stats.min_bytes.map_or(queued, |min| min.min(queued)));
        self.stats.max_bytes = self.stats.max_bytes.max(queued);
        let low = self
            .format
            .frames_to_bytes(self.format.rate as usize * 25 / 1000);
        let high = self
            .format
            .frames_to_bytes(self.format.rate as usize * 95 / 1000);
        if queued < low {
            self.stats.low_hits += 1;
        }
        if queued >= high {
            self.stats.high_hits += 1;
            // Bound playback latency. WAV and the analyzer have already received the frame.
            self.pending.clear();
            return Ok(());
        }
        let underrun = self.resumed && queued == 0;
        if underrun && !self.underrun_active {
            self.stats.underruns += 1;
        }
        self.underrun_active = underrun;

        self.pending.extend_from_slice(samples);
        let block = 256 * usize::from(self.format.channels);
        let complete = self.pending.len() / block * block;
        for data in self.pending[..complete].chunks_exact(block) {
            stream.put(data)?;
        }
        self.pending.drain(..complete);
        if !self.resumed && stream.queued_bytes()? >= low * 2 {
            stream.resume()?;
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
