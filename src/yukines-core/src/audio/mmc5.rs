//! MMC5 expansion audio: two pulse channels (duty/envelope/length, no sweep)
//! plus an 8-bit raw PCM channel.
//!
//! The chip clocks envelope and length at ~240 Hz. PCM accepts direct
//! $5011 writes or CPU reads at $8000-$BFFF. Zero trips the PCM IRQ
//! latch without changing the DAC. Reading $5010 acknowledges it.

use crate::audio::calibration::{MMC5_PCM_STEP, PULSE_STEP};
use crate::savestate::{StateReader, StateWriter};
use crate::Machine;

const DUTIES: [[u8; 8]; 4] = [
    [0, 1, 0, 0, 0, 0, 0, 0],
    [0, 1, 1, 0, 0, 0, 0, 0],
    [0, 1, 1, 1, 1, 0, 0, 0],
    [1, 0, 0, 1, 1, 1, 1, 1],
];

const LENGTH_TABLE: [u8; 32] = [
    10, 254, 20, 2, 40, 4, 80, 6, 160, 8, 60, 10, 14, 12, 26, 14, 12, 16, 24, 18, 48, 20, 96, 22,
    192, 24, 72, 26, 16, 28, 32, 30,
];

#[derive(Clone, Copy, Debug, Default)]
struct Pulse {
    duty: i32,
    halt: bool, // envelope loop / length halt
    constant_vol: bool,
    vol: i32,
    period: i32,
    period_cnt: i32,
    waveform_pos: i32,
    len_cnt: u8,
    env_start: bool,
    env_div_cnt: i32,
    env_vol: i32,
}

impl Pulse {
    fn new() -> Pulse {
        Pulse {
            period_cnt: 1,
            ..Pulse::default()
        }
    }
}

/// MMC5 audio unit.
#[derive(Clone, Debug)]
pub struct Mmc5Audio {
    p: [Pulse; 2],
    enabled: [bool; 2],

    // ~240 Hz envelope + length clock, driven by the chip itself
    frame_timer: f64,

    // raw PCM
    pcm_read_mode: bool,
    pcm_irq_enabled: bool,
    pcm_irq_pending: bool,
    revision_a: bool,
    pcm_output: u8,

    clk: bool,
}

impl Default for Mmc5Audio {
    fn default() -> Self {
        Mmc5Audio::new()
    }
}

impl Mmc5Audio {
    /// Board images do not identify the silicon revision. Default to MMC5A.
    pub fn new() -> Mmc5Audio {
        Self::with_revision_a(true)
    }

    /// Selects the fixed $5010 readback bit (clear on letterless MMC5).
    pub fn with_revision_a(revision_a: bool) -> Mmc5Audio {
        Mmc5Audio {
            p: [Pulse::new(), Pulse::new()],
            enabled: [false; 2],
            frame_timer: 0.0,
            pcm_read_mode: false,
            pcm_irq_enabled: false,
            pcm_irq_pending: false,
            revision_a,
            pcm_output: 0,
            clk: false,
        }
    }

    /// Writes to `$5000-$5015` (low five bits of the address).
    pub fn write_register(&mut self, a: usize, v: u8) {
        match a {
            0x10 => {
                self.pcm_read_mode = (v & 0x01) != 0;
                self.pcm_irq_enabled = (v & 0x80) != 0;
                // switching modes does not touch the DAC
            }
            0x11 => {
                if !self.pcm_read_mode {
                    self.accept_pcm(v);
                }
            }
            0x0 | 0x4 => {
                let p = &mut self.p[(a >> 2).min(1)];
                p.duty = i32::from(v >> 6);
                p.halt = (v & 0x20) != 0;
                p.constant_vol = (v & 0x10) != 0;
                p.vol = i32::from(v & 0x0F);
            }
            0x2 | 0x6 => {
                let index = (a >> 2).min(1);
                let p = &mut self.p[index];
                p.period = (p.period & !0xFF) | i32::from(v);
            }
            0x3 | 0x7 => {
                let index = (a >> 2).min(1);
                let p = &mut self.p[index];
                p.period = (p.period & 0xFF) | (i32::from(v & 0x07) << 8);
                if self.enabled[index] {
                    p.len_cnt = LENGTH_TABLE[usize::from(v >> 3)];
                }
                p.env_start = true;
                p.waveform_pos = 0;
            }
            0x15 => {
                self.enabled[0] = (v & 1) != 0;
                self.enabled[1] = (v & 2) != 0;
                if !self.enabled[0] {
                    self.p[0].len_cnt = 0;
                }
                if !self.enabled[1] {
                    self.p[1].len_cnt = 0;
                }
            }
            _ => {}
        }
    }

    /// Reading $5010 clears the trip latch even when its output is masked.
    pub fn read_register(&mut self, a: usize) -> u8 {
        let value = self.peek_register(a);
        if a == 0x10 {
            self.pcm_irq_pending = false;
        }
        value
    }

    /// Observes status without acknowledging an interrupt.
    pub fn peek_register(&self, a: usize) -> u8 {
        match a {
            0x10 => (u8::from(self.irq_line()) << 7) | u8::from(self.revision_a),
            0x15 => {
                (u8::from(self.p[0].len_cnt > 0)) | (u8::from(self.p[1].len_cnt > 0) << 1)
            }
            _ => 0,
        }
    }

    /// Whether the PCM channel is in read mode.
    pub fn pcm_read_mode(&self) -> bool {
        self.pcm_read_mode
    }

    /// The enable bit gates both the IRQ pin and the readable status bit.
    pub fn irq_line(&self) -> bool {
        self.pcm_irq_enabled && self.pcm_irq_pending
    }

    fn accept_pcm(&mut self, value: u8) {
        // The latch tracks the last accepted sample, even with IRQs disabled.
        self.pcm_irq_pending = value == 0;
        if value != 0 {
            self.pcm_output = value;
        }
    }

    /// Observe the byte on the CPU bus, including instruction fetches.
    pub fn handle_pcm_read(&mut self, addr: u16, value: u8) {
        if self.pcm_read_mode && (0x8000..=0xBFFF).contains(&addr) {
            self.accept_pcm(value);
        }
    }

    /// Clocks once per CPU cycle (pulse timers run every other cycle, like the
    /// 2A03; envelope and length run at ~240 Hz off the chip clock).
    pub fn clock(&mut self, machine: Machine) {
        self.clk = !self.clk;
        if self.clk {
            for p in &mut self.p {
                p.period_cnt -= 1;
                if p.period_cnt <= 0 {
                    p.period_cnt = p.period + 1;
                    p.waveform_pos = (p.waveform_pos + 1) & 7;
                }
            }
        }

        let cycles_per_tick = match machine {
            Machine::Pal => 1662607.0 / 240.0,
            Machine::Dendy => 1773447.5 / 240.0,
            _ => 1789772.5 / 240.0,
        };
        self.frame_timer += 1.0;
        if self.frame_timer >= cycles_per_tick {
            self.frame_timer -= cycles_per_tick;
            for p in &mut self.p {
                tick_envelope(p);
                tick_length(p);
            }
        }
    }

    fn pulse_output(p: &Pulse) -> i32 {
        // Frequency values less than 8 do NOT silence the MMC5 pulse
        // channels; they output ultrasonic frequencies.
        if p.len_cnt == 0 || DUTIES[(p.duty & 3) as usize][(p.waveform_pos & 7) as usize] == 0 {
            0
        } else if p.constant_vol {
            p.vol
        } else {
            p.env_vol
        }
    }

    /// Hardware-calibrated output. MMC5 polarity is inverted relative to the
    /// 2A03; a full pulse has approximately the same amplitude.
    pub fn output(&self) -> f32 {
        -((Self::pulse_output(&self.p[0]) + Self::pulse_output(&self.p[1])) as f32 * PULSE_STEP
            + f32::from(self.pcm_output) * MMC5_PCM_STEP)
    }

    /// Serializes the chip in canonical save-state order.
    pub fn save_state(&self, w: &mut StateWriter) {
        for p in &self.p {
            w.write_i32(p.duty);
            w.write_bool(p.halt);
            w.write_bool(p.constant_vol);
            w.write_i32(p.vol);
            w.write_i32(p.period);
            w.write_i32(p.period_cnt);
            w.write_i32(p.waveform_pos);
            w.write_u8(p.len_cnt);
            w.write_bool(p.env_start);
            w.write_i32(p.env_div_cnt);
            w.write_i32(p.env_vol);
        }
        w.write_bool(self.enabled[0]);
        w.write_bool(self.enabled[1]);
        w.write_bool(self.pcm_read_mode);
        // Old states stored a boolean here. Keep the following RAM at its old offset.
        w.write_u8(u8::from(self.pcm_irq_enabled) | (u8::from(self.pcm_irq_pending) << 1));
        w.write_u8(self.pcm_output);
        w.write_bool(self.clk);
        w.write_f64(self.frame_timer);
    }

    /// Restores the state written by [`Mmc5Audio::save_state`].
    pub fn load_state(&mut self, r: &mut StateReader<'_>) -> crate::error::EmuResult<()> {
        for p in &mut self.p {
            p.duty = r.read_i32()?;
            p.halt = r.read_bool()?;
            p.constant_vol = r.read_bool()?;
            p.vol = r.read_i32()?;
            p.period = r.read_i32()?;
            p.period_cnt = r.read_i32()?;
            p.waveform_pos = r.read_i32()?;
            p.len_cnt = r.read_u8()?;
            p.env_start = r.read_bool()?;
            p.env_div_cnt = r.read_i32()?;
            p.env_vol = r.read_i32()?;
        }
        self.enabled[0] = r.read_bool()?;
        self.enabled[1] = r.read_bool()?;
        self.pcm_read_mode = r.read_bool()?;
        let irq = r.read_u8()?;
        self.pcm_irq_enabled = irq & 1 != 0;
        self.pcm_irq_pending = irq & 2 != 0;
        self.pcm_output = r.read_u8()?;
        self.clk = r.read_bool()?;
        self.frame_timer = r.read_f64()?;
        Ok(())
    }
}

fn tick_envelope(p: &mut Pulse) {
    if p.env_start {
        p.env_start = false;
        p.env_vol = 15;
        p.env_div_cnt = p.vol;
    } else {
        p.env_div_cnt -= 1;
        if p.env_div_cnt < 0 {
            p.env_div_cnt = p.vol;
            if p.env_vol > 0 {
                p.env_vol -= 1;
            } else if p.halt {
                p.env_vol = 15;
            }
        }
    }
}

fn tick_length(p: &mut Pulse) {
    if p.len_cnt > 0 && !p.halt {
        p.len_cnt -= 1;
    }
}
