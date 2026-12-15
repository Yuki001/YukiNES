//! Stateful processing at the host PCM rate. Playback clock corrections are
//! separate from effects so recordings always retain their native time base.
use crate::{config::Config, wav_writer::AudioFormat};
use std::f32::consts::TAU;

pub struct Profile {
    pub label: &'static str,
    pub cutoff: u32,
    pub expansion_percent: u16,
}

// Approximate output paths. Zero cutoff bypasses the extra low-pass stage.
pub const PROFILES: [Profile; 5] = [
    Profile {
        label: "default",
        cutoff: 0,
        expansion_percent: 100,
    },
    Profile {
        label: "rf",
        cutoff: 3183,
        expansion_percent: 75,
    },
    Profile {
        label: "rp2a03g",
        cutoff: 4800,
        expansion_percent: 80,
    },
    Profile {
        label: "av",
        cutoff: 15392,
        expansion_percent: 133,
    },
    Profile {
        label: "twin",
        cutoff: 10000,
        expansion_percent: 80,
    },
];

pub fn profile(cfg: &Config) -> &'static Profile {
    PROFILES
        .get(cfg.int("AudioProfile", 0) as usize)
        .unwrap_or(&PROFILES[0])
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Effects {
    format: AudioFormat,
    cutoff: u32,
    crossfeed: bool,
    reverb: bool,
    eq: [i32; 3],
}

impl Effects {
    pub fn new(cfg: &Config, format: AudioFormat) -> Self {
        Self {
            format,
            cutoff: profile(cfg).cutoff,
            crossfeed: format.channels == 2 && cfg.flag("AudioCrossfeed", false),
            reverb: cfg.flag("AudioReverb", false),
            eq: ["EqBassDb", "EqMidDb", "EqTrebleDb"].map(|key| cfg.int(key, 0).clamp(-12, 12)),
        }
    }
}

#[derive(Default)]
struct Comb {
    delay: Vec<f32>,
    pos: usize,
    damped: f32,
}

impl Comb {
    fn tick(&mut self, input: f32) -> f32 {
        let echo = self.delay[self.pos];
        self.damped += 0.55 * (echo - self.damped);
        self.delay[self.pos] = input + self.damped * 0.62;
        self.pos = (self.pos + 1) % self.delay.len();
        echo
    }
}

#[derive(Default)]
struct Channel {
    filtered: f32,
    low: f32,
    mid: f32,
    room: [Comb; 4],
}

pub struct Processor {
    options: Effects,
    channels: [Channel; 2],
    difference: f32,
    coefficients: [f32; 4],
    gains: [f32; 3],
}

impl Processor {
    pub fn new(options: Effects) -> Self {
        let rate = options.format.rate as f32;
        let mut channels = [Channel::default(), Channel::default()];
        if options.reverb {
            for (side, channel) in channels.iter_mut().enumerate() {
                for (comb, ms) in channel.room.iter_mut().zip([29.7, 37.1, 41.1, 43.7]) {
                    let len = ((ms + side as f32 * 1.3) * rate / 1000.0).round() as usize;
                    comb.delay.resize(len.max(1), 0.0);
                }
            }
        }
        Self {
            options,
            channels,
            difference: 0.0,
            coefficients: [options.cutoff as f32, 250.0, 4000.0, 700.0]
                .map(|hz| 1.0 - (-TAU * hz / rate).exp()),
            gains: options.eq.map(|db| 10.0_f32.powf(db as f32 / 20.0)),
        }
    }

    pub fn configure(&mut self, options: Effects) {
        if self.options != options {
            *self = Self::new(options);
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.options);
    }

    pub fn process(&mut self, pcm: &mut [i16]) {
        let opts = self.options;
        if opts.cutoff == 0 && opts.eq == [0; 3] && !opts.crossfeed && !opts.reverb {
            return;
        }
        let [lpf, bass, treble, feed] = self.coefficients;
        let [lo, mid, hi] = self.gains;
        for frame in pcm.chunks_exact_mut(usize::from(opts.format.channels)) {
            let mut out = [0.0; 2];
            for (i, sample) in frame.iter().enumerate() {
                let channel = &mut self.channels[i];
                let mut x = f32::from(*sample);
                if opts.cutoff != 0 {
                    channel.filtered += lpf * (x - channel.filtered);
                    x = channel.filtered;
                }
                if opts.eq != [0; 3] {
                    // Complementary bands sum to the original at unity gain.
                    channel.low += bass * (x - channel.low);
                    channel.mid += treble * (x - channel.mid);
                    x = lo * channel.low
                        + mid * (channel.mid - channel.low)
                        + hi * (x - channel.mid);
                }
                if opts.reverb {
                    let echo: f32 = channel.room.iter_mut().map(|comb| comb.tick(x)).sum();
                    x = 0.85 * x + 0.04 * echo;
                }
                out[i] = x;
            }
            if opts.crossfeed {
                // Feed only the low-frequency difference across the headphones.
                self.difference += feed * (out[0] - out[1] - self.difference);
                out[0] -= 0.22 * self.difference;
                out[1] += 0.22 * self.difference;
            }
            for (dest, value) in frame.iter_mut().zip(out) {
                *dest = value.round() as i16;
            }
        }
    }
}

/// Input consumption relative to nominal rate. Average out the SDL device
/// callback cadence before applying a bounded proportional correction.
#[derive(Default)]
pub struct RateControl {
    error_ms: f32,
}

impl RateControl {
    pub fn ratio(&mut self, queued_ms: f32, target_ms: f32) -> f32 {
        self.error_ms += 0.08 * (queued_ms - target_ms - self.error_ms);
        1.0 + (self.error_ms * 0.00025).clamp(-0.005, 0.005)
    }
}
