//! 2A03 APU: two pulse channels, triangle, noise and DMC.
//!
//! Ticks once per CPU cycle; channel timers (except triangle) run at CPU/2.
//! Produces 48 kHz 16-bit PCM samples into a ring buffer.
//!
//! The APU is self-contained and exchanges bus/DMA/controller signals via
//! data bus, the cartridge (expansion audio) and the machine mode. The Rust
//! version receives those as parameters so `Apu` owns no back-references.

use std::f64::consts::PI;

use crate::audio::AudioChannel;
use crate::error::EmuResult;
use crate::input::InputPorts;
use crate::machine::{Machine, DENDY_CPU_RATE, NTSC_CPU_RATE, PAL_CPU_RATE};
use crate::rom::Cartridge;
use crate::savestate::{StateReader, StateWriter};

const LEN_TABLE: [u8; 32] = [
    10, 254, 20, 2, 40, 4, 80, 6, 160, 8, 60, 10, 14, 12, 26, 14, 12, 16, 24, 18, 48, 20, 96, 22,
    192, 24, 72, 26, 16, 28, 32, 30,
];

const NOISE_PERIODS_NTSC: [u16; 16] = [
    4, 8, 16, 32, 64, 96, 128, 160, 202, 254, 380, 508, 762, 1016, 2034, 4068,
];

const NOISE_PERIODS_PAL: [u16; 16] = [
    4, 7, 14, 30, 60, 88, 118, 148, 188, 236, 354, 472, 708, 944, 1890, 3778,
];

const DMC_PERIODS_NTSC: [u16; 16] = [
    428, 380, 340, 320, 286, 254, 226, 214, 190, 160, 142, 128, 106, 84, 72, 54,
];

const DMC_PERIODS_PAL: [u16; 16] = [
    398, 354, 316, 298, 276, 236, 210, 198, 176, 148, 132, 118, 98, 78, 66, 50,
];

const TRI_SEQUENCE: [i32; 32] = [
    15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11,
    12, 13, 14, 15,
];

const PULSE_DUTIES: [[u8; 8]; 4] = [
    [0, 1, 0, 0, 0, 0, 0, 0],
    [0, 1, 1, 0, 0, 0, 0, 0],
    [0, 1, 1, 1, 1, 0, 0, 0],
    [1, 0, 0, 1, 1, 1, 1, 1],
];

/// Ring-buffer capacity in samples.
#[path = "../vt/apu_ext.rs"]
mod onebus;
use onebus::ApuExtension;

const SAMPLE_BUFFER_LEN: usize = 48000 / 2;

#[derive(Clone, Copy, Debug, Default)]
struct Pulse {
    enabled: bool,
    duty: i32,
    halt: bool,
    constant_vol: bool,
    vol: u8,
    /// 11-bit period.
    period: i32,
    period_cnt: i32,
    waveform_pos: i32,
    len_cnt: u8,
    // envelope
    env_start: bool,
    env_div_cnt: i32,
    env_vol: i32,
    // sweep
    sweep_enabled: bool,
    sweep_period: i32,
    sweep_negate: bool,
    sweep_shift: i32,
    sweep_period_cnt: i32,
    sweep_reload: bool,
    sweep_target: i32,
    // length counter deferred reload
    len_reload_value: u8,
    len_reload_flag: bool,
}

/// The five DACs usually hold their level for many CPU cycles. Cache only
/// the instantaneous nonlinear transfer function, never the accumulators,
/// expansion channels or filter state. All its inputs are part of the key.
#[derive(Clone, Copy, Debug)]
struct DacMix {
    levels: [i32; 4],
    dmc: f64,
    volumes: [i32; 5],
    output: f64,
}

impl DacMix {
    const SILENT: Self = Self {
        levels: [0; 4],
        dmc: 0.0,
        volumes: [0; 5],
        output: -1.0,
    };

    #[inline]
    fn level(&mut self, levels: [i32; 4], dmc: f64, volumes: &[i32]) -> f64 {
        if self.levels != levels || self.dmc != dmc || self.volumes != volumes[..5] {
            self.levels = levels;
            self.dmc = dmc;
            self.volumes.copy_from_slice(&volumes[..5]);
            let [p0, p1, t, n] = levels;
            let p = p0 as f64 * volumes[0] as f64 / 100.0
                + p1 as f64 * volumes[1] as f64 / 100.0;
            let t = t as f64 * volumes[2] as f64 / 100.0;
            let n = n as f64 * volumes[3] as f64 / 100.0;
            let d = dmc * volumes[4] as f64 / 100.0;
            self.output = nonlinear_mix(p, 3.0 * t + 2.0 * n + d);
        }
        self.output
    }
}

#[inline]
fn nonlinear_mix(p: f64, tnd_in: f64) -> f64 {
    let pulse_out = if p == 0.0 { 0.0 } else { 95.52 / (8128.0 / p + 100.0) };
    let tnd_out = if tnd_in == 0.0 {
        0.0
    } else {
        163.67 / (22338.0 / tnd_in + 100.0)
    };
    (pulse_out + tnd_out) * 2.0 - 1.0
}

/// Transient audio output filter / delay-line state preserved across run-ahead rollbacks.
#[derive(Clone, Debug)]
pub(crate) struct ApuFilterSnapshot {
    dmc_offset: f64,
    acc_p0: f32,
    acc_p1: f32,
    acc_t: f32,
    acc_n: f32,
    acc_d: f32,
    accum: f64,
    accum_count: i32,
    epsm_accum: Option<[f64; 2]>,
    high_pass_input: [f64; 2],
    high_pass_output: [f64; 2],
    high_pass_initialized: [bool; 2],
    delay_line: Vec<i16>,
    delay_pos: usize,
}

/// 2A03 Audio Processing Unit.
pub struct Apu {
    extension: Option<Box<ApuExtension>>,
    pub frame_irq: bool,
    pub dmc_irq: bool,

    four_step: bool,
    inhibit_irq: bool,
    /// Last value written to `$4017`; re-applied on reset.
    last4017: u8,
    /// Length-counter halt flags sampled once per CPU cycle.
    halt_p0: bool,
    halt_p1: bool,
    halt_tri: bool,
    halt_noise: bool,
    pending_quarter: bool,
    pending_half: bool,
    frame_clock: i32,
    delayed_reset: i32,

    // output buffer
    sample_rate: i32,
    high_pass_coefficient: f64,

    /// Machine region/timing.
    pub machine: Machine,

    // ---- Optional audio quirks ----
    /// Swap square duty cycles 1 and 2.
    pub swap_duty_cycles: bool,
    /// Reverse the bit order of each DMC sample byte.
    pub reverse_dmc_bits: bool,
    pub silence_triangle_high_freq: bool,
    pub reduce_dmc_popping: bool,
    dmc_offset: f64,
    pub expansion_gain: f64,

    /// Emit interleaved L/R samples instead of mono.
    pub stereo: bool,
    /// Per-channel volume percentages.
    pub channel_volumes: [i32; AudioChannel::COUNT],
    pub channel_enabled: [bool; AudioChannel::COUNT],
    /// Channel pan positions (-100 left .. 0 center .. +100 right).
    pub channel_pans: [i32; AudioChannel::COUNT],
    expansion_gains: [f32; AudioChannel::COUNT],
    dac_mix: DacMix,

    /// Stereo delay applied to the right channel, in milliseconds.
    pub stereo_delay_ms: i32,

    acc_p0: f32,
    acc_p1: f32,
    acc_t: f32,
    acc_n: f32,
    acc_d: f32,
    delay_line: Vec<i16>,
    delay_pos: usize,
    high_pass_input: [f64; 2],
    high_pass_output: [f64; 2],
    high_pass_initialized: [bool; 2],

    samples: [i16; SAMPLE_BUFFER_LEN],
    write_pos: usize,
    pub available: usize,
    accum: f64,
    accum_count: i32,
    epsm_accum: Option<[f64; 2]>,
    /// EPSM gain in percent. Kept separate from the mapper channel array.
    pub epsm_volume: i32,
    sample_phase: f64,
    /// True when the cartridge mapper has expansion audio clocked per CPU cycle.
    pub exp_audio_clock: bool,
    /// True when the cartridge mapper needs APU frame-sequencer hooks.
    pub exp_audio_frame_clock: bool,

    p0: Pulse,
    p1: Pulse,

    // triangle
    tri_enabled: bool,
    tri_halt: bool,
    tri_linear_reload: i32,
    tri_len_reload_value: u8,
    tri_len_reload_flag: bool,
    tri_linear: i32,
    tri_period: i32,
    tri_period_cnt: i32,
    tri_len_cnt: u8,
    tri_pos: i32,
    tri_output: i32,
    tri_control_flag: bool,

    // noise
    noise_enabled: bool,
    noise_halt: bool,
    noise_constant_vol: bool,
    pub noise_vol: u8,
    noise_period_idx: i32,
    noise_period: i32,
    noise_period_cnt: i32,
    noise_len_cnt: u8,
    noise_len_reload_value: u8,
    noise_len_reload_flag: bool,
    noise_env_start: bool,
    noise_env_div_cnt: i32,
    noise_env_vol: i32,
    noise_shift: u16,
    /// Noise mode flag (`$400E` bit 7).
    pub noise_mode: bool,

    // DMC
    dmc_irq_enabled: bool,
    dmc_loop: bool,
    dmc_period: i32,
    dmc_period_cnt: i32,
    pub dmc_counter: i32,
    dmc_sample_buffer: u8,
    dmc_shift_reg: u8,
    dpcm_active: bool,
    dmc_bits_remaining: i32,
    pub dmc_start_addr: i32,
    pub dmc_cur_addr: i32,
    pub dmc_sample_len: i32,
    pub dmc_bytes_remaining: i32,

    // ---- DMC DMA / deferred status ----
    /// APU phase: toggles every CPU cycle. GET = !put_cycle.
    pub put_cycle: bool,
    /// DMC DMA fetch pending.
    pub dmc_dma_running: bool,
    /// DMC DMA halt flag.
    pub dmc_dma_halt: bool,
    /// Blocks a new DMC DMA right after one completes.
    pub dmc_dma_cooldown: i32,
    /// Deferred `$4015` bit-4 status.
    pub dmc_status_enabled: bool,
    /// Last written `$4015` bit-4 value.
    pub dmc_delayed_enable: bool,
    dmc_status_delay: i32,
    dmc_load_dma_countdown: i32,
    /// Implicit DMA abort: armed by a `$4015` enable near a timer fire.
    pub implicit_abort_pending: bool,
    /// Implicit DMA abort: triggers a 1-cycle phantom DMA.
    pub implicit_abort_active: bool,
    /// Deferred frame-IRQ clear from a `$4015` read (next PUT cycle).
    clearing_frame_irq: bool,

    /// Per-channel output enables (GUI toggles; do not affect timing).
    pub enable_pulse1: bool,
    pub enable_pulse2: bool,
    pub enable_triangle: bool,
    pub enable_noise: bool,
    pub enable_dmc: bool,
    pub enable_expansion: bool,
    /// When true (during extra overclock scanlines), hardware timers/DMA/IRQs keep
    /// running normally while audio sample accumulation and emission are suppressed.
    pub suppress_audio_output: bool,
}

impl Default for Apu {
    fn default() -> Self {
        Self::new()
    }
}

impl Apu {
    /// Creates an APU in power-on state.
    pub fn new() -> Self {
        let mut apu = Apu {
            frame_irq: false,
            dmc_irq: false,
            four_step: true,
            inhibit_irq: false,
            last4017: 0,
            halt_p0: false,
            halt_p1: false,
            halt_tri: false,
            halt_noise: false,
            pending_quarter: false,
            pending_half: false,
            frame_clock: 0,
            delayed_reset: 0,
            extension: None,
            sample_rate: 48000,
            high_pass_coefficient: (-2.0 * PI * 90.0 / 48000.0).exp(),
            machine: Machine::Ntsc,
            swap_duty_cycles: false,
            reverse_dmc_bits: false,
            silence_triangle_high_freq: true,
            reduce_dmc_popping: false,
            dmc_offset: 0.0,
            expansion_gain: 1.0,
            stereo: false,
            channel_volumes: [100; AudioChannel::COUNT],
            channel_enabled: [true; AudioChannel::COUNT],
            channel_pans: [-50, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            expansion_gains: [0.0; AudioChannel::COUNT],
            dac_mix: DacMix::SILENT,
            stereo_delay_ms: 0,
            acc_p0: 0.0,
            acc_p1: 0.0,
            acc_t: 0.0,
            acc_n: 0.0,
            acc_d: 0.0,
            delay_line: Vec::new(),
            delay_pos: 0,
            high_pass_input: [0.0; 2],
            high_pass_output: [0.0; 2],
            high_pass_initialized: [false; 2],
            samples: [0; SAMPLE_BUFFER_LEN],
            write_pos: 0,
            available: 0,
            accum: 0.0,
            accum_count: 0,
            epsm_accum: None,
            epsm_volume: 100,
            sample_phase: 0.0,
            exp_audio_clock: false,
            exp_audio_frame_clock: false,
            p0: Pulse::default(),
            p1: Pulse::default(),
            tri_enabled: false,
            tri_halt: false,
            tri_linear_reload: 0,
            tri_len_reload_value: 0,
            tri_len_reload_flag: false,
            tri_linear: 0,
            tri_period: 0,
            tri_period_cnt: 1,
            tri_len_cnt: 0,
            tri_pos: 0,
            tri_output: 15,
            tri_control_flag: false,
            noise_enabled: false,
            noise_halt: false,
            noise_constant_vol: false,
            noise_vol: 0,
            noise_period_idx: 0,
            noise_period: 4,
            noise_period_cnt: 1,
            noise_len_cnt: 0,
            noise_len_reload_value: 0,
            noise_len_reload_flag: false,
            noise_env_start: false,
            noise_env_div_cnt: 0,
            noise_env_vol: 0,
            noise_shift: 1,
            noise_mode: false,
            dmc_irq_enabled: false,
            dmc_loop: false,
            dmc_period: 428,
            dmc_period_cnt: 1022,
            dmc_counter: 0,
            dmc_sample_buffer: 0,
            dmc_shift_reg: 0,
            dpcm_active: false,
            dmc_bits_remaining: 8,
            dmc_start_addr: 0,
            dmc_cur_addr: 0,
            dmc_sample_len: 0,
            dmc_bytes_remaining: 0,
            put_cycle: false,
            dmc_dma_running: false,
            dmc_dma_halt: false,
            dmc_dma_cooldown: 0,
            dmc_status_enabled: false,
            dmc_delayed_enable: false,
            dmc_status_delay: 0,
            dmc_load_dma_countdown: 0,
            implicit_abort_pending: false,
            implicit_abort_active: false,
            clearing_frame_irq: false,
            enable_pulse1: true,
            enable_pulse2: true,
            enable_triangle: true,
            enable_noise: true,
            enable_dmc: true,
            enable_expansion: true,
            suppress_audio_output: false,
        };
        apu.p0.period_cnt = 1;
        apu.p1.period_cnt = 1;
        apu.tri_period_cnt = 1;
        apu.noise_period = noise_periods(Machine::Ntsc)[0] as i32;
        apu.noise_period_cnt = 1;
        apu.dmc_period = dmc_periods(Machine::Ntsc)[0] as i32;
        apu.dmc_period_cnt = 1022;
        apu
    }

    /// Output sample rate.
    pub fn sample_rate(&self) -> i32 {
        self.sample_rate
    }

    /// Changes the output sample rate (recomputes the high-pass coefficient).
    pub fn set_sample_rate(&mut self, value: i32) {
        self.sample_rate = value;
        self.high_pass_coefficient = (-2.0 * PI * 90.0 / value as f64).exp();
    }

    /// Expands the `$4015` status byte (bit 5 from the internal data bus).
    pub fn read_status(&mut self, internal_bus: u8) -> u8 {
        let result = self.status_bits(internal_bus);
        self.clearing_frame_irq = true;
        result
    }

    /// `$4015` read through a DMA bus conflict: bit 5 comes from the external bus.
    pub fn read_status_dma(&mut self, external_bus: u8) -> u8 {
        let result = self.status_bits(external_bus);
        self.clearing_frame_irq = true;
        result
    }

    fn status_bits(&self, bus_bit5_source: u8) -> u8 {
        (if self.dmc_irq { 0x80 } else { 0 })
            | (if self.frame_irq { 0x40 } else { 0 })
            | (if self.dmc_bytes_remaining > 0 && self.dmc_delayed_enable {
                0x10
            } else {
                0
            })
            | ((if self.noise_len_cnt > 0 { 1 } else { 0 }) << 3)
            | ((if self.tri_len_cnt > 0 { 1 } else { 0 }) << 2)
            | ((if self.p1.len_cnt > 0 { 1 } else { 0 }) << 1)
            | (if self.p0.len_cnt > 0 { 1 } else { 0 })
            | (bus_bit5_source & 0x20)
    }

    /// IRQ line: the frame flag is gated by the inhibit flag; DMC IRQ is not.
    pub fn irq_line(&self) -> bool {
        (self.frame_irq && !self.inhibit_irq) || self.dmc_irq
    }

    /// Number of samples available for reading.
    pub fn available(&self) -> usize {
        self.available
    }

    /// Retain the newest PCM on overrun, reserving room for a full music
    /// frame even when a host temporarily stops draining the queue.
    pub(crate) fn begin_music_frame(&mut self) -> usize {
        let channels = if self.stereo { 2 } else { 1 };
        let reserve = self.sample_rate.max(1) as usize * channels / 40;
        self.available = self.available.min(SAMPLE_BUFFER_LEN.saturating_sub(reserve));
        self.available
    }

    /// Process only the samples produced since the start of this frame.
    pub(crate) fn music_samples(&mut self, previous: usize, mut f: impl FnMut(usize, &mut i16)) {
        let count = self.available.saturating_sub(previous);
        let base = self.write_pos + SAMPLE_BUFFER_LEN - count;
        let channels = if self.stereo { 2 } else { 1 };
        for i in 0..count {
            f(i / channels, &mut self.samples[(base + i) % SAMPLE_BUFFER_LEN]);
        }
    }

    /// Mix newly produced samples of both VS cabinets. The other CPU can be
    /// ahead by an instruction or a DMA, so leave its surplus samples queued.
    pub(crate) fn mix_vs_samples(&mut self, other: &mut Self, previous: usize) {
        let count = self.available.saturating_sub(previous).min(other.available);
        if count == 0 {
            return;
        }
        let dst = self.write_pos + SAMPLE_BUFFER_LEN - count;
        let src = other.write_pos + SAMPLE_BUFFER_LEN - other.available;
        for i in 0..count {
            let a = &mut self.samples[(dst + i) % SAMPLE_BUFFER_LEN];
            let b = other.samples[(src + i) % SAMPLE_BUFFER_LEN];
            *a = ((i32::from(*a) + i32::from(b)) / 2) as i16;
        }
        other.available -= count;
    }

    /// Reads generated samples from the ring buffer.
    pub fn read_samples(&mut self, out: &mut [i16]) -> usize {
        let n = out.len().min(self.available);
        let read_pos = (self.write_pos + SAMPLE_BUFFER_LEN - self.available) % SAMPLE_BUFFER_LEN;
        let (first, wrapped) = out[..n].split_at_mut(n.min(SAMPLE_BUFFER_LEN - read_pos));
        first.copy_from_slice(&self.samples[read_pos..read_pos + first.len()]);
        wrapped.copy_from_slice(&self.samples[..wrapped.len()]);
        self.available -= n;
        n
    }

    // ------------------------------------------------------------------
    // Tick (per CPU cycle)
    // ------------------------------------------------------------------

    /// Advances the APU by one CPU cycle.
    #[inline]
    pub fn tick(&mut self, input: &mut InputPorts, cart: &mut Cartridge, machine: Machine) {
        if self.extension.is_none() {
            self.tick_inner::<false, false, false>(input, cart, machine);
        } else {
            self.tick_with_extension(input, cart, machine);
        }
    }

    #[inline(never)]
    fn tick_with_extension(
        &mut self,
        input: &mut InputPorts,
        cart: &mut Cartridge,
        machine: Machine,
    ) {
        match self.extension.as_deref().unwrap() {
            ApuExtension::OneBus(_) => {
                self.tick_inner::<true, false, false>(input, cart, machine)
            }
            ApuExtension::Vt369(_) => self.tick_inner::<false, false, true>(input, cart, machine),
            ApuExtension::Vt32(_) => {
                self.tick_inner::<false, true, false>(input, cart, machine)
            }
        }
    }

    #[inline(always)]
    fn tick_inner<const VT: bool, const VT32: bool, const VT369: bool>(
        &mut self,
        input: &mut InputPorts,
        cart: &mut Cartridge,
        machine: Machine,
    ) {
        self.machine = machine;
        // controller shift processing (every CPU cycle)
        input.process_controller_shift();

        if !self.put_cycle {
            // ---- GET cycle ----
            input.process_controller_strobe();

            // pulse timers clock on GET cycles
            self.clock_pulse_timer(0);
            self.clock_pulse_timer(1);

            // DMC timer: -2 per GET cycle (the rate table is in CPU cycles)
            if !VT {
                self.dmc_period_cnt -= 2;
                if self.dmc_period_cnt <= 0 {
                    self.dmc_period_cnt = self.dmc_period;
                    self.clock_dmc();
                }
            }

            if self.dmc_dma_cooldown > 0 {
                self.dmc_dma_cooldown -= 2;
            }
        } else {
            // ---- PUT cycle ----
            if self.clearing_frame_irq {
                self.clearing_frame_irq = false;
                self.frame_irq = false;
            }
            if self.dmc_load_dma_countdown > 0 {
                self.dmc_load_dma_countdown -= 1;
                if self.dmc_load_dma_countdown == 0 && !self.dmc_dma_running {
                    self.dmc_dma_running = true;
                    self.dmc_dma_halt = true;
                    if !VT {
                        self.dmc_shift_reg = self.dmc_sample_buffer;
                        self.dpcm_active = true;
                    }
                }
            }
        }

        // deferred $4015 DMC status update (every cycle)
        if self.dmc_status_delay > 0 {
            self.dmc_status_delay -= 1;
            if self.dmc_status_delay == 0 {
                self.dmc_status_enabled = self.dmc_delayed_enable;
                if !self.dmc_delayed_enable {
                    self.dmc_bytes_remaining = 0;
                    // explicit abort: kill a DMA still in its halt phase
                    self.dmc_dma_running = false;
                    self.dmc_dma_halt = false;
                }
            }
        }

        if VT {
            self.clock_onebus_dmc();
        }
        self.clock_frame_counter::<VT>(cart);

        // sample halt flags AFTER the frame counter clock
        self.sample_halt_flags();

        self.tri_period_cnt -= 1;
        if self.tri_period_cnt <= 0 {
            self.tri_period_cnt = self.tri_period + 1;
            self.clock_triangle();
        }

        self.noise_period_cnt -= 1;
        if self.noise_period_cnt <= 0 {
            self.noise_period_cnt = self.noise_period;
            self.clock_noise();
        }

        if self.exp_audio_clock {
            cart.audio_clock(machine);
        }

        if VT {
            let put_cycle = self.put_cycle;
            self.onebus_mut()
                .unwrap()
                .clock_timers(put_cycle);
        }
        self.mix_sample::<VT, VT32, VT369>(cart);

        self.put_cycle = !self.put_cycle;
    }

    fn sample_halt_flags(&mut self) {
        self.halt_p0 = self.p0.halt;
        self.halt_p1 = self.p1.halt;
        self.halt_tri = self.tri_control_flag;
        self.halt_noise = self.noise_halt;
    }

    fn clock_pulse_timer(&mut self, index: usize) {
        let p = if index == 0 { &mut self.p0 } else { &mut self.p1 };
        p.period_cnt -= 1;
        if p.period_cnt <= 0 {
            p.period_cnt = p.period + 1;
            p.waveform_pos = (p.waveform_pos + 1) & 7;
        }
    }

    fn clock_triangle(&mut self) {
        if self.tri_len_cnt > 0 && self.tri_linear > 0 {
            self.tri_pos = (self.tri_pos + 1) & 31;
            if self.tri_period >= 2 {
                self.tri_output = TRI_SEQUENCE[self.tri_pos as usize];
            }
        }
    }

    fn clock_noise(&mut self) {
        let mut feedback = self.noise_shift & 1;
        feedback ^= (self.noise_shift >> if self.noise_mode { 6 } else { 1 }) & 1;
        self.noise_shift = (self.noise_shift >> 1) | (feedback << 14);
    }

    fn clock_dmc(&mut self) {
        if self.dpcm_active {
            // hardware-accurate discard: a +/-2 that would leave 0..127 is lost
            let next = self.dmc_counter + ((((self.dmc_shift_reg & 1) as i32) << 2) - 2);
            if (next as u32) <= 0x7F {
                self.dmc_counter = next;
            }
            self.dmc_shift_reg >>= 1;
        }

        self.dmc_bits_remaining -= 1;
        if self.dmc_bits_remaining == 0 {
            self.dmc_bits_remaining = 8;

            // the sample fetch only happens on the output-unit reload boundary
            if self.dmc_bytes_remaining > 0 || self.implicit_abort_pending {
                if !self.dmc_dma_running && self.dmc_dma_cooldown != 2 {
                    self.dmc_dma_running = true;
                    self.dmc_dma_halt = true;
                }
                self.implicit_abort_active |= self.implicit_abort_pending;
                self.implicit_abort_pending = false;
                self.dmc_shift_reg = self.dmc_sample_buffer;
                self.dpcm_active = true;
            } else {
                self.dpcm_active = false;
            }
        }
    }

    /// DMC DMA get cycle completes: store the sample byte and advance the reader.
    pub fn dmc_dma_set_buffer(&mut self, mut value: u8) {
        if self.reverse_dmc_bits
            && !self.onebus()
                .is_some_and(onebus::VtApuExt::raw_pcm)
        {
            value = reverse_bits(value);
        }
        self.dmc_sample_buffer = value;
        if let Some(ext) = self.extension.as_deref_mut().and_then(ApuExtension::onebus_mut) {
            ext.dmc_buffer_full = true;
            let addr = (self.dmc_cur_addr as u16).wrapping_add(1);
            self.dmc_cur_addr = if addr == 0 { 0x8000 } else { i32::from(addr) };
        } else {
            self.dmc_cur_addr = (self.dmc_cur_addr + 1) & 0x7FFF;
        }
        if self.dmc_bytes_remaining > 0 {
            self.dmc_bytes_remaining -= 1;
            if self.dmc_bytes_remaining == 0 {
                if self.dmc_loop {
                    self.dmc_cur_addr = self.dmc_start_addr;
                    self.dmc_bytes_remaining = self.dmc_sample_len;
                } else if self.dmc_irq_enabled {
                    self.dmc_irq = true;
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Frame counter
    // ------------------------------------------------------------------

    #[inline(always)]
    fn clock_frame_counter<const VT: bool>(&mut self, cart: &mut Cartridge) {
        if self.machine == Machine::Pal {
            // PAL frame counter event positions. Dendy
            // intentionally falls through to the NTSC table below.
            if self.delayed_reset > 0 {
                self.delayed_reset -= 1;
                if self.delayed_reset == 0 {
                    self.frame_clock = 0;
                }
            } else if self.frame_clock + 1 == if self.four_step { 33254 } else { 41566 } {
                self.frame_clock = 0;
                if self.four_step {
                    self.frame_irq = !self.inhibit_irq; // end of the three-cycle IRQ window
                }
            } else {
                self.frame_clock += 1;
            }

            match self.frame_clock {
                8313 => self.pending_quarter = true,
                16627 => {
                    self.pending_quarter = true;
                    self.pending_half = true;
                }
                24939 => self.pending_quarter = true,
                33252 => {
                    if self.four_step {
                        self.frame_irq = true; // unconditional set
                    }
                }
                33253 => {
                    if self.four_step {
                        self.frame_irq = true;
                        self.pending_quarter = true;
                        self.pending_half = true;
                    }
                }
                41565 => {
                    if !self.four_step {
                        self.pending_quarter = true;
                        self.pending_half = true;
                    }
                }
                _ => {}
            }
            if self.pending_quarter {
                self.clock_quarter_frame::<VT>(cart);
                self.pending_quarter = false;
            }
            if self.pending_half {
                self.clock_half_frame::<VT>(cart);
                self.pending_half = false;
            } else {
                self.clock_len_reload_non_half();
            }
            return;
        }

        if self.delayed_reset > 0 {
            self.delayed_reset -= 1;
            if self.delayed_reset == 0 {
                self.frame_clock = 0;
            }
        } else if self.frame_clock + 1 == if self.four_step { 29830 } else { 37282 } {
            self.frame_clock = 0;
            if self.four_step {
                self.frame_irq = !self.inhibit_irq; // end of the unconditional-set window
            }
        } else {
            self.frame_clock += 1;
        }

        match self.frame_clock {
            7457 | 22371 => self.pending_quarter = true,
            14913 => {
                self.pending_quarter = true;
                self.pending_half = true;
            }
            29828 => {
                if self.four_step {
                    self.frame_irq = true; // unconditional set
                }
            }
            29829 => {
                if self.four_step {
                    self.frame_irq = true;
                    self.pending_quarter = true;
                    self.pending_half = true;
                }
            }
            37281 => {
                if !self.four_step {
                    self.pending_quarter = true;
                    self.pending_half = true;
                }
            }
            _ => {}
        }
        // Frame-counter dispatch: quarter then half; a pending length-counter reload
        // lands on every non-half cycle.
        if self.pending_quarter {
            self.clock_quarter_frame::<VT>(cart);
            self.pending_quarter = false;
        }
        if self.pending_half {
            self.clock_half_frame::<VT>(cart);
            self.pending_half = false;
        } else {
            self.clock_len_reload_non_half();
        }
    }

    fn clock_quarter_frame<const VT: bool>(&mut self, cart: &mut Cartridge) {
        self.clock_envelope(0);
        self.clock_envelope(1);
        self.clock_noise_envelope();
        self.clock_triangle_linear();
        if VT {
            self.onebus_mut().unwrap().quarter_frame();
        }
        if self.exp_audio_frame_clock {
            cart.audio_quarter_frame();
        }
    }

    fn clock_half_frame<const VT: bool>(&mut self, cart: &mut Cartridge) {
        self.clock_lengths_and_sweep();
        if VT {
            self.onebus_mut().unwrap().half_frame();
        }
        if self.exp_audio_frame_clock {
            cart.audio_half_frame();
        }
    }

    fn clock_envelope(&mut self, index: usize) {
        let p = if index == 0 { &mut self.p0 } else { &mut self.p1 };
        if p.env_start {
            p.env_start = false;
            p.env_vol = 15;
            p.env_div_cnt = p.vol as i32;
        } else if p.env_div_cnt > 0 {
            p.env_div_cnt -= 1;
        } else {
            p.env_div_cnt = p.vol as i32;
            if p.env_vol > 0 {
                p.env_vol -= 1;
            } else if p.halt {
                p.env_vol = 15;
            }
        }
    }

    fn clock_noise_envelope(&mut self) {
        if self.noise_env_start {
            self.noise_env_start = false;
            self.noise_env_vol = 15;
            self.noise_env_div_cnt = self.noise_vol as i32;
        } else if self.noise_env_div_cnt > 0 {
            self.noise_env_div_cnt -= 1;
        } else {
            self.noise_env_div_cnt = self.noise_vol as i32;
            if self.noise_env_vol > 0 {
                self.noise_env_vol -= 1;
            } else if self.noise_halt {
                self.noise_env_vol = 15;
            }
        }
    }

    fn clock_triangle_linear(&mut self) {
        if self.tri_halt {
            self.tri_linear = self.tri_linear_reload;
        } else if self.tri_linear > 0 {
            self.tri_linear -= 1;
        }
        if !self.tri_control_flag {
            self.tri_halt = false;
        }
    }

    fn clock_lengths_and_sweep(&mut self) {
        // Length-counter reload order:
        // 1. deferred reload — only into an EMPTY counter; if the counter is
        // non-zero at the half frame the pending reload is discarded.
        self.len_reload_at_half_frame(0);
        self.len_reload_at_half_frame(1);
        if self.tri_len_reload_flag {
            if self.tri_len_cnt == 0 {
                self.tri_len_cnt = self.tri_len_reload_value;
            } else {
                self.tri_len_reload_flag = false;
            }
        }
        if self.noise_len_reload_flag {
            if self.noise_len_cnt == 0 {
                self.noise_len_cnt = self.noise_len_reload_value;
            } else {
                self.noise_len_reload_flag = false;
            }
        }
        // 2. status-disable zero
        if !self.p0.enabled {
            self.p0.len_cnt = 0;
        }
        if !self.p1.enabled {
            self.p1.len_cnt = 0;
        }
        if !self.tri_enabled {
            self.tri_len_cnt = 0;
        }
        if !self.noise_enabled {
            self.noise_len_cnt = 0;
        }
        // 3. guarded decrement
        self.clock_length_and_sweep(0);
        self.clock_length_and_sweep(1);
        // triangle length counter halt = $4008 bit 7 (control flag),
        // NOT the transient linear-counter halt flag (tri_halt)
        if !self.halt_tri && !self.tri_len_reload_flag && self.tri_len_cnt > 0 {
            self.tri_len_cnt -= 1;
        }
        if !self.halt_noise && !self.noise_len_reload_flag && self.noise_len_cnt > 0 {
            self.noise_len_cnt -= 1;
        }
    }

    fn len_reload_at_half_frame(&mut self, index: usize) {
        let p = if index == 0 { &mut self.p0 } else { &mut self.p1 };
        if p.len_reload_flag && p.len_cnt == 0 {
            p.len_cnt = p.len_reload_value;
        } else {
            p.len_reload_flag = false;
        }
    }

    /// on every non-half-frame APU cycle a pending length reload lands
    /// unconditionally (this is why a `$4003` write appears to take effect
    /// "immediately" from the CPU's point of view).
    fn clock_len_reload_non_half(&mut self) {
        if self.p0.len_reload_flag {
            self.p0.len_cnt = self.p0.len_reload_value;
            self.p0.len_reload_flag = false;
        }
        if self.p1.len_reload_flag {
            self.p1.len_cnt = self.p1.len_reload_value;
            self.p1.len_reload_flag = false;
        }
        if self.tri_len_reload_flag {
            self.tri_len_cnt = self.tri_len_reload_value;
            self.tri_len_reload_flag = false;
        }
        if self.noise_len_reload_flag {
            self.noise_len_cnt = self.noise_len_reload_value;
            self.noise_len_reload_flag = false;
        }
    }

    fn clock_length_and_sweep(&mut self, index: usize) {
        let first = index == 0;
        let halt = if first { self.halt_p0 } else { self.halt_p1 };
        let p = if first { &mut self.p0 } else { &mut self.p1 };
        // delayed halt sample (write takes effect next cycle)
        if !halt && !p.len_reload_flag && p.len_cnt > 0 {
            p.len_cnt -= 1;
        }

        if p.sweep_period_cnt == 0
            && p.sweep_enabled
            && p.period >= 8
            && p.sweep_shift != 0
            && (0..=0x7FF).contains(&p.sweep_target)
        {
            p.period = p.sweep_target;
            update_sweep_target(p, first);
        }

        if p.sweep_reload || p.sweep_period_cnt == 0 {
            p.sweep_reload = false;
            p.sweep_period_cnt = p.sweep_period;
        } else {
            p.sweep_period_cnt -= 1;
        }
    }

    // ------------------------------------------------------------------
    // Mixing
    // ------------------------------------------------------------------

    fn effective_duty(&self, duty: i32) -> usize {
        if self.swap_duty_cycles && (duty == 1 || duty == 2) {
            (duty ^ 3) as usize
        } else {
            duty as usize
        }
    }

    fn pulse_output(&self, p: &Pulse) -> i32 {
        if p.len_cnt == 0
            || p.period < 8
            || p.sweep_target > 0x7FF
            || PULSE_DUTIES[self.effective_duty(p.duty)][p.waveform_pos as usize] == 0
        {
            return 0;
        }
        if p.constant_vol {
            p.vol as i32
        } else {
            p.env_vol
        }
    }

    fn noise_output(&self) -> i32 {
        if self.noise_len_cnt == 0 || (self.noise_shift & 1) != 0 {
            return 0;
        }
        if self.noise_constant_vol {
            self.noise_vol as i32
        } else {
            self.noise_env_vol
        }
    }

    /// The five DAC inputs before volume, pan and nonlinear mixing. NSF meters
    /// sample these same signals without advancing a timer or reading a register.
    #[inline(always)]
    pub(crate) fn dac_outputs<const VT: bool>(&self) -> (i32, i32, i32, i32, f64) {
        let p0v = if self.enable_pulse1 && self.channel_enabled[0] {
            self.pulse_output(&self.p0)
        } else {
            0
        };
        let p1v = if self.enable_pulse2 && self.channel_enabled[1] {
            self.pulse_output(&self.p1)
        } else {
            0
        };
        let tv = if self.enable_triangle && self.channel_enabled[2] {
            // Keep the sequencer and serialized latch independent of the mixer.
            if !self.silence_triangle_high_freq && self.tri_period < 2 {
                TRI_SEQUENCE[self.tri_pos as usize]
            } else {
                self.tri_output
            }
        } else {
            0
        };
        let nv = if self.enable_noise && self.channel_enabled[3] {
            self.noise_output()
        } else {
            0
        };
        let dv = if self.enable_dmc && self.channel_enabled[4] {
            if !VT {
                self.dmc_counter
            } else if self.onebus().unwrap().raw_pcm() {
                0
            } else {
                self.dmc_counter & 0x7F
            }
        } else {
            0
        };
        let dv = if self.reduce_dmc_popping && !VT && self.enable_dmc && self.channel_enabled[4] {
            (f64::from(dv) + self.dmc_offset).clamp(0.0, 127.0)
        } else {
            f64::from(dv)
        };
        (p0v, p1v, tv, nv, dv)
    }

    fn mix_sample<const VT: bool, const VT32: bool, const VT369: bool>(
        &mut self,
        cart: &mut Cartridge,
    ) {
        let (p0v, p1v, tv, nv, dv) = self.dac_outputs::<VT>();
        let mut level = self.dac_mix.level([p0v, p1v, tv, nv], dv, &self.channel_volumes);
        if (self.exp_audio_clock || self.exp_audio_frame_clock) && self.enable_expansion {
            self.set_expansion_gains(None);
            level += cart.mix_expansion_audio(&self.expansion_gains) as f64 * self.expansion_gain;
        }

        let suppress = self.suppress_audio_output;
        if VT {
            let ext = self.extension.as_deref_mut().and_then(ApuExtension::onebus_mut).unwrap();
            let extra = ext.mix(
                self.dmc_counter,
                self.enable_dmc && self.channel_enabled[4],
                self.channel_volumes[4],
            );
            level += extra;
            if self.stereo && !suppress {
                ext.stereo_accum += extra;
            }
        }
        if VT32 {
            let stereo = self.stereo;
            let ext = self.vt32_mut().unwrap();
            let extra = ext.clock(&cart.data.prg);
            level += extra;
            if stereo && !suppress {
                ext.stereo_accum += extra;
            }
        }
        let mut mute_base = false;
        if VT369 {
            let enable_expansion = self.enable_expansion;
            let stereo = self.stereo;
            let audio = self.vt369_audio();
            mute_base = audio.mute_base;
            let dac = if enable_expansion { audio.dac } else { 0.0 };
            level = if mute_base { dac } else { level + dac };
            if stereo && !suppress {
                // A muted PSG removes the normal -1.0 mixer bias as well.
                let bias = if mute_base { 1.0 } else { 0.0 };
                audio.stereo_accum += dac + bias;
            }
        }
        if !suppress {
            if self.stereo && !(VT369 && mute_base) {
                self.acc_p0 += p0v as f32;
                self.acc_p1 += p1v as f32;
                self.acc_t += tv as f32;
                self.acc_n += nv as f32;
                self.acc_d += dv as f32;
            }
            self.accum += level;
            self.accum_count += 1;
            self.sample_phase += self.sample_rate as f64;
            if self.sample_phase >= cpu_rate(self.machine) {
                self.sample_phase -= cpu_rate(self.machine);
                self.emit_sample::<VT, VT32, VT369>(cart);
            }
        }
    }

    fn set_expansion_gains(&mut self, left: Option<bool>) {
        // Cartridge speech and standalone DACs share the DMC mixer control.
        for i in AudioChannel::Dmc.index()..AudioChannel::COUNT {
            let pan = match left {
                Some(left) => pan_weight(self.channel_pans[i], left),
                None => 1.0,
            };
            self.expansion_gains[i] = if self.channel_enabled[i] {
                (pan * self.channel_volumes[i] as f64 / 100.0) as f32
            } else {
                0.0
            };
        }
    }

    fn side_mix(&mut self, cart: &mut Cartridge, left: bool, levels: [f64; 5]) -> f64 {
        let [a_p0, a_p1, a_t, a_n, a_d] = levels;
        let wp0 = pan_weight(self.channel_pans[0], left) * self.channel_volumes[0] as f64 / 100.0;
        let wp1 = pan_weight(self.channel_pans[1], left) * self.channel_volumes[1] as f64 / 100.0;
        let wt = pan_weight(self.channel_pans[2], left) * self.channel_volumes[2] as f64 / 100.0;
        let wn = pan_weight(self.channel_pans[3], left) * self.channel_volumes[3] as f64 / 100.0;
        let wd = pan_weight(self.channel_pans[4], left) * self.channel_volumes[4] as f64 / 100.0;

        let p = wp0 * a_p0 + wp1 * a_p1;
        let tnd_in = 3.0 * wt * a_t + 2.0 * wn * a_n + wd * a_d;
        let mut level = nonlinear_mix(p, tnd_in);
        if (self.exp_audio_clock || self.exp_audio_frame_clock) && self.enable_expansion {
            self.set_expansion_gains(Some(left));
            level += cart.mix_expansion_audio(&self.expansion_gains) as f64 * self.expansion_gain;
        }
        level
    }

    pub(crate) fn accumulate_epsm(&mut self, sample: [i32; 2]) {
        if self.suppress_audio_output {
            return;
        }
        let accum = self.epsm_accum.get_or_insert([0.0; 2]);
        if self.enable_expansion {
            // Average the held chip output over each host sample window.
            // Half-scale at 100% leaves headroom for the 2A03 and mapper.
            let gain = f64::from(self.epsm_volume.max(0)) / (100.0 * 65536.0) * self.expansion_gain;
            for (sum, value) in accum.iter_mut().zip(sample) {
                *sum += f64::from(value) * gain;
            }
        }
    }

    fn emit_sample<const VT: bool, const VT32: bool, const VT369: bool>(
        &mut self,
        cart: &mut Cartridge,
    ) {
        if self.dmc_offset != 0.0 {
            // Slew a full-scale direct DAC jump over 5 ms, preserving DPCM steps.
            let step = 127.0 / (0.005 * f64::from(self.sample_rate));
            self.dmc_offset -= self.dmc_offset.clamp(-step, step);
        }
        let epsm = self.epsm_accum.as_mut().map(std::mem::take);
        if !self.stereo {
            let c = self.accum_count as f64;
            let mut mixed = self.accum / c;
            if let Some([left, right]) = epsm {
                mixed += (left + right) / (2.0 * c);
            }
            let filtered = self.high_pass(mixed, 0);
            let s = clamp_i16((filtered * 32767.0 * 0.75) as i32);
            self.accum = 0.0;
            self.accum_count = 0;
            self.push_sample(s);
            return;
        }

        let c = self.accum_count as f64;
        let a_p0 = self.acc_p0 as f64 / c;
        let a_p1 = self.acc_p1 as f64 / c;
        let a_t = self.acc_t as f64 / c;
        let a_n = self.acc_n as f64 / c;
        let a_d = self.acc_d as f64 / c;
        self.acc_p0 = 0.0;
        self.acc_p1 = 0.0;
        self.acc_t = 0.0;
        self.acc_n = 0.0;
        self.acc_d = 0.0;
        self.accum = 0.0;
        self.accum_count = 0;

        let levels = [a_p0, a_p1, a_t, a_n, a_d];
        let extra = if VT {
            let ext = self.onebus_mut().unwrap();
            std::mem::take(&mut ext.stereo_accum) / c
        } else if VT32 {
            let ext = self.vt32_mut().unwrap();
            std::mem::take(&mut ext.stereo_accum) / c
        } else if VT369 {
            std::mem::take(&mut self.vt369_audio().stereo_accum) / c
        } else {
            0.0
        };
        let mut mixed_l = self.side_mix(cart, true, levels);
        if VT || VT32 || VT369 {
            mixed_l += extra;
        }
        if let Some([left, _]) = epsm {
            mixed_l += left / c;
        }
        let filtered_l = self.high_pass(mixed_l, 0);
        let mut mixed_r = self.side_mix(cart, false, levels);
        if VT || VT32 || VT369 {
            mixed_r += extra;
        }
        if let Some([_, right]) = epsm {
            mixed_r += right / c;
        }
        let filtered_r = self.high_pass(mixed_r, 1);
        let l = clamp_i16((filtered_l * 32767.0 * 0.75) as i32);
        let r_now = clamp_i16((filtered_r * 32767.0 * 0.75) as i32);

        // right channel plays a delayed copy ("stereo delay" echo effect)
        let mut r = r_now;
        if self.stereo_delay_ms > 0 {
            let len = (self.sample_rate * self.stereo_delay_ms / 1000).max(1) as usize;
            if self.delay_line.len() != len {
                self.delay_line = vec![0; len];
                self.delay_pos = 0;
            }
            r = self.delay_line[self.delay_pos];
            self.delay_line[self.delay_pos] = r_now;
            self.delay_pos = (self.delay_pos + 1) % len;
        }
        self.push_sample(l);
        self.push_sample(r);
    }

    fn high_pass(&mut self, input: f64, channel: usize) -> f64 {
        if !self.high_pass_initialized[channel] {
            self.high_pass_input[channel] = input;
            self.high_pass_initialized[channel] = true;
            return 0.0;
        }
        let output =
            input - self.high_pass_input[channel] + self.high_pass_coefficient * self.high_pass_output[channel];
        self.high_pass_input[channel] = input;
        self.high_pass_output[channel] = output;
        output
    }

    fn push_sample(&mut self, s: i16) {
        if self.available < SAMPLE_BUFFER_LEN {
            self.samples[self.write_pos] = s;
            self.write_pos = (self.write_pos + 1) % SAMPLE_BUFFER_LEN;
            self.available += 1;
        }
    }

    // ------------------------------------------------------------------
    // Register access
    // ------------------------------------------------------------------

    /// Writes an APU register (`$4000-$4013`, `$4015`, `$4017`).
    pub fn write_register(&mut self, addr: u16, value: u8) {
        self.write_register_inner(addr, value, true);
    }

    pub(crate) fn write_um6578(&mut self, addr: u16, value: u8) {
        // Pulse period writes preserve both the sequencer and envelope phase.
        self.write_register_inner(addr, value, false);
    }

    fn write_register_inner(&mut self, addr: u16, value: u8, restart_pulse: bool) {
        let pulse_idx = if matches!(addr, 0x4000..=0x4003) {
            0
        } else {
            1
        };
        match addr {
            0x4000 | 0x4004 => {
                let p = if pulse_idx == 0 { &mut self.p0 } else { &mut self.p1 };
                p.duty = ((value >> 6) & 3) as i32;
                p.halt = (value & 0x20) != 0;
                p.constant_vol = (value & 0x10) != 0;
                p.vol = value & 0x0F;
            }
            0x4001 | 0x4005 => {
                let p = if pulse_idx == 0 { &mut self.p0 } else { &mut self.p1 };
                p.sweep_enabled = (value & 0x80) != 0;
                p.sweep_period = ((value >> 4) & 7) as i32;
                p.sweep_negate = (value & 0x08) != 0;
                p.sweep_shift = (value & 7) as i32;
                p.sweep_reload = true;
                update_sweep_target(p, pulse_idx == 0);
            }
            0x4002 | 0x4006 => {
                let p = if pulse_idx == 0 { &mut self.p0 } else { &mut self.p1 };
                p.period = (p.period & !0xFF) | value as i32;
                update_sweep_target(p, pulse_idx == 0);
            }
            0x4003 | 0x4007 => {
                let p = if pulse_idx == 0 { &mut self.p0 } else { &mut self.p1 };
                // Deferred length reload: the length counter is loaded on the
                // next APU cycle (or at a half frame into an empty counter),
                // NOT immediately by this write. A write while the channel is
                // disabled via $4015 does nothing.
                if p.enabled {
                    p.len_reload_value = LEN_TABLE[(value >> 3) as usize];
                    p.len_reload_flag = true;
                }
                p.period = (p.period & !0x700) | (((value & 7) as i32) << 8);
                if restart_pulse {
                    p.waveform_pos = 0;
                    p.env_start = true;
                }
                update_sweep_target(p, pulse_idx == 0);
            }
            0x4008 => {
                self.tri_control_flag = (value & 0x80) != 0;
                // NOTE: writing $4008 does NOT touch the linear counter halt
                // flag (only $400B sets it; it is cleared at a quarter frame
                // when the control flag is clear).
                self.tri_linear_reload = (value & 0x7F) as i32;
            }
            0x400A => {
                self.tri_period = (self.tri_period & !0xFF) | value as i32;
            }
            0x400B => {
                self.tri_period = (self.tri_period & !0x700) | (((value & 7) as i32) << 8);
                if self.tri_enabled {
                    self.tri_len_reload_value = LEN_TABLE[(value >> 3) as usize];
                    self.tri_len_reload_flag = true;
                }
                self.tri_halt = true; // reload linear counter
            }
            0x400C => {
                self.noise_halt = (value & 0x20) != 0;
                self.noise_constant_vol = (value & 0x10) != 0;
                self.noise_vol = value & 0x0F;
            }
            0x400E => {
                self.noise_mode = (value & 0x80) != 0;
                self.noise_period_idx = (value & 0x0F) as i32;
                self.noise_period = noise_periods(self.machine)[self.noise_period_idx as usize] as i32;
            }
            0x400F => {
                if self.noise_enabled {
                    self.noise_len_reload_value = LEN_TABLE[(value >> 3) as usize];
                    self.noise_len_reload_flag = true;
                }
                self.noise_env_start = true;
            }
            0x4010 => {
                if self.write_vt32_register(addr, value) {
                    return;
                }
                self.dmc_irq_enabled = (value & 0x80) != 0;
                if !self.dmc_irq_enabled {
                    self.dmc_irq = false;
                }
                self.dmc_loop = (value & 0x40) != 0;
                let rate = value & 15;
                let period = dmc_periods(self.machine)[usize::from(rate)];
                if self.dmc_period != i32::from(period) {
                    if let Some(ext) = self.vt32_mut() {
                        ext.set_cutoff_period(period);
                    }
                }
                self.dmc_period = i32::from(period);
                if let Some(ext) = self.onebus_mut() {
                    ext.dmc_rate = rate;
                }
            }
            0x4011 => {
                let previous = self.dmc_counter;
                self.dmc_counter = ((value >> 1) & 0x7F) as i32;
                let delta = previous - self.dmc_counter;
                if self.reduce_dmc_popping && self.onebus().is_none() && delta.abs() > 50 {
                    self.dmc_offset = (self.dmc_offset + f64::from(delta)).clamp(-127.0, 127.0);
                }
            }
            0x4012 => {
                self.write_vt32_register(addr, value);
                let base = if self.onebus().is_some() {
                    self.dmc_start_addr & 0xC000
                } else {
                    0xC000
                };
                self.dmc_start_addr = base | (i32::from(value) << 6);
            }
            0x4013 => {
                self.dmc_sample_len = value as i32 * 16 + 1;
            }
            0x4015 => {
                self.dmc_irq = false; // writing $4015 clears the DMC IRQ flag
                self.p0.enabled = (value & 0x01) != 0;
                if !self.p0.enabled {
                    self.p0.len_cnt = 0;
                }
                self.p1.enabled = (value & 0x02) != 0;
                if !self.p1.enabled {
                    self.p1.len_cnt = 0;
                }
                self.tri_enabled = (value & 0x04) != 0;
                if !self.tri_enabled {
                    self.tri_len_cnt = 0;
                }
                self.noise_enabled = (value & 0x08) != 0;
                if !self.noise_enabled {
                    self.noise_len_cnt = 0;
                }
                if let Some(ext) = self.extension.as_deref_mut().and_then(ApuExtension::onebus_mut) {
                    self.dmc_delayed_enable = value & 0x10 != 0;
                    self.dmc_status_enabled = self.dmc_delayed_enable;
                    if self.dmc_status_enabled {
                        if self.dmc_bytes_remaining == 0 {
                            self.dmc_cur_addr = self.dmc_start_addr;
                            self.dmc_bytes_remaining = self.dmc_sample_len;
                            self.dmc_load_dma_countdown = 2;
                        }
                    } else {
                        self.dmc_bytes_remaining = 0;
                        self.dmc_dma_running = false;
                        self.dmc_dma_halt = false;
                        self.dmc_load_dma_countdown = 0;
                        ext.dmc_buffer_full = false;
                        self.dmc_bits_remaining = 8;
                    }
                    return;
                }
                // deferred status
                self.dmc_delayed_enable = (value & 0x10) != 0;
                self.dmc_status_delay = if self.put_cycle { 3 } else { 4 };
                if self.dmc_delayed_enable {
                    if self.dmc_bytes_remaining == 0 {
                        self.dmc_cur_addr = self.dmc_start_addr;
                        self.dmc_bytes_remaining = self.dmc_sample_len;
                        // only start the load DMA while silent
                        if !self.dpcm_active {
                            self.dmc_load_dma_countdown = 2;
                        }
                    }
                    // implicit DMA abort edge case (timer==10 && !PutCycle
                    // || timer==8 && PutCycle)
                    if (self.dmc_period_cnt == 10 && !self.put_cycle)
                        || (self.dmc_period_cnt == 8 && self.put_cycle)
                    {
                        self.implicit_abort_pending = true;
                    }
                } else {
                    self.dmc_load_dma_countdown = 0;
                    // explicit abort: extend the status delay near a timer-fire
                    // boundary
                    if (self.dmc_period_cnt == 2 && !self.put_cycle)
                        || (self.dmc_period_cnt == self.dmc_period && self.put_cycle)
                    {
                        self.dmc_status_delay = if self.put_cycle { 5 } else { 6 };
                    }
                }
            }
            0x4017 => {
                self.last4017 = value;
                self.four_step = (value & 0x80) == 0;
                self.inhibit_irq = (value & 0x40) != 0;
                if self.inhibit_irq {
                    self.frame_irq = false;
                }
                // reset is deferred 3 cycles on a PUT, 4 on a GET
                self.delayed_reset = if self.put_cycle { 3 } else { 4 };
                if (value & 0x80) != 0 {
                    // 5-step write: immediate quarter+half clock, deferred to
                    // this cycle's frame-counter step.
                    self.pending_quarter = true;
                    self.pending_half = true;
                }
            }
            _ => {}
        }
    }

    /// Discards queued PCM samples without disturbing resampling phase or filters.
    pub fn discard_buffered_samples(&mut self) {
        self.write_pos = 0;
        self.available = 0;
    }

    /// Captures transient resampling, high-pass filter and stereo delay-line
    /// state so speculative run-ahead rollbacks leave real-frame audio identical.
    pub(crate) fn snapshot_filter_state(&self) -> ApuFilterSnapshot {
        ApuFilterSnapshot {
            acc_p0: self.acc_p0,
            dmc_offset: self.dmc_offset,
            acc_p1: self.acc_p1,
            acc_t: self.acc_t,
            acc_n: self.acc_n,
            acc_d: self.acc_d,
            accum: self.accum,
            accum_count: self.accum_count,
            epsm_accum: self.epsm_accum,
            high_pass_input: self.high_pass_input,
            high_pass_output: self.high_pass_output,
            high_pass_initialized: self.high_pass_initialized,
            delay_line: self.delay_line.clone(),
            delay_pos: self.delay_pos,
        }
    }

    pub(crate) fn restore_filter_state(&mut self, snap: ApuFilterSnapshot) {
        self.acc_p0 = snap.acc_p0;
        self.dmc_offset = snap.dmc_offset;
        self.acc_p1 = snap.acc_p1;
        self.acc_t = snap.acc_t;
        self.acc_n = snap.acc_n;
        self.acc_d = snap.acc_d;
        self.accum = snap.accum;
        self.accum_count = snap.accum_count;
        self.epsm_accum = snap.epsm_accum;
        self.high_pass_input = snap.high_pass_input;
        self.high_pass_output = snap.high_pass_output;
        self.high_pass_initialized = snap.high_pass_initialized;
        self.delay_line = snap.delay_line;
        self.delay_pos = snap.delay_pos;
    }

    /// Clears buffered output samples and resets filter/delay-line state.
    pub fn clear_samples(&mut self) {
        self.dmc_offset = 0.0;
        self.write_pos = 0;
        self.available = 0;
        self.accum = 0.0;
        self.accum_count = 0;
        if let Some(accum) = &mut self.epsm_accum {
            *accum = [0.0; 2];
        }
        self.sample_phase = 0.0;
        self.acc_p0 = 0.0;
        self.acc_p1 = 0.0;
        self.acc_t = 0.0;
        self.acc_n = 0.0;
        self.acc_d = 0.0;
        self.delay_line.fill(0);
        self.delay_pos = 0;
        self.high_pass_input = [0.0; 2];
        self.high_pass_output = [0.0; 2];
        self.high_pass_initialized = [false; 2];
    }

    /// Resets all 2A03 audio channels, DMC/DMA state, filters, and buffers for
    /// a fresh NSF track while preserving host audio configuration, then applies
    /// the standard NSF register initialization (`$4000-$4013 = $00`,
    /// `$4015 = $00`, `$4015 = $0F`, `$4017 = $40`).
    pub fn reset_for_nsf(&mut self) {
        let mut fresh = Apu::new();
        fresh.sample_rate = self.sample_rate;
        fresh.high_pass_coefficient = self.high_pass_coefficient;
        fresh.machine = self.machine;
        fresh.swap_duty_cycles = self.swap_duty_cycles;
        fresh.reverse_dmc_bits = self.reverse_dmc_bits;
        fresh.reduce_dmc_popping = self.reduce_dmc_popping;
        fresh.silence_triangle_high_freq = self.silence_triangle_high_freq;
        fresh.expansion_gain = self.expansion_gain;
        fresh.stereo = self.stereo;
        fresh.channel_volumes = self.channel_volumes;
        fresh.channel_enabled = self.channel_enabled;
        fresh.channel_pans = self.channel_pans;
        fresh.expansion_gains = self.expansion_gains;
        fresh.stereo_delay_ms = self.stereo_delay_ms;
        fresh.exp_audio_clock = self.exp_audio_clock;
        fresh.exp_audio_frame_clock = self.exp_audio_frame_clock;
        fresh.enable_pulse1 = self.enable_pulse1;
        fresh.enable_pulse2 = self.enable_pulse2;
        fresh.enable_triangle = self.enable_triangle;
        fresh.enable_noise = self.enable_noise;
        fresh.enable_dmc = self.enable_dmc;
        fresh.enable_expansion = self.enable_expansion;
        fresh.epsm_volume = self.epsm_volume;
        fresh.noise_period = i32::from(noise_periods(self.machine)[0]);
        fresh.dmc_period = i32::from(dmc_periods(self.machine)[0]);
        *self = fresh;

        for addr in 0x4000..=0x4013 {
            self.write_register(addr, 0x00);
        }
        self.write_register(0x4015, 0x00);
        self.write_register(0x4015, 0x0F);
        self.write_register(0x4017, 0x40);
        self.clear_samples();
    }

    /// Reset button: the hardware re-writes the last `$4017` value, restarting
    /// the frame-counter sequence with the preserved mode.
    pub fn soft_reset(&mut self) {
        self.write_register(0x4015, 0x00); // length counters + DMC IRQ flag
        self.reset_onebus();
        self.frame_irq = false;
        // Zero the frame clock NOW: otherwise the deferred $4017 reset below
        // leaves the old phase running for 3-4 cycles.
        self.frame_clock = 0;
        self.pending_quarter = false;
        self.pending_half = false;
        // Re-apply the last $4017 value WITHOUT the immediate quarter/half
        // clock a 5-step CPU write performs.
        self.four_step = (self.last4017 & 0x80) == 0;
        self.inhibit_irq = (self.last4017 & 0x40) != 0;
        self.delayed_reset = if self.put_cycle { 3 } else { 4 };
    }

    // ------------------------------------------------------------------
    // Persistence
    // ------------------------------------------------------------------

    pub(crate) fn clear_epsm_mix(&mut self) {
        let phase = self.sample_phase;
        self.clear_samples();
        self.sample_phase = phase;
    }

    // EPSM states carry the output resampler and filter history as well as the
    // chip state, so the next host sample can resume inside a sample window.
    pub(crate) fn save_epsm_mix(&self, w: &mut StateWriter) {
        w.write_f64(self.accum);
        w.write_i32(self.accum_count);
        for value in [self.acc_p0, self.acc_p1, self.acc_t, self.acc_n, self.acc_d] {
            w.write_f32(value);
        }
        for values in [
            self.epsm_accum.unwrap_or_default(),
            self.high_pass_input,
            self.high_pass_output,
        ] {
            for value in values {
                w.write_f64(value);
            }
        }
        for initialized in self.high_pass_initialized {
            w.write_bool(initialized);
        }
        w.write_u32(self.delay_pos as u32);
        w.write_u32(self.delay_line.len() as u32);
        for sample in &self.delay_line {
            w.write_i16(*sample);
        }
    }

    pub(crate) fn load_epsm_mix(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.accum = r.read_f64()?;
        self.accum_count = r.read_i32()?;
        self.acc_p0 = r.read_f32()?;
        self.acc_p1 = r.read_f32()?;
        self.acc_t = r.read_f32()?;
        self.acc_n = r.read_f32()?;
        self.acc_d = r.read_f32()?;
        self.epsm_accum = Some([r.read_f64()?, r.read_f64()?]);
        self.high_pass_input = [r.read_f64()?, r.read_f64()?];
        self.high_pass_output = [r.read_f64()?, r.read_f64()?];
        self.high_pass_initialized = [r.read_bool()?, r.read_bool()?];
        let pos = r.read_u32()? as usize;
        let len = r.read_u32()? as usize;
        if len > r.remaining() / 2 || pos >= len.max(1) || self.accum_count < 0 {
            return Err(crate::error::EmuError::corrupt_state("Invalid EPSM mixer state."));
        }
        self.delay_pos = pos;
        self.delay_line.resize(len, 0);
        for sample in &mut self.delay_line {
            *sample = r.read_i16()?;
        }
        self.write_pos = 0;
        self.available = 0;
        Ok(())
    }

    pub(crate) fn save_mixer_history(&self) -> Vec<u8> {
        let mut w = StateWriter::new();
        w.write_f64(self.accum);
        w.write_i32(self.accum_count);
        for value in [self.acc_p0, self.acc_p1, self.acc_t, self.acc_n, self.acc_d] {
            w.write_f32(value);
        }
        for values in [self.high_pass_input, self.high_pass_output] {
            for value in values {
                w.write_f64(value);
            }
        }
        for initialized in self.high_pass_initialized {
            w.write_bool(initialized);
        }
        w.write_f64(self.dmc_offset);
        w.write_u32(self.delay_pos as u32);
        w.write_u32(self.delay_line.len() as u32);
        for sample in &self.delay_line {
            w.write_i16(*sample);
        }
        w.into_bytes()
    }

    pub(crate) fn validate_mixer_history(data: &[u8]) -> bool {
        let mut r = StateReader::new(data);
        let Ok(accum) = r.read_f64() else { return false };
        let Ok(accum_count) = r.read_i32() else { return false };
        if !accum.is_finite() || !(0..=4096).contains(&accum_count) {
            return false;
        }
        for _ in 0..5 {
            let Ok(v) = r.read_f32() else { return false };
            if !v.is_finite() {
                return false;
            }
        }
        for _ in 0..4 {
            let Ok(v) = r.read_f64() else { return false };
            if !v.is_finite() {
                return false;
            }
        }
        for _ in 0..2 {
            if r.read_bool().is_err() {
                return false;
            }
        }
        let Ok(dmc_offset) = r.read_f64() else { return false };
        if !dmc_offset.is_finite() || !(-127.0..=127.0).contains(&dmc_offset) {
            return false;
        }
        let Ok(pos) = r.read_u32() else { return false };
        let Ok(len) = r.read_u32() else { return false };
        let pos = pos as usize;
        let len = len as usize;
        len <= 48_000 && pos < len.max(1) && r.remaining() == len * 2
    }

    pub(crate) fn load_mixer_history(&mut self, data: &[u8]) -> bool {
        if !Self::validate_mixer_history(data) {
            return false;
        }
        let mut r = StateReader::new(data);
        let Ok(accum) = r.read_f64() else { return false };
        let Ok(accum_count) = r.read_i32() else { return false };
        let Ok(acc_p0) = r.read_f32() else { return false };
        let Ok(acc_p1) = r.read_f32() else { return false };
        let Ok(acc_t) = r.read_f32() else { return false };
        let Ok(acc_n) = r.read_f32() else { return false };
        let Ok(acc_d) = r.read_f32() else { return false };
        let Ok(hp_in0) = r.read_f64() else { return false };
        let Ok(hp_in1) = r.read_f64() else { return false };
        let Ok(hp_out0) = r.read_f64() else { return false };
        let Ok(hp_out1) = r.read_f64() else { return false };
        let Ok(hp_init0) = r.read_bool() else { return false };
        let Ok(hp_init1) = r.read_bool() else { return false };
        let Ok(dmc_offset) = r.read_f64() else { return false };
        let Ok(pos) = r.read_u32() else { return false };
        let Ok(len) = r.read_u32() else { return false };
        let len = len as usize;
        let mut delay_line = Vec::with_capacity(len);
        for _ in 0..len {
            let Ok(sample) = r.read_i16() else { return false };
            delay_line.push(sample);
        }
        self.accum = accum;
        self.accum_count = accum_count;
        self.acc_p0 = acc_p0;
        self.acc_p1 = acc_p1;
        self.acc_t = acc_t;
        self.acc_n = acc_n;
        self.acc_d = acc_d;
        self.high_pass_input = [hp_in0, hp_in1];
        self.high_pass_output = [hp_out0, hp_out1];
        self.high_pass_initialized = [hp_init0, hp_init1];
        self.dmc_offset = dmc_offset;
        self.delay_pos = pos as usize;
        self.delay_line = delay_line;
        self.write_pos = 0;
        self.available = 0;
        true
    }

    /// Serializes the APU state in canonical save-state order.
    pub fn save_state(&self, w: &mut StateWriter) {
        w.write_bool(self.frame_irq);
        w.write_bool(self.dmc_irq);
        w.write_bool(self.pending_quarter);
        w.write_bool(self.pending_half);
        w.write_bool(self.four_step);
        w.write_bool(self.inhibit_irq);
        w.write_i32(self.frame_clock);
        w.write_i32(self.delayed_reset);
        save_pulse(&self.p0, w);
        save_pulse(&self.p1, w);
        w.write_bool(self.tri_enabled);
        w.write_bool(self.tri_halt);
        w.write_i32(self.tri_linear_reload);
        w.write_i32(self.tri_linear);
        w.write_i32(self.tri_period);
        w.write_i32(self.tri_period_cnt);
        w.write_u8(self.tri_len_cnt);
        w.write_i32(self.tri_pos);
        w.write_u8(self.tri_len_reload_value);
        w.write_bool(self.tri_len_reload_flag);
        w.write_u8(self.noise_len_reload_value);
        w.write_bool(self.noise_len_reload_flag);
        w.write_bool(self.tri_control_flag);
        w.write_bool(self.noise_enabled);
        w.write_bool(self.noise_halt);
        w.write_bool(self.noise_constant_vol);
        w.write_u8(self.noise_vol);
        w.write_i32(self.noise_period_idx);
        w.write_i32(self.noise_period);
        w.write_i32(self.noise_period_cnt);
        w.write_u8(self.noise_len_cnt);
        w.write_bool(self.noise_env_start);
        w.write_i32(self.noise_env_div_cnt);
        w.write_i32(self.noise_env_vol);
        w.write_u16(self.noise_shift);
        w.write_bool(self.noise_mode);
        w.write_bool(self.dmc_irq_enabled);
        w.write_bool(self.dmc_loop);
        w.write_i32(self.dmc_period);
        w.write_i32(self.dmc_period_cnt);
        w.write_i32(self.dmc_counter);
        w.write_u8(self.dmc_sample_buffer);
        w.write_bool(false); // legacy _dmcBufferHasData slot
        w.write_u8(self.dmc_shift_reg);
        w.write_bool(self.dpcm_active);
        w.write_i32(self.dmc_bits_remaining);
        w.write_i32(self.dmc_start_addr);
        w.write_i32(self.dmc_cur_addr);
        w.write_i32(self.dmc_sample_len);
        w.write_i32(self.dmc_bytes_remaining);
        w.write_f64(self.sample_phase);
        // v5 additions: DMC DMA / deferred status
        w.write_bool(self.put_cycle);
        w.write_bool(self.dmc_dma_running);
        w.write_bool(self.dmc_dma_halt);
        w.write_i32(self.dmc_dma_cooldown);
        w.write_bool(self.dmc_status_enabled);
        w.write_bool(self.dmc_delayed_enable);
        w.write_i32(self.dmc_status_delay);
        w.write_i32(self.dmc_load_dma_countdown);
        w.write_bool(self.implicit_abort_pending);
        w.write_bool(self.implicit_abort_active);
        w.write_bool(self.clearing_frame_irq);
        w.write_i32(self.tri_output);
        // v7 addition
        w.write_u8(self.last4017);
        // v8 addition: delayed halt samples
        w.write_u8(
            u8::from(self.halt_p0)
                | (u8::from(self.halt_p1) << 1)
                | (u8::from(self.halt_tri) << 2)
                | (u8::from(self.halt_noise) << 3),
        );
    }

    /// Restores the APU state written by [`Apu::save_state`].
    pub fn load_state(&mut self, r: &mut StateReader<'_>, version: i32) -> EmuResult<()> {
        self.frame_irq = r.read_bool()?;
        self.dmc_irq = r.read_bool()?;
        self.pending_quarter = r.read_bool()?;
        self.pending_half = r.read_bool()?;
        self.four_step = r.read_bool()?;
        self.inhibit_irq = r.read_bool()?;
        self.frame_clock = r.read_i32()?;
        self.delayed_reset = r.read_i32()?;
        load_pulse(&mut self.p0, r)?;
        load_pulse(&mut self.p1, r)?;
        self.tri_enabled = r.read_bool()?;
        self.tri_halt = r.read_bool()?;
        self.tri_linear_reload = r.read_i32()?;
        self.tri_linear = r.read_i32()?;
        self.tri_period = r.read_i32()?;
        self.tri_period_cnt = r.read_i32()?;
        self.tri_len_cnt = r.read_u8()?;
        self.tri_pos = r.read_i32()?;
        self.tri_len_reload_value = r.read_u8()?;
        self.tri_len_reload_flag = r.read_bool()?;
        self.noise_len_reload_value = r.read_u8()?;
        self.noise_len_reload_flag = r.read_bool()?;
        self.tri_control_flag = r.read_bool()?;
        self.noise_enabled = r.read_bool()?;
        self.noise_halt = r.read_bool()?;
        self.noise_constant_vol = r.read_bool()?;
        self.noise_vol = r.read_u8()?;
        self.noise_period_idx = r.read_i32()?;
        self.noise_period = r.read_i32()?;
        self.noise_period_cnt = r.read_i32()?;
        self.noise_len_cnt = r.read_u8()?;
        self.noise_env_start = r.read_bool()?;
        self.noise_env_div_cnt = r.read_i32()?;
        self.noise_env_vol = r.read_i32()?;
        self.noise_shift = r.read_u16()?;
        self.noise_mode = r.read_bool()?;
        self.dmc_irq_enabled = r.read_bool()?;
        self.dmc_loop = r.read_bool()?;
        self.dmc_period = r.read_i32()?;
        self.dmc_period_cnt = r.read_i32()?;
        self.dmc_counter = r.read_i32()?;
        self.dmc_sample_buffer = r.read_u8()?;
        r.read_bool()?; // legacy _dmcBufferHasData slot
        self.dmc_shift_reg = r.read_u8()?;
        self.dpcm_active = r.read_bool()?;
        self.dmc_bits_remaining = r.read_i32()?;
        self.dmc_start_addr = r.read_i32()?;
        self.dmc_cur_addr = r.read_i32()?;
        self.dmc_sample_len = r.read_i32()?;
        self.dmc_bytes_remaining = r.read_i32()?;
        self.sample_phase = r.read_f64()?;
        self.put_cycle = r.read_bool()?;
        self.dmc_dma_running = r.read_bool()?;
        self.dmc_dma_halt = r.read_bool()?;
        self.dmc_dma_cooldown = r.read_i32()?;
        self.dmc_status_enabled = r.read_bool()?;
        self.dmc_delayed_enable = r.read_bool()?;
        self.dmc_status_delay = r.read_i32()?;
        self.dmc_load_dma_countdown = r.read_i32()?;
        self.implicit_abort_pending = r.read_bool()?;
        self.implicit_abort_active = r.read_bool()?;
        self.clearing_frame_irq = r.read_bool()?;
        self.tri_output = if version >= 6 {
            r.read_i32()?
        } else {
            TRI_SEQUENCE[self.tri_pos as usize]
        };
        self.last4017 = if version >= 7 {
            r.read_u8()?
        } else {
            (if self.four_step { 0 } else { 0x80 }) | (if self.inhibit_irq { 0x40 } else { 0 })
        };
        if version >= 8 {
            let h = r.read_u8()?;
            self.halt_p0 = (h & 1) != 0;
            self.halt_p1 = (h & 2) != 0;
            self.halt_tri = (h & 4) != 0;
            self.halt_noise = (h & 8) != 0;
        } else {
            self.halt_p0 = self.p0.halt;
            self.halt_p1 = self.p1.halt;
            self.halt_tri = self.tri_control_flag;
            self.halt_noise = self.noise_halt;
        }
        Ok(())
    }
}

fn save_pulse(p: &Pulse, w: &mut StateWriter) {
    w.write_bool(p.enabled);
    w.write_i32(p.duty);
    w.write_bool(p.halt);
    w.write_bool(p.constant_vol);
    w.write_u8(p.vol);
    w.write_i32(p.period);
    w.write_i32(p.period_cnt);
    w.write_i32(p.waveform_pos);
    w.write_u8(p.len_cnt);
    w.write_bool(p.env_start);
    w.write_i32(p.env_div_cnt);
    w.write_i32(p.env_vol);
    w.write_bool(p.sweep_enabled);
    w.write_i32(p.sweep_period);
    w.write_bool(p.sweep_negate);
    w.write_i32(p.sweep_shift);
    w.write_i32(p.sweep_period_cnt);
    w.write_bool(p.sweep_reload);
    w.write_i32(p.sweep_target);
    w.write_u8(p.len_reload_value);
    w.write_bool(p.len_reload_flag);
}

fn load_pulse(p: &mut Pulse, r: &mut StateReader<'_>) -> EmuResult<()> {
    p.enabled = r.read_bool()?;
    p.duty = r.read_i32()?;
    p.halt = r.read_bool()?;
    p.constant_vol = r.read_bool()?;
    p.vol = r.read_u8()?;
    p.period = r.read_i32()?;
    p.period_cnt = r.read_i32()?;
    p.waveform_pos = r.read_i32()?;
    p.len_cnt = r.read_u8()?;
    p.env_start = r.read_bool()?;
    p.env_div_cnt = r.read_i32()?;
    p.env_vol = r.read_i32()?;
    p.sweep_enabled = r.read_bool()?;
    p.sweep_period = r.read_i32()?;
    p.sweep_negate = r.read_bool()?;
    p.sweep_shift = r.read_i32()?;
    p.sweep_period_cnt = r.read_i32()?;
    p.sweep_reload = r.read_bool()?;
    p.sweep_target = r.read_i32()?;
    p.len_reload_value = r.read_u8()?;
    p.len_reload_flag = r.read_bool()?;
    Ok(())
}

fn update_sweep_target(p: &mut Pulse, first: bool) {
    let mut addition = p.period >> p.sweep_shift;
    if p.sweep_negate {
        addition = if first { !addition } else { -addition };
    }
    p.sweep_target = p.period + addition;
}

fn pan_weight(pan: i32, left: bool) -> f64 {
    if pan == 0 {
        1.0
    } else if pan < 0 {
        if left {
            1.0
        } else {
            1.0 + pan as f64 / 100.0
        }
    } else if left {
        1.0 - pan as f64 / 100.0
    } else {
        1.0
    }
}

fn cpu_rate(machine: Machine) -> f64 {
    match machine {
        Machine::Ntsc => NTSC_CPU_RATE,
        Machine::Pal => PAL_CPU_RATE,
        Machine::Dendy => DENDY_CPU_RATE,
    }
}

fn noise_periods(machine: Machine) -> &'static [u16; 16] {
    if machine == Machine::Pal {
        &NOISE_PERIODS_PAL
    } else {
        &NOISE_PERIODS_NTSC
    }
}

fn dmc_periods(machine: Machine) -> &'static [u16; 16] {
    if machine == Machine::Pal {
        &DMC_PERIODS_PAL
    } else {
        &DMC_PERIODS_NTSC
    }
}

fn clamp_i16(v: i32) -> i16 {
    v.clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

fn reverse_bits(v: u8) -> u8 {
    let v = ((v & 0xF0) >> 4) | ((v & 0x0F) << 4);
    let v = ((v & 0xCC) >> 2) | ((v & 0x33) << 2);
    ((v & 0xAA) >> 1) | ((v & 0x55) << 1)
}
