//! Expansion audio and the RC666 register bus. The sequencer and speech
//! reader fetch cartridge bytes on M2, independently of host audio output.
mod n163;
mod pcm;
mod sequence;
mod speech;

use crate::audio::{
    calibration, fds::FdsAudio, mmc5::Mmc5Audio, opll::Opll, sunsoft5b::Sunsoft5bAudio,
    vrc6::Vrc6Audio, vrc7, AudioChannel,
};
use crate::error::{EmuError, EmuResult};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::Machine;

pub(super) struct Audio {
    vrc6: Vrc6Audio,
    vrc6_ctrl: u8,
    vrc6_vol: u8,
    fds: FdsAudio,
    fds_ctrl: u8,
    fds_upload: bool,
    opll: Box<Opll>,
    opll_timer: f64,
    opll_out: i32,
    opll_ctrl: u8,
    n163: n163::Wavetable,
    s5b: Sunsoft5bAudio,
    s5b_reg: u8,
    s5b_ctrl: u8,
    mmc5: Mmc5Audio,
    mmc5_ctrl: u8,
    pcm: pcm::Pcm,
    speech: speech::Speech,
    seq: sequence::Sequencer,
}

impl Default for Audio {
    fn default() -> Self {
        let mut s5b = Sunsoft5bAudio::new();
        s5b.write_register(7, 0x3f);
        Self {
            vrc6: Vrc6Audio::new(),
            vrc6_ctrl: 0,
            vrc6_vol: 15,
            fds: FdsAudio::new(),
            fds_ctrl: 0x8f,
            fds_upload: false,
            opll: Box::default(),
            opll_timer: 0.0,
            opll_out: 0,
            opll_ctrl: 0x8f,
            n163: n163::Wavetable::default(),
            s5b,
            s5b_reg: 0,
            s5b_ctrl: 0x8f,
            mmc5: Mmc5Audio::new(),
            mmc5_ctrl: 0x8f,
            pcm: pcm::Pcm::default(),
            speech: speech::Speech::default(),
            seq: sequence::Sequencer::default(),
        }
    }
}

impl Audio {
    pub(super) fn peek(&self, cart: &CartData, addr: u16, open: u8) -> Option<u8> {
        Some(match addr {
            0x4040..=0x407f | 0x4090 | 0x4092 => self.fds.read(addr, open),
            0x4180 => {
                if cart.prg.len() >= 0x7c_0000 {
                    0x5e
                } else {
                    0
                }
            }
            0x4181 => self.seq.status(),
            0x41a9 => self.vrc6_ctrl,
            0x41aa => self.vrc6_vol,
            0x41ab => self.fds_ctrl,
            0x41ae => self.opll_ctrl,
            0x41b0 => self.n163.addr,
            0x41b1 => self.n163.peek(),
            0x41b2 => self.n163.control,
            0x41b3 => self.s5b_reg,
            0x41b5 => self.s5b_ctrl,
            0x41b6 => self.n163.window,
            0x41c0 => self.pcm.dac,
            0x41c1 => self.mmc5.peek_register(0x15),
            0x41c2 => self.mmc5_ctrl,
            0x41c3 => 0xd6,
            0x41c8 => 0x6d,
            0x41ce => 0xa3,
            0x41fe => self.speech.status(cart),
            _ => return None,
        })
    }

    pub(super) fn read(&mut self, cart: &CartData, addr: u16, open: u8) -> Option<u8> {
        let value = self.peek(cart, addr, open);
        if addr == 0x41b1 {
            self.n163.advance();
        }
        value
    }

    pub(super) fn write(&mut self, cart: &CartData, addr: u16, value: u8, bank: u8) -> bool {
        match addr {
            0x4180 => {
                if value == 0x5e {
                    self.seq.play(&cart.prg, bank);
                }
            }
            0x4181 => self.seq = sequence::Sequencer::default(),
            0x41fe => self.speech.play(cart, value),
            _ => {
                self.seq.cpu_write(addr);
                return self.write_port(addr, value);
            }
        }
        true
    }

    fn write_port(&mut self, addr: u16, value: u8) -> bool {
        match addr {
            0x4023 => {}
            0x4040..=0x408a => {
                if addr == 0x4089 {
                    self.fds_upload = value & 0x80 != 0;
                }
                self.fds.write(addr, value);
            }
            0x41a0..=0x41a2 | 0x9000..=0x9002 => {
                self.vrc6.write_pulse(0, usize::from(addr & 3), value)
            }
            0x41a3..=0x41a5 => self.vrc6.write_pulse(1, usize::from(addr - 0x41a3), value),
            0xa000..=0xa002 => self.vrc6.write_pulse(1, usize::from(addr & 3), value),
            0x41a6..=0x41a8 => self.vrc6.write_saw(usize::from(addr - 0x41a6), value),
            0xb000..=0xb002 => self.vrc6.write_saw(usize::from(addr & 3), value),
            0x41a9 => self.vrc6_ctrl = value & 7,
            0x41aa => self.vrc6_vol = value & 15,
            0x41ab => self.fds_ctrl = value & 0x8f,
            0x41ac | 0x9010 => self.opll.write_io(0, value),
            0x41ad | 0x9030 => self.opll.write_io(1, value),
            0x41ae => self.opll_ctrl = value & 0x8f,
            0x41b0 | 0xf800 => self.n163.addr = value,
            0x41b1 => self.n163.write(value),
            0x41b2 => self.n163.control = value & 0xef,
            0x41b3 | 0xc000 => self.s5b_reg = value & 15,
            0x41b4 | 0xe000 => self.s5b.write_register(usize::from(self.s5b_reg), value),
            0x41b5 => self.s5b_ctrl = value & 0x8f,
            0x41b6 => self.n163.set_page(value),
            0x41b8..=0x41bf => self.mmc5.write_register(usize::from(addr & 7), value),
            0x41c1 => self.mmc5.write_register(0x15, value),
            0x41c0 | 0x41c2..=0x41ec => {
                if addr == 0x41c2 {
                    self.mmc5_ctrl = value & 0xcf;
                }
                self.pcm.write(addr, value, self.mmc5_ctrl & 0x40 != 0);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn tick(&mut self, cart: &CartData, machine: Machine) {
        if let Some((addr, value)) = self.seq.tick() {
            self.write_port(addr, value);
        }
        self.vrc6.clock();
        if !self.fds_upload {
            self.fds.clock();
        }
        vrc7::clock(
            &mut self.opll,
            &mut self.opll_timer,
            &mut self.opll_out,
            machine,
        );
        self.n163.tick();
        self.s5b.clock_region(machine);
        self.mmc5.clock(machine);
        if self.mmc5_ctrl & 0x40 != 0 {
            self.pcm.tick();
        }
        self.speech.tick(cart, machine);
    }

    pub(super) fn mix(&self, gains: &[f32]) -> f32 {
        use AudioChannel::*;
        // Board DAC units: one VRC6 pulse step is 192, one MMC5 step is 64.
        const UNIT: f32 = calibration::PULSE_STEP / 192.0;
        // At full envelope the FDS contributes 32 * 3 per wave step.
        // The 5B's bipolar output has a swing of +/-4 per DAC step.
        const FDS_GAIN: f32 = 96.0 * UNIT / calibration::FDS_STEP;
        const PSG_GAIN: f32 = 8.0 * UNIT / calibration::SUNSOFT5B_STEP;
        let gain = |channel: AudioChannel| gains.get(channel.index()).copied().unwrap_or(1.0);
        let volume = |reg: u8| {
            if reg & 0x80 != 0 {
                f32::from(reg & 15) / 15.0
            } else {
                0.0
            }
        };
        let vrc6 = if self.vrc6_ctrl & 3 == 0 {
            0.0
        } else {
            self.vrc6.output() * f32::from(self.vrc6_vol) / 15.0
        };
        let pcm = if self.mmc5_ctrl & 0x40 != 0 {
            self.pcm.output() as f32 * 16.0 * UNIT
        } else {
            0.0
        };
        let fds = if self.fds_upload {
            0.0
        } else {
            self.fds.output() * FDS_GAIN * volume(self.fds_ctrl)
        };
        vrc6 * gain(Vrc6)
            + fds * gain(Fds)
            + self.opll_out as f32 * vrc7::BOARD_STEP * volume(self.opll_ctrl) * gain(Vrc7)
            + f32::from(self.n163.output) * UNIT * volume(self.n163.control) * gain(Namco163)
            - self.s5b.output() * PSG_GAIN * volume(self.s5b_ctrl) * gain(Sunsoft5B)
            + (pcm - self.mmc5.output() / 3.0) * volume(self.mmc5_ctrl) * gain(Mmc5)
            + f32::from(self.speech.level) * (UNIT / 8.0) * gain(TaikeeAdpcm)
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&[
            self.vrc6_ctrl,
            self.vrc6_vol,
            self.fds_ctrl,
            self.opll_ctrl,
            self.s5b_reg,
            self.s5b_ctrl,
            self.mmc5_ctrl,
        ]);
        self.vrc6.save_state(w);
        w.write_bool(self.fds_upload);
        self.fds.save_state(w);
        self.opll.save_state(w);
        w.write_f64(self.opll_timer);
        w.write_i32(self.opll_out);
        self.n163.save(w);
        self.s5b.save_state(w);
        self.mmc5.save_state(w);
        self.pcm.save(w);
        self.speech.save(w);
        self.seq.save(w);
    }

    pub(super) fn load(&mut self, cart: &CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.vrc6_ctrl = r.read_u8()?;
        self.vrc6_vol = r.read_u8()?;
        self.fds_ctrl = r.read_u8()?;
        self.opll_ctrl = r.read_u8()?;
        self.s5b_reg = r.read_u8()?;
        self.s5b_ctrl = r.read_u8()?;
        self.mmc5_ctrl = r.read_u8()?;
        self.vrc6.load_state(r)?;
        self.fds_upload = r.read_bool()?;
        self.fds.load_state(r)?;
        self.opll.load_state(r)?;
        self.opll_timer = r.read_f64()?;
        self.opll_out = r.read_i32()?;
        if !(0.0..=36.0).contains(&self.opll_timer) || self.s5b_reg > 15 {
            return Err(EmuError::corrupt_state("Invalid RC666 audio state"));
        }
        self.n163.load(r)?;
        self.s5b.load_state(r)?;
        self.mmc5.load_state(r)?;
        self.pcm.load(r)?;
        self.speech.load(cart, r)?;
        self.seq.load(r)
    }
}
