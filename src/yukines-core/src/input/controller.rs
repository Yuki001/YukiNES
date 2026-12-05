//! Standard joypad shift-register implementation.
//!
//! Buttons are latched into the shift register by the strobe (on an APU GET
//! cycle); reads return the MSB and arm a 2-cycle counter, after which the
//! register actually shifts — so two reads on consecutive CPU cycles return
//! the same bit.

use crate::error::EmuResult;
use crate::savestate::{StateReader, StateWriter};

/// One standard controller.
#[derive(Clone, Debug, Default)]
pub struct Controller {
    /// Live button state, bit 0 = A ... bit 7 = Right.
    state: u8,
    /// Button shift register; the MSB is the bit returned by reads.
    pub shift_register: u8,
    /// Set to 2 by each read; the register shifts when it reaches 0
    /// (decremented once per APU cycle while not strobing).
    pub shift_counter: i32,
}

impl Controller {
    /// Installs the live button state.
    pub fn set_buttons(&mut self, buttons: u8) {
        self.state = buttons;
    }

    /// Live button state (bit 0 = A ... bit 7 = Right).
    pub fn live_state(&self) -> u8 {
        self.state
    }

    /// Reloads the shift register from the live button state.
    pub fn latch_shift(&mut self) {
        self.shift_register = reverse_bits(self.state);
    }

    /// Shift processing tick — runs once per APU (CPU) cycle.
    pub fn shift_tick(&mut self) {
        if self.shift_counter != 0 {
            self.shift_counter -= 1;
            if self.shift_counter == 0 {
                self.shift_register = (self.shift_register << 1) | 1;
            }
        }
    }

    /// Bit access without shifting (Four Score protocol).
    pub fn peek_bit(&self, index: usize) -> u8 {
        (self.state >> index.clamp(0, 7)) & 1
    }

    /// Reads the current bit (MSB of the shift register); the upper three bits
    /// come from open bus.
    pub fn read(&mut self, open_bus: u8) -> u8 {
        self.shift_counter = 2;
        (self.shift_register >> 7) | (open_bus & 0xE0)
    }

    /// Serializes the controller (legacy strobe/index slots preserved).
    pub fn save_state(&self, w: &mut StateWriter) {
        w.write_bool(false); // legacy strobe slot
        w.write_u8(self.state);
        w.write_i32(0); // legacy shift-index slot
        w.write_u8(self.shift_register);
        w.write_i32(self.shift_counter);
    }

    /// Restores the controller state.
    pub fn load_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_bool()?;
        self.state = r.read_u8()?;
        r.read_i32()?;
        self.shift_register = r.read_u8()?;
        self.shift_counter = r.read_i32()?;
        Ok(())
    }
}

fn reverse_bits(v: u8) -> u8 {
    let v = ((v & 0xF0) >> 4) | ((v & 0x0F) << 4);
    let v = ((v & 0xCC) >> 2) | ((v & 0x33) << 2);
    ((v & 0xAA) >> 1) | ((v & 0x55) << 1)
}
