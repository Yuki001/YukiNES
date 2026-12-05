//! Sibling CPU + bus pair.
//!
//! Owns `Cpu` and `Bus` as siblings to avoid cyclic mutable references. Splitting
//! them into siblings is what makes the object graph a tree; every CPU method
//! receives `&mut Bus`.

use crate::bus::Bus;
use crate::cpu::Cpu6502;
use crate::error::EmuResult;
use crate::savestate::{StateReader, StateWriter};

/// CPU plus bus of a running machine.
pub struct MachineCore {
    pub cpu: Cpu6502,
    pub bus: Bus,
}

impl MachineCore {
    /// Creates a machine core around a bus.
    pub fn new(bus: Bus) -> Self {
        MachineCore {
            cpu: Cpu6502::new(),
            bus,
        }
    }

    /// Executes one CPU instruction, interrupt entry, or in-progress VT DMA cycle.
    pub fn step_cpu(&mut self) {
        self.cpu.step(&mut self.bus);
    }

    /// Runs until the PPU completes a frame.
    pub fn step_frame(&mut self) {
        self.bus.ppu.frame_complete = false;
        while !self.bus.ppu.frame_complete {
            self.step_cpu();
        }
    }

    /// Serializes the machine state in canonical save-state field order.
    pub fn save_state(&self, w: &mut StateWriter) {
        self.bus.save_state_prefix(w);
        self.cpu.save_state(w, self.bus.ppu.nmi_asserted);
        self.bus.ppu.save_state(w);
        self.bus.apu.save_state(w);
        self.bus.input.controller1.save_state(w);
        self.bus.input.controller2.save_state(w);
    }

    pub(crate) fn save_vt_state(&self, w: &mut StateWriter) {
        self.cpu.save_vt_state(w);
        self.bus.save_vt_state(w);
        self.bus.ppu.save_vt_state(w);
        self.bus.apu.save_vt_state(w);
        if self.bus.vt_regs.is_some() {
            self.bus.cart.mapper.save_vt_state(w);
        }
    }

    pub(crate) fn load_vt_state(
        &mut self,
        r: &mut StateReader<'_>,
        has_onebus_apu: bool,
    ) -> EmuResult<()> {
        self.cpu.load_vt_state(r)?;
        self.bus.load_vt_state(r)?;
        self.bus.ppu.load_vt_state(r)?;
        self.bus.apu.load_vt_state(r, has_onebus_apu)?;
        if self.bus.vt_regs.is_some() {
            self.bus.cart.mapper.load_vt_state(r)?;
        }
        Ok(())
    }

    /// M0 snapshots carry the register file but predate the runtime payload.
    pub(crate) fn reset_vt_runtime(&mut self) {
        self.cpu.reset_vt_runtime();
        self.bus.reset_vt_runtime();
        self.bus.ppu.reset_vt_runtime();
        self.bus.apu.reset_vt_runtime();
    }

    /// Restores the machine state written by [`MachineCore::save_state`].
    pub fn load_state(&mut self, r: &mut StateReader<'_>, version: i32) -> EmuResult<()> {
        self.bus.load_state_prefix(r)?;
        let nmi = self.cpu.load_state(r)?;
        self.bus.ppu.nmi_asserted = nmi;
        self.bus.ppu.load_state(r, version)?;
        self.bus.apu.load_state(r, version)?;
        self.bus.input.controller1.load_state(r)?;
        self.bus.input.controller2.load_state(r)?;
        Ok(())
    }
}
