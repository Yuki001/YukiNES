//! Namco 163 expansion audio: up to 8 wavetable channels living in the chip's
//! 128-byte internal RAM.
//!
//! Channel polling and output latching for Namco 163 wavetable audio
//! (`Core/NES/Mappers/Audio/Namco163Audio.h`): channels are serviced from 7
//! downward, one channel every 15 CPU cycles; each channel's output is latched
//! at its own service time and held until the next update. The waveform
//! Multiplexed wavetable synthesis (8-channel time-division RAM)
//! GPL-2.0+).

use crate::audio::calibration::N163_DEFAULT_STEP;
use crate::savestate::{StateReader, StateWriter};

/// N163 audio unit, sharing the mapper's 128-byte internal RAM.
#[derive(Clone, Debug)]
pub struct N163Audio {
    /// Shared with the mapper's internal RAM (same bytes, same layout).
    pub iram: Vec<u8>,
    update_counter: i32, // 0-14: one channel serviced every 15 CPU cycles
    current_channel: i32,
    outputs: [i32; 8],
    sound_disabled: bool, // $E000 bit 6
}

impl N163Audio {
    /// Creates a unit over the given internal RAM image (128 bytes).
    pub fn new(iram: Vec<u8>) -> N163Audio {
        N163Audio {
            iram,
            update_counter: 0,
            current_channel: 7,
            outputs: [0; 8],
            sound_disabled: false,
        }
    }

    /// `$E000` bit 6: global sound disable (freezes all channel updates).
    pub fn set_sound_disabled(&mut self, disabled: bool) {
        self.sound_disabled = disabled;
    }

    /// Clocks once per CPU cycle.
    pub fn clock(&mut self) {
        if self.sound_disabled {
            return;
        }

        // The first channel update happens after 15 cycles have accumulated,
        // not on the first cycle.
        self.update_counter += 1;
        if self.update_counter < 15 {
            return;
        }
        self.update_counter = 0;

        let channel = self.current_channel as usize;
        self.outputs[channel] = self.wave_tick(channel * 8 + 0x40);

        // Hardware polls from channel 7 toward lower numbers, then wraps to 7.
        let channel_start = ((!self.iram[0x7F] >> 4) & 0x07) as i32;
        self.current_channel -= 1;
        if self.current_channel < channel_start {
            self.current_channel = 7;
        }
    }

    fn wave_tick(&mut self, ch_offset: usize) -> i32 {
        let phase = (i32::from(self.iram[ch_offset + 5]) << 16)
            | (i32::from(self.iram[ch_offset + 3]) << 8)
            | i32::from(self.iram[ch_offset + 1]);
        let freq = (i32::from(self.iram[ch_offset + 4] & 0x03) << 16)
            | (i32::from(self.iram[ch_offset + 2]) << 8)
            | i32::from(self.iram[ch_offset]);
        let length = 256 - i32::from(self.iram[ch_offset + 4] & 0xFC);
        let offset = i32::from(self.iram[ch_offset + 6]);
        let volume = i32::from(self.iram[ch_offset + 7] & 0x0F);

        let phase = (phase + freq).rem_euclid(length << 16);

        let sample = ((phase >> 16) + offset) & 0xFF;
        let output = (self.iram[(sample >> 1) as usize] >> ((sample & 1) << 2)) & 0x0F;

        self.iram[ch_offset + 5] = (phase >> 16) as u8;
        self.iram[ch_offset + 3] = (phase >> 8) as u8;
        self.iram[ch_offset + 1] = phase as u8;

        (i32::from(output) - 8) * volume
    }

    /// Active-channel average in the N163 DAC's raw signed units. Real
    /// hardware serially multiplexes channels rather than summing them.
    pub fn raw_output(&self) -> f32 {
        let channel_start = ((!self.iram[0x7F] >> 4) & 0x07) as usize;
        let channel_count = (8 - channel_start) as f32;
        let mut sum = 0;
        for i in channel_start..8 {
            sum += self.outputs[i];
        }
        -(sum as f32) / channel_count // hardware polarity is inverted
    }

    /// The serial DAC holds the last serviced channel until the next slot.
    /// The polling cursor points to the next channel, wrapping at the lowest.
    pub fn mix_output(&self, multiplex: bool) -> f32 {
        if !multiplex {
            return self.raw_output();
        }
        let last = if self.current_channel == 7 {
            ((!self.iram[0x7F] >> 4) & 7) as usize
        } else {
            self.current_channel as usize + 1
        };
        -self.outputs[last] as f32
    }

    /// Default board-level mix (about 6x one APU pulse).
    pub fn output(&self) -> f32 {
        self.raw_output() * N163_DEFAULT_STEP
    }

    /// Serializes the chip in canonical save-state order.
    pub fn save_state(&self, w: &mut StateWriter) {
        w.write_i32(self.update_counter);
        w.write_i32(self.current_channel);
        for o in self.outputs {
            w.write_i32(o);
        }
        w.write_bool(self.sound_disabled);
    }

    /// Restores the state written by [`N163Audio::save_state`].
    pub fn load_state(&mut self, r: &mut StateReader<'_>) -> crate::error::EmuResult<()> {
        self.update_counter = r.read_i32()?;
        self.current_channel = r.read_i32()?;
        for i in 0..8 {
            self.outputs[i] = r.read_i32()?;
        }
        self.sound_disabled = r.read_bool()?;
        Ok(())
    }
}
