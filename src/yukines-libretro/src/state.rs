//! Libretro input and output state is local to the host, outside the machine snapshot.
use crate::core::LibretroCore;

const SIGNATURE: &[u8; 8] = b"YLRSTATE";
const MIXER_TAG: &[u8; 4] = b"AMIX";
pub const TRAILER_LEN: usize = 28;

impl LibretroCore {
    /// The caller supplies a writable, possibly uninitialized frontend buffer
    /// of at least `serialize_size` bytes, disjoint from the core's storage.
    pub unsafe fn write_state(&mut self, dst: *mut u8, size: usize) -> bool {
        self.sync_sram_from_frontend();
        if self
            .session
            .save_state_into(&mut self.serialize_scratch)
            .is_err()
        {
            return false;
        }
        let state = &self.serialize_scratch;
        let Some(space) = self.serialize_size.checked_sub(TRAILER_LEN) else {
            return false;
        };
        let mix = self.session.save_audio_mixer_state();
        let mix_total = if mix.is_empty() { 0 } else { 8 + mix.len() };
        let Some(used) = state.len().checked_add(mix_total) else {
            return false;
        };
        if used > space || state.len() > u32::MAX as usize || mix.len() > u32::MAX as usize {
            return false;
        }
        let (phase, prev_phase) = self.session.composite_phases();
        let mut tail = [0; TRAILER_LEN];
        tail[..4].copy_from_slice(&(state.len() as u32).to_le_bytes());
        tail[4..8].copy_from_slice(&self.frame_counter.to_le_bytes());
        tail[8] = self.fds_shortcuts;
        tail[9] = self.options.profile as u8;
        tail[10] = 1;
        // Pack (prev_phase, phase) as 1-based nibbles (1..=12) so 0x00 remains
        // distinguishable as a legacy v1 snapshot without stored subcarrier phases.
        tail[11] = (((prev_phase % 12) + 1) << 4) | ((phase % 12) + 1);
        tail[12..16].copy_from_slice(&self.filter_state[0].to_le_bytes());
        tail[16..20].copy_from_slice(&self.filter_state[1].to_le_bytes());
        tail[20..].copy_from_slice(SIGNATURE);
        unsafe {
            std::ptr::copy_nonoverlapping(state.as_ptr(), dst, state.len());
            if !mix.is_empty() {
                let mut offset = state.len();
                std::ptr::copy_nonoverlapping(MIXER_TAG.as_ptr(), dst.add(offset), 4);
                offset += 4;
                let mix_len = (mix.len() as u32).to_le_bytes();
                std::ptr::copy_nonoverlapping(mix_len.as_ptr(), dst.add(offset), 4);
                offset += 4;
                std::ptr::copy_nonoverlapping(mix.as_ptr(), dst.add(offset), mix.len());
            }
            dst.add(used).write_bytes(0, space - used);
            std::ptr::copy_nonoverlapping(tail.as_ptr(), dst.add(space), TRAILER_LEN);
            dst.add(self.serialize_size).write_bytes(0, size - self.serialize_size);
        }
        true
    }

    pub fn read_state(&mut self, src: &[u8]) -> bool {
        // Old frontends may pad snapshots with zeros. Preserve the machine's
        // own extension trailer by passing exactly its original byte count.
        let end = src.iter().rposition(|&v| v != 0).map_or(0, |i| i + 1);
        if !src[..end].ends_with(SIGNATURE) {
            if self.session.load_state(src).is_err() {
                return false;
            }
            self.frame_counter = self.session.frame_count() as u32;
            self.fds_shortcuts = 0;
            self.filter_state = [0.0; 2];
            return true;
        }
        let Some(space) = end.checked_sub(TRAILER_LEN) else {
            return false;
        };
        let tail = &src[space..end];
        let word = |i| u32::from_le_bytes(tail[i..i + 4].try_into().unwrap());
        let len = word(0) as usize;
        let filter = [f32::from_bits(word(12)), f32::from_bits(word(16))];
        let phase_byte = tail[11];
        let phases = if phase_byte == 0 {
            None
        } else {
            let phase = (phase_byte & 0x0F).wrapping_sub(1);
            let prev = (phase_byte >> 4).wrapping_sub(1);
            if phase >= 12 || prev >= 12 {
                return false;
            }
            Some((phase, prev))
        };
        if tail[10] != 1 || len > space || !filter.iter().all(|x| x.abs() <= 32768.0) {
            return false;
        }
        let rest = &src[len..space];
        let mixer_slice = if rest.starts_with(MIXER_TAG) {
            if rest.len() < 8 {
                return false;
            }
            let mix_len = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
            let Some(mix_end) = 8usize.checked_add(mix_len) else {
                return false;
            };
            if mix_end > rest.len() {
                return false;
            }
            let slice = &rest[8..mix_end];
            if !yukines_bridge::HostSession::validate_audio_mixer_state(slice) {
                return false;
            }
            Some(slice)
        } else {
            None
        };
        if self.session.load_state(&src[..len]).is_err() {
            return false;
        }
        if let Some(slice) = mixer_slice {
            let _ = self.session.load_audio_mixer_state(slice);
        }
        if let Some((phase, prev)) = phases {
            self.session.set_composite_phases(phase, prev);
        }
        self.frame_counter = word(4);
        self.fds_shortcuts = tail[8];
        self.filter_state = if usize::from(tail[9]) == self.options.profile {
            filter
        } else {
            [0.0; 2]
        };
        true
    }
}
