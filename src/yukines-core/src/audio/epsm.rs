//! Expansion Port Sound Module bus interface and clock-domain conversion.

use std::path::Path;

use super::ymf288::{self, Ymf288};
use crate::error::{EmuError, EmuResult};
use crate::machine::Machine;
use crate::savestate::{StateReader, StateWriter};

pub(crate) const STATE_TAG: &[u8; 4] = b"EPSM";

#[derive(Default)]
pub struct Epsm {
    pub chip: Ymf288,
    pending_out: Option<u8>,
    out_high: bool,
    address: u8,
    data: u8,
    cpu_phase: u32,
    sample_phase: u32,
    output: [i32; 2],
}

impl Epsm {
    pub(crate) fn load_firmware(&mut self, explicit: &str, rom_path: &str) {
        let rom = if explicit.trim().is_empty() {
            Path::new(rom_path).parent().and_then(|dir| {
                ymf288::ADPCM_ROM_NAMES
                    .iter()
                    .find_map(|name| ymf288::read_adpcm_rom(&dir.join(name)).ok())
            })
        } else {
            ymf288::read_adpcm_rom(Path::new(explicit)).ok()
        };
        if let Some(rom) = rom {
            self.chip = Ymf288::new(Some(&rom));
        }
    }

    pub fn irq_pending(&self) -> bool {
        self.chip.irq_pending()
    }

    pub(crate) fn queue_out_pins(&mut self, pins: u8) {
        self.pending_out = Some(pins);
    }

    pub(crate) fn commit_out_pins(&mut self, data_bus: u8) {
        let Some(pins) = self.pending_out.take() else {
            return;
        };
        let high = pins & 2 != 0;
        if high && !self.out_high {
            self.data = data_bus & 0xf0;
            self.address = ((data_bus & 4) >> 1) | ((data_bus & 8) >> 3);
        } else if !high && self.out_high {
            self.chip.write(self.address, self.data | (data_bus >> 4));
        }
        self.out_high = high;
    }

    pub(crate) fn change_region(&mut self, old: Machine, new: Machine) {
        // Preserve the fractional position between YMF288 master clocks.
        self.cpu_phase = (u64::from(self.cpu_phase) * u64::from(cpu_divisor(new))
            / u64::from(cpu_divisor(old))) as u32;
    }

    pub(crate) fn tick(&mut self, machine: Machine) -> [i32; 2] {
        // Half-Hz units keep the CPU clock conversion exact in all regions.
        let divisor = cpu_divisor(machine);
        self.cpu_phase += 2 * ymf288::CLOCK_RATE;
        let clocks = self.cpu_phase / divisor;
        self.cpu_phase %= divisor;

        let until_sample = ymf288::CLOCKS_PER_SAMPLE - self.sample_phase;
        if clocks >= until_sample {
            self.chip.clock(until_sample);
            let [left, right, ssg] = self.chip.generate();
            // Give the NES mixer signed 16-bit FM/rhythm input before adding SSG.
            self.output = [left, right]
                .map(|side| side.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) + (ssg >> 2));
            self.sample_phase = clocks - until_sample;
            self.chip.clock(self.sample_phase);
        } else {
            self.chip.clock(clocks);
            self.sample_phase += clocks;
        }
        self.output
    }

    pub(crate) fn reset(&mut self) {
        self.chip.reset();
        self.pending_out = None;
        self.out_high = false;
        self.address = 0;
        self.data = 0;
        self.cpu_phase = 0;
        self.sample_phase = 0;
        self.output = [0; 2];
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bool(self.pending_out.is_some());
        w.write_u8(self.pending_out.unwrap_or(0));
        w.write_bool(self.out_high);
        w.write_u8(self.address);
        w.write_u8(self.data);
        w.write_u32(self.cpu_phase);
        w.write_u32(self.sample_phase);
        for side in self.output {
            w.write_i32(side);
        }
        self.chip.save_state(w);
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>, machine: Machine) -> EmuResult<()> {
        let pending = r.read_bool()?;
        let pins = r.read_u8()?;
        self.pending_out = pending.then_some(pins);
        self.out_high = r.read_bool()?;
        self.address = r.read_u8()?;
        self.data = r.read_u8()?;
        let cpu_phase = r.read_u32()?;
        let sample_phase = r.read_u32()?;
        self.output = [r.read_i32()?, r.read_i32()?];
        // The legacy state does not store the source region. NTSC has the
        // largest divisor, and the phase must fit the current region on load.
        if self.address > 3
            || cpu_phase >= cpu_divisor(Machine::Ntsc)
            || sample_phase >= ymf288::CLOCKS_PER_SAMPLE
        {
            return Err(EmuError::corrupt_state("Invalid EPSM clock or port state."));
        }
        self.cpu_phase = cpu_phase % cpu_divisor(machine);
        self.sample_phase = sample_phase;
        self.chip.load_state(r)
    }
}

fn cpu_divisor(machine: Machine) -> u32 {
    (machine.cpu_rate() * 2.0) as u32
}
