//! Extra frame-boundary data for input replay. Ordinary save slots keep
//! their existing format and do not carry presentation buffers.
use super::*;
use crate::apu::ApuFilterSnapshot;

struct Output {
    pixels: Vec<u32>,
    raw: Vec<u16>,
    has_raw_frame: bool,
    raw_frame_building: bool,
    phases: (u8, u8),
    bus_stamp: [i64; 8],
    filters: ApuFilterSnapshot,
}

impl Output {
    fn capture(bus: &Bus) -> Self {
        Self {
            pixels: bus.ppu.framebuffer.to_vec(),
            raw: bus.ppu.raw_pixels.to_vec(),
            has_raw_frame: bus.ppu.has_raw_frame,
            raw_frame_building: bus.ppu.raw_frame_building,
            phases: (bus.ppu.composite_phase, bus.ppu.prev_composite_phase),
            bus_stamp: bus.ppu.open_bus_stamp(),
            filters: bus.apu.snapshot_filter_state(),
        }
    }

    fn restore(self, bus: &mut Bus) {
        bus.ppu.framebuffer.copy_from_slice(&self.pixels);
        bus.ppu.raw_pixels.copy_from_slice(&self.raw);
        bus.ppu.has_raw_frame = self.has_raw_frame;
        bus.ppu.raw_frame_building = self.raw_frame_building;
        (bus.ppu.composite_phase, bus.ppu.prev_composite_phase) = self.phases;
        bus.ppu.set_open_bus_stamp(self.bus_stamp);
        bus.apu.restore_filter_state(self.filters);
    }
}

/// Temporary live output for a read-only seek, never retained in history.
pub struct LiveOutput(Output, Option<Output>);

impl Emulator {
    pub fn live_output(&self) -> LiveOutput {
        LiveOutput(
            Output::capture(self.bus()),
            self.vs_peer().map(|peer| Output::capture(&peer.bus)),
        )
    }

    pub fn restore_output(&mut self, output: LiveOutput) {
        self.restore_live_buffers(output);
        self.refresh_composite_frame();
    }

    fn restore_live_buffers(&mut self, output: LiveOutput) {
        let core = self.core_mut();
        output.0.restore(&mut core.bus);
        if let (Some(peer), Some(saved)) = (&mut core.vs_peer, output.1) {
            saved.restore(&mut peer.bus);
            core.refresh_vs_frame();
        }
    }

    // The state decoder writes in place, including into battery-backed memory.
    // Keep one checkpoint for the entire external load, including replay extras.
    pub(super) fn load_transaction(
        &mut self,
        load: impl FnOnce(&mut Self) -> EmuResult<()>,
    ) -> EmuResult<()> {
        if self.machine.is_none() {
            return Err(EmuError::Unsupported("No media loaded.".into()));
        }
        let mut backup = Vec::new();
        self.save_replay_into(&mut backup)?;
        let output = self.live_output();
        let composite_active = self.composite_active;
        // Optional peripheral sections may be absent from the live checkpoint.
        let input = self.bus().input.clone();
        if let Err(error) = load(self) {
            let rollback = self.load_replay_unchecked(&backup);
            self.bus_mut().input = input;
            self.restore_live_buffers(output);
            self.composite_active = composite_active;
            rollback?;
            return Err(error);
        }
        Ok(())
    }

    pub fn save_replay_into(&self, dst: &mut Vec<u8>) -> EmuResult<()> {
        self.save_state_inner(dst, StateContents::Checkpoint)?;
        let state_len = dst.len() as u32;
        let core = self.core();
        let ppu = &core.bus.ppu;
        let mut w = StateWriter::append_to(std::mem::take(dst));
        // The next recorded power cycle must use the same RAM pattern
        // and CPU/PPU alignment sequence.
        w.write_i64(self.ram_rng.state as i64);
        w.write_u32(self.alignment_counter);
        w.write_i32(core.cpu.dot_accum());
        w.write_u8(ppu.composite_phase);
        w.write_u8(ppu.prev_composite_phase);
        w.write_u8(self.buttons1);
        w.write_u8(self.buttons2);
        core.bus.input.save_replay(&mut w);
        // The reset sequence may already have painted part of the first
        // visible scanline. Later frame boundaries normally fall in vblank.
        let count = if (0..FB_HEIGHT as i32).contains(&ppu.scanline) {
            ppu.scanline as usize * FB_WIDTH + (ppu.dot as usize).min(FB_WIDTH)
        } else {
            0
        };
        w.write_u32(count as u32);
        for i in 0..count {
            w.write_u32(ppu.framebuffer[i]);
            w.write_u16(ppu.raw_pixels[i]);
        }
        let (lag_count, lagged, polled) = core.bus.input.lag_state();
        if lag_count != 0 || lagged || polled {
            w.write_bytes(LAG_TRAILER_TAG);
            w.write_i64(lag_count as i64);
            w.write_u8(u8::from(lagged) | (u8::from(polled) << 1));
        }
        w.write_u32(state_len);
        *dst = w.into_bytes();
        Ok(())
    }

    pub fn load_replay(&mut self, bytes: &[u8]) -> EmuResult<()> {
        self.load_transaction(|emu| emu.load_replay_unchecked(bytes))
    }

    fn load_replay_unchecked(&mut self, bytes: &[u8]) -> EmuResult<()> {
        let invalid = || EmuError::corrupt_state("Invalid replay checkpoint.");
        let (body, len) = bytes.split_last_chunk::<4>().ok_or_else(invalid)?;
        let (state, extra) = body
            .split_at_checked(u32::from_le_bytes(*len) as usize)
            .ok_or_else(invalid)?;
        self.load_state_unchecked(state)?;
        let mut r = StateReader::new(extra);
        self.ram_rng.state = r.read_i64()? as u64;
        self.alignment_counter = r.read_u32()?;
        let dot = r.read_i32()?;
        let phase = r.read_u8()?;
        let prev = r.read_u8()?;
        if !(0..5).contains(&dot) || phase >= 12 || prev >= 12 {
            return Err(invalid());
        }
        self.buttons1 = r.read_u8()?;
        self.buttons2 = r.read_u8()?;
        let core = self.core_mut();
        core.cpu.set_dot_accum(dot);
        core.bus.input.load_replay(&mut r)?;
        let ppu = &mut core.bus.ppu;
        ppu.composite_phase = phase;
        ppu.prev_composite_phase = prev;
        let count = r.read_u32()? as usize;
        if count > ppu.framebuffer.len() {
            return Err(invalid());
        }
        let pixel_bytes = count.checked_mul(6).ok_or_else(invalid)?;
        let with_lag = pixel_bytes
            .checked_add(LAG_TRAILER_PAYLOAD_LEN)
            .ok_or_else(invalid)?;
        let has_lag = if r.remaining() == pixel_bytes {
            false
        } else if r.remaining() == with_lag {
            // Validate the trailing lag section before mutating presentation buffers.
            let tail = &extra[extra.len() - LAG_TRAILER_PAYLOAD_LEN..];
            if &tail[..4] != LAG_TRAILER_TAG || tail[12] & !0x03 != 0 {
                return Err(invalid());
            }
            true
        } else {
            return Err(invalid());
        };
        for i in 0..count {
            ppu.framebuffer[i] = r.read_u32()?;
            ppu.raw_pixels[i] = r.read_u16()? & 511;
        }
        if count == ppu.framebuffer.len() {
            ppu.has_raw_frame = true;
            ppu.raw_frame_building = false;
        } else if count > 0 {
            ppu.raw_frame_building = true;
        }
        if has_lag {
            if !r.consume_prefix(LAG_TRAILER_TAG) {
                return Err(invalid());
            }
            let lag_count = r.read_i64()? as u64;
            let flags = r.read_u8()?;
            if flags & !0x03 != 0 {
                return Err(invalid());
            }
            core.bus
                .input
                .set_lag_state((lag_count, flags & 1 != 0, flags & 2 != 0));
        }
        Ok(())
    }
}
