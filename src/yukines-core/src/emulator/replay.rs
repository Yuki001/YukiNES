//! Extra frame-boundary data for input replay. Ordinary save slots keep
//! their existing format and do not carry presentation buffers.
use super::*;
use crate::apu::ApuFilterSnapshot;

struct Output {
    pixels: Vec<u32>,
    raw: Vec<u16>,
    has_raw_frame: bool,
    raw_frame_building: bool,
    filters: ApuFilterSnapshot,
}

impl Output {
    fn capture(bus: &Bus) -> Self {
        Self {
            pixels: bus.ppu.framebuffer.to_vec(),
            raw: bus.ppu.raw_pixels.to_vec(),
            has_raw_frame: bus.ppu.has_raw_frame,
            raw_frame_building: bus.ppu.raw_frame_building,
            filters: bus.apu.snapshot_filter_state(),
        }
    }

    fn restore(self, bus: &mut Bus) {
        bus.ppu.framebuffer.copy_from_slice(&self.pixels);
        bus.ppu.raw_pixels.copy_from_slice(&self.raw);
        bus.ppu.has_raw_frame = self.has_raw_frame;
        bus.ppu.raw_frame_building = self.raw_frame_building;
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
        let core = self.core_mut();
        output.0.restore(&mut core.bus);
        if let (Some(peer), Some(saved)) = (&mut core.vs_peer, output.1) {
            saved.restore(&mut peer.bus);
            core.refresh_vs_frame();
        }
        self.refresh_composite_frame();
    }

    pub fn save_replay_into(&self, dst: &mut Vec<u8>) -> EmuResult<()> {
        self.save_state_into(dst)?;
        let state_len = dst.len() as u32;
        let core = self.core();
        let ppu = &core.bus.ppu;
        let mut w = StateWriter::new();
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
        w.write_u32(state_len);
        dst.extend_from_slice(w.as_bytes());
        Ok(())
    }

    pub fn load_replay(&mut self, bytes: &[u8]) -> EmuResult<()> {
        let invalid = || EmuError::corrupt_state("Invalid replay checkpoint.");
        let (body, len) = bytes.split_last_chunk::<4>().ok_or_else(invalid)?;
        let (state, extra) = body
            .split_at_checked(u32::from_le_bytes(*len) as usize)
            .ok_or_else(invalid)?;
        self.load_state(state)?;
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
        if count > ppu.framebuffer.len() || r.remaining() != count * 6 {
            return Err(invalid());
        }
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
        Ok(())
    }
}
