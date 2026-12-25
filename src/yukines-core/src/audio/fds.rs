//! FDS wavetable, envelopes and signed modulation unit
//! (`Core/NES/Mappers/Audio/FdsAudio.h`).

use crate::audio::calibration::FDS_STEP;
use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

const MOD_STEPS: [i32; 8] = [0, 1, 2, 4, 0, -4, -2, -1];
const MASTER_LEVELS: [i32; 4] = [36, 24, 17, 14];

/// Signed 7-bit wrap-around helper.
fn signed7(value: i32) -> i32 {
    ((value + 64) & 127) - 64
}

#[derive(Clone, Debug)]
struct Envelope {
    gain: i32,
    frequency: i32,
    master_speed: i32,
    speed: i32,
    timer: i32,
    off: bool,
    increase: bool,
}

impl Envelope {
    fn new() -> Envelope {
        Envelope {
            gain: 0,
            frequency: 0,
            master_speed: 0xE8,
            speed: 0,
            timer: 0,
            off: false,
            increase: false,
        }
    }

    fn reset_timer(&mut self) {
        self.timer = 8 * (self.speed + 1) * (self.master_speed + 1);
    }

    fn write(&mut self, value: u8) {
        self.speed = i32::from(value & 63);
        self.off = (value & 128) != 0;
        self.increase = (value & 64) != 0;
        self.reset_timer();
        if self.off {
            self.gain = self.speed;
        }
    }

    fn clock(&mut self) {
        if self.off || self.master_speed == 0 {
            return;
        }
        self.timer -= 1;
        if self.timer <= 0 {
            self.reset_timer();
            if self.increase && self.gain < 32 {
                self.gain += 1;
            } else if !self.increase && self.gain > 0 {
                self.gain -= 1;
            }
        }
    }

    fn save(&self, w: &mut StateWriter) {
        w.write_i32(self.gain);
        w.write_i32(self.frequency);
        w.write_i32(self.master_speed);
        w.write_i32(self.speed);
        w.write_i32(self.timer);
        w.write_bool(self.off);
        w.write_bool(self.increase);
    }

    fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.gain = r.read_i32()?;
        self.frequency = r.read_i32()?;
        self.master_speed = r.read_i32()?;
        self.speed = r.read_i32()?;
        self.timer = r.read_i32()?;
        self.off = r.read_bool()?;
        self.increase = r.read_bool()?;
        if !(0..=63).contains(&self.gain)
            || !(0..=4095).contains(&self.frequency)
            || !(0..=255).contains(&self.master_speed)
            || !(0..=63).contains(&self.speed)
            || !(0..=8 * 64 * 256).contains(&self.timer)
        {
            return Err(EmuError::corrupt_state("Invalid FDS envelope"));
        }
        Ok(())
    }
}

/// FDS audio unit (`$4040-$4092`).
#[derive(Clone, Debug)]
pub struct FdsAudio {
    wave: [u8; 64],
    r#mod: [u8; 64],
    volume: Envelope,
    depth: Envelope,
    write_wave: bool,
    halt: bool,
    halt_envelopes: bool,
    halt_mod: bool,
    master: i32,
    wave_pos: i32,
    wave_phase: i32,
    mod_pos: i32,
    mod_phase: i32,
    counter: i32,
    mod_freq: i32,
    output: f32,
}

impl Default for FdsAudio {
    fn default() -> Self {
        FdsAudio::new()
    }
}

impl FdsAudio {
    /// Creates a powered-on unit.
    pub fn new() -> FdsAudio {
        FdsAudio {
            wave: [0; 64],
            r#mod: [0; 64],
            volume: Envelope::new(),
            depth: Envelope::new(),
            write_wave: false,
            halt: false,
            halt_envelopes: false,
            halt_mod: false,
            master: 0,
            wave_pos: 0,
            wave_phase: 0,
            mod_pos: 0,
            mod_phase: 0,
            counter: 0,
            mod_freq: 0,
            output: 0.0,
        }
    }

    /// Current output level.
    pub fn output(&self) -> f32 {
        self.output
    }

    /// Register write (`$4040-$408A`).
    pub fn write(&mut self, addr: u16, value: u8) {
        if (0x4040..=0x407F).contains(&addr) {
            if self.write_wave {
                self.wave[(addr & 63) as usize] = value & 63;
            }
            return;
        }
        match addr {
            0x4080 => self.volume.write(value),
            0x4082 => self.volume.frequency = (self.volume.frequency & 0xF00) | i32::from(value),
            0x4083 => {
                self.volume.frequency =
                    (self.volume.frequency & 255) | (i32::from(value & 15) << 8);
                self.halt = (value & 128) != 0;
                self.halt_envelopes = (value & 64) != 0;
                if self.halt {
                    self.wave_pos = 0;
                }
                if self.halt_envelopes {
                    self.volume.reset_timer();
                    self.depth.reset_timer();
                }
            }
            0x4084 => self.depth.write(value),
            0x4085 => self.counter = signed7(i32::from(value)),
            0x4086 => self.mod_freq = (self.mod_freq & 0xF00) | i32::from(value),
            0x4087 => {
                self.mod_freq = (self.mod_freq & 255) | (i32::from(value & 15) << 8);
                self.halt_mod = (value & 128) != 0;
                if self.halt_mod {
                    self.mod_phase = 0;
                }
            }
            0x4088 => {
                if self.halt_mod {
                    let pos = (self.mod_pos & 63) as usize;
                    let next = ((self.mod_pos + 1) & 63) as usize;
                    self.r#mod[pos] = value & 7;
                    self.r#mod[next] = value & 7;
                    self.mod_pos = (self.mod_pos + 2) & 63;
                }
            }
            0x4089 => {
                self.master = i32::from(value & 3);
                self.write_wave = (value & 128) != 0;
            }
            0x408A => {
                self.volume.master_speed = i32::from(value);
                self.depth.master_speed = i32::from(value);
            }
            _ => {}
        }
    }

    /// Register read (`$4040-$4097`).
    pub fn read(&self, addr: u16, open: u8) -> u8 {
        if (0x4040..=0x407F).contains(&addr) {
            let index = if self.write_wave {
                (addr & 63) as usize
            } else {
                self.wave_pos as usize
            };
            return (open & 0xC0) | self.wave[index];
        }
        match addr {
            0x4090 => (open & 0xC0) | (self.volume.gain as u8),
            0x4092 => (open & 0xC0) | (self.depth.gain as u8),
            0x4097 => (open & 128) | (self.counter as u8 & 127),
            _ => open,
        }
    }

    fn modulation(&self) -> i32 {
        let mut temp = self.counter * self.depth.gain;
        let mut remainder = temp & 15;
        temp >>= 4;
        if remainder > 0 && (temp & 128) == 0 {
            temp += if self.counter < 0 { -1 } else { 2 };
        }
        if temp >= 192 {
            temp -= 256;
        } else if temp < -64 {
            temp += 256;
        }
        temp *= self.volume.frequency;
        remainder = temp & 63;
        temp >>= 6;
        temp + i32::from(remainder >= 32)
    }

    /// Clocks once per CPU cycle.
    pub fn clock(&mut self) {
        if !self.halt && !self.halt_envelopes {
            self.volume.clock();
            self.depth.clock();
        }
        if !self.halt_mod && self.mod_freq > 0 {
            self.mod_phase += self.mod_freq;
            if self.mod_phase >= 65536 {
                self.mod_phase &= 65535;
                let step = self.r#mod[(self.mod_pos & 63) as usize];
                self.counter = if step == 4 {
                    0
                } else {
                    signed7(self.counter + MOD_STEPS[step as usize])
                };
                self.mod_pos = (self.mod_pos + 1) & 63;
            }
        }
        // 0..63 DAC scale; the APU's existing filters remove DC.
        if !self.write_wave {
            self.output = (i32::from(self.wave[self.wave_pos as usize])
                * i32::min(self.volume.gain, 32)
                * MASTER_LEVELS[self.master as usize]) as f32
                / 1152.0
                * FDS_STEP;
        }
        let pitch = self.volume.frequency + self.modulation();
        if !self.halt && pitch > 0 {
            self.wave_phase += pitch;
            if self.wave_phase >= 65536 {
                self.wave_phase &= 65535;
                self.wave_pos = (self.wave_pos + 1) & 63;
            }
        }
    }

    /// Serializes the unit in canonical save-state order.
    pub fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.wave);
        w.write_bytes(&self.r#mod);
        self.volume.save(w);
        self.depth.save(w);
        w.write_bool(self.write_wave);
        w.write_bool(self.halt);
        w.write_bool(self.halt_envelopes);
        w.write_bool(self.halt_mod);
        for n in [
            self.master,
            self.wave_pos,
            self.wave_phase,
            self.mod_pos,
            self.mod_phase,
            self.counter,
            self.mod_freq,
        ] {
            w.write_i32(n);
        }
        w.write_f32(self.output);
    }

    /// Restores the state written by [`FdsAudio::save_state`].
    pub fn load_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        let mut chip = Self::new();
        chip.read_state(r)?;
        *self = chip;
        Ok(())
    }

    fn read_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.wave)?;
        r.read_into(&mut self.r#mod)?;
        self.volume.load(r)?;
        self.depth.load(r)?;
        self.write_wave = r.read_bool()?;
        self.halt = r.read_bool()?;
        self.halt_envelopes = r.read_bool()?;
        self.halt_mod = r.read_bool()?;
        self.master = r.read_i32()?;
        self.wave_pos = r.read_i32()?;
        self.wave_phase = r.read_i32()?;
        self.mod_pos = r.read_i32()?;
        self.mod_phase = r.read_i32()?;
        self.counter = r.read_i32()?;
        self.mod_freq = r.read_i32()?;
        self.output = r.read_f32()?;
        if self.wave.iter().any(|&v| v > 63)
            || self.r#mod.iter().any(|&v| v > 7)
            || self.master as usize >= MASTER_LEVELS.len()
            || self.wave_pos as usize >= self.wave.len()
            || self.mod_pos as usize >= self.r#mod.len()
            || !(0..=65535).contains(&self.wave_phase)
            || !(0..=65535).contains(&self.mod_phase)
            || !(-64..=63).contains(&self.counter)
            || !(0..=4095).contains(&self.mod_freq)
            || !self.output.is_finite()
        {
            return Err(EmuError::corrupt_state("Invalid FDS oscillator"));
        }
        Ok(())
    }
}
