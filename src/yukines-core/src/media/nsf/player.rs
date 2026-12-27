//! Instruction-boundary playback scheduling and track transitions.
use super::{format, nsf2, EmuResult, Machine, NsfHeader, NsfTrack};
use crate::apu::Apu;
use crate::audio::{calibration, AudioChannel};
use crate::MachineCore;

// NSF chip flag order differs from the mixer's gain table.
const EXPANSIONS: [AudioChannel; 6] = [
    AudioChannel::Vrc6,
    AudioChannel::Vrc7,
    AudioChannel::Fds,
    AudioChannel::Mmc5,
    AudioChannel::Namco163,
    AudioChannel::Sunsoft5B,
];

/// Per-song timing defaults and automatic track selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NsfPlayback {
    /// Zero disables the time limit for untimed tracks.
    pub duration_ms: u32,
    pub fade_ms: u32,
    /// Zero disables automatic advancement on silence.
    pub silence_ms: u32,
    /// Pick a different playlist position when the track ends.
    pub shuffle: bool,
    /// Restart the current track instead of advancing, even when shuffle is enabled.
    pub repeat: bool,
}

impl Default for NsfPlayback {
    fn default() -> Self {
        Self {
            duration_ms: 180_000,
            fade_ms: 5_000,
            silence_ms: 5_000,
            shuffle: false,
            repeat: false,
        }
    }
}

pub struct NsfPlayer {
    pub header: NsfHeader,
    pub data: Vec<u8>,
    /// One-based position within the playlist.
    pub current_song: i32,
    pub initialized: bool,
    pub playback: NsfPlayback,
    pub elapsed_ms: u64,
    channel_swing: [f32; 11],
    start_cycle: i64,
    next_play: f64,
    last_sound: i64,
    in_nmi: bool,
}

impl NsfPlayer {
    pub fn new(file: &[u8]) -> EmuResult<Self> {
        let (header, program) = format::parse(file)?;
        Ok(Self {
            current_song: header.starting_song,
            header,
            data: program.to_vec(),
            initialized: false,
            playback: NsfPlayback::default(),
            elapsed_ms: 0,
            channel_swing: [0.0; 11],
            start_cycle: 0,
            last_sound: 0,
            next_play: 0.0,
            in_nmi: false,
        })
    }

    pub fn machine(&self) -> Machine {
        let meta = &self.header.metadata;
        let region = if meta.regions != 0 {
            meta.preferred_region
                .unwrap_or_else(|| meta.regions.trailing_zeros() as u8)
        } else {
            u8::from(self.header.region == 1)
        };
        match region {
            1 => Machine::Pal,
            2 => Machine::Dendy,
            _ => Machine::Ntsc,
        }
    }

    pub fn select_song(&mut self, song: i32) {
        if (1..=self.header.total_songs).contains(&song) {
            self.current_song = song;
            self.initialized = false;
            self.elapsed_ms = 0;
            self.channel_swing.fill(0.0);
        }
    }

    fn next_song(&self) -> i32 {
        let total = self.header.total_songs;
        if self.playback.repeat || total == 1 {
            return self.current_song;
        }
        if self.playback.shuffle {
            // Sample the playlist, including repeated NSFe entries. Skip the current
            // position without retrying or sharing state with the emulated hardware.
            use std::hash::{BuildHasher, RandomState};
            let draw = RandomState::new().hash_one(self.current_song);
            let song = 1 + (draw % (total - 1) as u64) as i32;
            return song + i32::from(song >= self.current_song);
        }
        self.current_song % total + 1
    }

    pub fn current_track(&self) -> &NsfTrack {
        self.header
            .track(self.current_song)
            .expect("validated NSF track")
    }

    pub fn timing(&self) -> (Option<u32>, u32) {
        let track = self.current_track();
        let defaults = self.playback;
        (
            track
                .time_ms
                .or((defaults.duration_ms != 0).then_some(defaults.duration_ms)),
            track.fade_ms.unwrap_or(defaults.fade_ms),
        )
    }

    fn sample_channels(&self, core: &MachineCore) -> [f32; 11] {
        let apu = &core.bus.apu;
        let (p1, p2, t, n, d) = apu.dac_outputs::<false>();
        let mut sample = [0.0; 11];
        sample[..5].copy_from_slice(&[p1 as f32, p2 as f32, t as f32, n as f32, d as f32]);
        if self.header.chips != 0 && apu.enable_expansion {
            // Isolate each active chip through the mapper's read-only mix. This
            // preserves its DAC calibration and the selected N163 output mode.
            let mut solo = [0.0; AudioChannel::COUNT];
            for (bit, chip) in EXPANSIONS.iter().enumerate() {
                if self.header.chips & (1 << bit) != 0 && apu.channel_enabled[chip.index()] {
                    solo[chip.index()] = 1.0;
                    sample[5 + bit] = core.bus.cart.mix_expansion_audio(&solo);
                    solo[chip.index()] = 0.0;
                }
            }
        }
        sample
    }

    /// Peak-to-peak activity on a 0–15 scale, in APU order then NSF chip order.
    /// Apply the current mixer settings even if playback is paused.
    pub fn channel_levels(&self, apu: &Apu) -> [u8; 11] {
        let enabled = [
            apu.enable_pulse1, apu.enable_pulse2, apu.enable_triangle, apu.enable_noise, apu.enable_dmc,
        ];
        std::array::from_fn(|i| {
            let (channel, scale) = match i {
                0..=3 => (i, 1.0),
                4 => (i, 15.0 / 127.0),
                _ => (EXPANSIONS[i - 5].index(), apu.expansion_gain as f32 / calibration::PULSE_STEP),
            };
            if !enabled.get(i).copied().unwrap_or(apu.enable_expansion) || !apu.channel_enabled[channel] {
                return 0;
            }
            let level = self.channel_swing[i] * scale * apu.channel_volumes[channel] as f32 / 100.0;
            level.round().clamp(0.0, 15.0) as u8
        })
    }

    fn interval(&self, machine: Machine) -> f64 {
        let h = &self.header;
        let us = match machine {
            Machine::Ntsc => h.ntsc_speed,
            Machine::Dendy if h.dendy_speed != 0 => h.dendy_speed,
            _ => h.pal_speed,
        };
        if us == 0 {
            let fps = if machine == Machine::Ntsc {
                crate::machine::NTSC_FPS
            } else {
                crate::machine::PAL_FPS
            };
            machine.cpu_rate() / fps
        } else {
            f64::from(us) * machine.cpu_rate() / 1_000_000.0
        }
    }

    fn init_registers(&self, core: &mut MachineCore, y: u8) {
        core.cpu.a = self.header.physical_track(self.current_song);
        core.cpu.x = match core.bus.machine {
            Machine::Pal => 1,
            Machine::Dendy if self.header.metadata.regions != 0 => 2,
            _ => 0,
        };
        core.cpu.y = y;
        core.cpu.pc = nsf2::INIT;
    }

    pub fn init_song(&mut self, core: &mut MachineCore) {
        core.bus.ram[..0x800].fill(0);
        let ram = &mut core.bus.cart.data.wram;
        ram.fill(0);
        if !self.header.banked && self.header.load_addr < 0x8000 {
            let offset = usize::from(self.header.load_addr - 0x6000);
            if let Some(dst) = ram.get_mut(offset..) {
                let n = dst.len().min(self.data.len());
                dst[..n].copy_from_slice(&self.data[..n]);
            }
        }
        core.bus.cart.mapper.reset_nsf_fds_memory();
        core.bus.apu.reset_for_nsf();
        core.bus.ppu.nmi_asserted = false;
        let cycle = core.cpu.cycle;
        core.cpu = crate::cpu::Cpu6502::new();
        core.cpu.cycle = cycle;
        core.cpu.s = 0xfd;
        core.cpu.set_p(0x24);
        let continuous = self.header.features & nsf2::NON_RETURNING != 0;
        self.init_registers(core, if continuous { 0x80 } else { 0 });
        // The first INIT must return. Bound a broken file without truncating a
        // legitimate second INIT or resetting the stack at frame boundaries.
        while core.cpu.pc != nsf2::IDLE && core.cpu.cycle - cycle < 10_000_000 {
            core.step_cpu();
        }
        core.bus.apu.clear_samples();
        if core.cpu.pc != nsf2::IDLE {
            // A non-returning first INIT is malformed. Never stack a second call
            // on top of the unfinished one.
            core.cpu.pc = nsf2::IDLE;
            core.cpu.s = 0xfd;
        } else if continuous {
            self.init_registers(core, 0x81);
        }
        self.start_cycle = core.cpu.cycle;
        self.last_sound = self.start_cycle;
        self.next_play = self.start_cycle as f64;
        if continuous {
            self.next_play += self.interval(core.bus.machine);
        }
        self.elapsed_ms = 0;
        self.channel_swing.fill(0.0);
        self.in_nmi = false;
        self.initialized = true;
    }

    pub fn step_frame(&mut self, core: &mut MachineCore) {
        core.bus.ppu.overclock_before_nmi = 0;
        core.bus.ppu.overclock_extra_lines = 0;
        if !self.initialized {
            self.init_song(core);
        }
        let previous = core.bus.apu.begin_music_frame();
        let start = core.cpu.cycle;
        // A prime interval avoids repeatedly sampling the same pulse phase.
        // Measuring the swing removes held triangle and DMC DAC offsets.
        const METER_PERIOD: i64 = 97;
        let mut next_sample = start + METER_PERIOD;
        let mut low = self.sample_channels(core);
        let mut high = low;
        let interval = self.interval(core.bus.machine);
        let continuous = self.header.features & nsf2::NON_RETURNING != 0;
        let enabled = self.header.features & nsf2::NO_PLAY == 0;
        core.bus.ppu.frame_complete = false;
        while !core.bus.ppu.frame_complete {
            if enabled && core.cpu.cycle as f64 >= self.next_play {
                // Advance the deadline independent of instruction granularity.
                // A late PLAY skips missed calls instead of recursing.
                while self.next_play <= core.cpu.cycle as f64 {
                    self.next_play += interval;
                }
                if continuous {
                    if !self.in_nmi {
                        core.cpu.request_nmi();
                        self.in_nmi = true;
                    }
                } else if core.cpu.pc == nsf2::IDLE {
                    core.cpu.pc = nsf2::PLAY;
                }
            }
            let returning = self.in_nmi && core.cpu.pc == nsf2::NMI_RETURN;
            core.step_cpu();
            if core.cpu.cycle >= next_sample {
                for (i, value) in self.sample_channels(core).into_iter().enumerate() {
                    low[i] = low[i].min(value);
                    high[i] = high[i].max(value);
                }
                next_sample += METER_PERIOD;
            }
            if returning {
                self.in_nmi = false;
            }
        }
        self.channel_swing = std::array::from_fn(|i| high[i] - low[i]);
        self.finish_frame(core, start, previous);
    }

    fn finish_frame(&mut self, core: &mut MachineCore, start: i64, previous: usize) {
        let hz = core.bus.machine.cpu_rate();
        let clock = |cycle: i64| (cycle - self.start_cycle) as f64 * 1000.0 / hz;
        let start_ms = clock(start);
        let end_ms = clock(core.cpu.cycle);
        self.elapsed_ms = end_ms as u64;
        let (time, fade) = self.timing();
        let sample_ms = 1000.0 / f64::from(core.bus.apu.sample_rate().max(1));
        let mut audible = false;
        core.bus.apu.music_samples(previous, |index, sample| {
            // Check original PCM, before the fade or host master volume.
            audible |= sample.unsigned_abs() > 32;
            if let Some(limit) = time {
                let into = start_ms + index as f64 * sample_ms - f64::from(limit);
                if into >= 0.0 {
                    *sample = if into >= f64::from(fade) {
                        0
                    } else {
                        (f64::from(*sample) * (1.0 - into / f64::from(fade))).round() as i16
                    };
                }
            }
        });
        if audible {
            self.last_sound = core.cpu.cycle;
        }
        let timed_out = time.is_some_and(|ms| end_ms >= f64::from(ms) + f64::from(fade));
        let silent = self.current_track().time_ms.is_none()
            && self.playback.silence_ms > 0
            && (core.cpu.cycle - self.last_sound) as f64 * 1000.0
                >= f64::from(self.playback.silence_ms) * hz;
        if timed_out || silent {
            self.select_song(self.next_song());
        } else if let Some(limit) = time.filter(|&ms| end_ms > f64::from(ms)) {
            // A zero-length fade would already have ended the track above.
            let gain = 1.0 - (end_ms - f64::from(limit)) / f64::from(fade);
            for swing in &mut self.channel_swing {
                *swing *= gain as f32;
            }
        }
    }
}
