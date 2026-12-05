//! Shared FDS sound register file (`fds_apu.c`, register interface only).

use crate::error::EmuResult;
use crate::savestate::{StateReader, StateWriter};

/// FDS sound register file (register storage without audio synthesis).
///
/// The W6A FDS conversions only expose the register interface: wave RAM with
/// its write-protection bit, the two envelope units and their read-back. The
/// carrier/modulator counters are kept because the registers write them and
/// therefore have to survive a save state.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FdsRegs {
    wave: [u8; 64],
    /// `EnvUnits[n].speed`.
    env_speed: [u8; 2],
    /// `EnvUnits[n].control`.
    env_control: [u8; 2],
    /// `EnvUnits[n].volume`.
    env_volume: [u8; 2],
    /// `EnvUnits[n].counter`.
    env_counter: [i32; 2],
    master_control: u8,
    master_env_speed: u8,
    cwave_freq: u16,
    cwave_control: u8,
    mod_freq: u16,
    mod_disabled: bool,
    sweep_bias: u32,
    mod_pos: u32,
    mod_output: i32,
}

/// `ENV_CTRL_DISABLE`.
const ENV_CTRL_DISABLE: u8 = 0x80;
/// `WAVE_WRITE_MODE` / `MOD_WRITE_MODE` / `WAVE_DISABLE`.
const WAVE_WRITE_MODE: u8 = 0x80;

impl Default for FdsRegs {
    fn default() -> FdsRegs {
        FdsRegs {
            wave: [0; 64],
            env_speed: [0; 2],
            env_control: [0; 2],
            env_volume: [0; 2],
            env_counter: [0; 2],
            master_control: 0,
            master_env_speed: 0,
            cwave_freq: 0,
            cwave_control: 0,
            mod_freq: 0,
            mod_disabled: false,
            sweep_bias: 0,
            mod_pos: 0,
            mod_output: 0,
        }
    }
}

impl FdsRegs {
    /// `FDSSoundReset` + the BIOS-style register preamble.
    pub(crate) fn power_on() -> FdsRegs {
        let mut regs = FdsRegs::default();
        regs.write(0x4080, 0x80);
        regs.write(0x408A, 0xE8);
        regs.write(0x4082, 0x00);
        regs.write(0x4083, 0x80);
        regs.write(0x4084, 0x80);
        regs.write(0x4085, 0x00);
        regs.write(0x4086, 0x00);
        regs.write(0x4087, 0x80);
        regs.write(0x4089, 0x00);
        regs
    }

    /// `FDSWaveRead` / `FDSEnvVolumeRead` / `FDSEnvModRead`.
    pub(crate) fn read(&self, addr: u16, open_bus: u8) -> u8 {
        match addr {
            0x4040..=0x407F => {
                // With the wave write mode cleared the chip reads at the
                // carrier position, which only the (unported) audio renderer
                // advances.
                let index = if (self.master_control & WAVE_WRITE_MODE) != 0 {
                    usize::from(addr & 0x3F)
                } else {
                    0
                };
                (open_bus & 0xC0) | self.wave[index]
            }
            0x4090 => (open_bus & 0xC0) | self.env_volume[0],
            0x4092 => (open_bus & 0xC0) | self.env_volume[1],
            _ => open_bus,
        }
    }

    /// `FDSSoundWrite`.
    pub(crate) fn write(&mut self, addr: u16, value: u8) {
        match addr {
            0x4040..=0x407F => {
                if (self.master_control & WAVE_WRITE_MODE) != 0 {
                    self.wave[usize::from(addr & 0x3F)] = value & 0x3F;
                }
            }
            0x4080 => self.write_envelope(0, value),
            0x4082 => self.cwave_freq = (self.cwave_freq & 0x0F00) | u16::from(value),
            0x4083 => {
                self.cwave_freq = (self.cwave_freq & 0x00FF) | (u16::from(value & 0x0F) << 8);
                self.cwave_control = value & 0xC0;
            }
            0x4084 => self.write_envelope(1, value),
            0x4085 => {
                self.sweep_bias = u32::from(value & 0x7F) << 4;
                self.mod_pos = 0;
            }
            0x4086 => self.mod_freq = (self.mod_freq & 0x0F00) | u16::from(value),
            0x4087 => {
                self.mod_freq = (self.mod_freq & 0x00FF) | (u16::from(value & 0x0F) << 8);
                self.mod_disabled = (value & WAVE_WRITE_MODE) != 0;
                if self.mod_disabled {
                    self.mod_pos = 0;
                }
            }
            0x4089 => self.master_control = value,
            0x408A => self.master_env_speed = value,
            _ => {}
        }
    }

    /// `FDSSReg0Write` / `FDSSReg3Write`.
    fn write_envelope(&mut self, index: usize, value: u8) {
        self.env_speed[index] = value & 0x3F;
        self.env_control[index] = value & 0xC0;
        self.env_counter[index] = i32::from(self.env_speed[index]) + 1;
        if (self.env_control[index] & ENV_CTRL_DISABLE) != 0 {
            self.env_volume[index] = self.env_speed[index];
        }
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.wave);
        w.write_bytes(&self.env_speed);
        w.write_bytes(&self.env_control);
        w.write_bytes(&self.env_volume);
        for n in self.env_counter {
            w.write_i32(n);
        }
        w.write_u8(self.master_control);
        w.write_u8(self.master_env_speed);
        w.write_u16(self.cwave_freq);
        w.write_u8(self.cwave_control);
        w.write_u16(self.mod_freq);
        w.write_bool(self.mod_disabled);
        w.write_u32(self.sweep_bias);
        w.write_u32(self.mod_pos);
        w.write_i32(self.mod_output);
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.wave)?;
        r.read_into(&mut self.env_speed)?;
        r.read_into(&mut self.env_control)?;
        r.read_into(&mut self.env_volume)?;
        for n in &mut self.env_counter {
            *n = r.read_i32()?;
        }
        self.master_control = r.read_u8()?;
        self.master_env_speed = r.read_u8()?;
        self.cwave_freq = r.read_u16()?;
        self.cwave_control = r.read_u8()?;
        self.mod_freq = r.read_u16()?;
        self.mod_disabled = r.read_bool()?;
        self.sweep_bias = r.read_u32()?;
        self.mod_pos = r.read_u32()?;
        self.mod_output = r.read_i32()?;
        Ok(())
    }
}

