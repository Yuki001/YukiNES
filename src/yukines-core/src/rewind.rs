//! Compact, lossless rewind ring buffer backed by XOR + Zero-RLE deltas.
//!
//! Only the most recent snapshot is retained in full (`latest`). Every earlier
//! snapshot is stored as a transition from its successor (`prev ^ curr`), so:
//! * evicting the oldest snapshot (`pop_front`) is `O(1)` with no keyframe rebuild;
//! * stepping backwards (`pop_before`) decodes a single delta in `O(1)`;
//! * two full-state buffers (`latest` and `scratch`) ping-pong with zero
//!   steady-state full-snapshot allocations;
//! * if a delta would not save space, the entry
//!   falls back to storing the exact-sized uncompressed snapshot (`Full`).

use std::collections::VecDeque;

const SHORT_ZERO_MAX: usize = 127;
const LONG_ZERO_TAG: u8 = 0x7F;
const LONG_ZERO_BASE: usize = 128;
const LONG_ZERO_MAX: usize = LONG_ZERO_BASE + (u16::MAX as usize);
const LITERAL_TAG_BIT: u8 = 0x80;
const LITERAL_MAX: usize = 128;

#[derive(Debug)]
enum DeltaPayload {
    /// XOR the shared range, then restore any extra bytes of the older state.
    XorRle { bytes: Box<[u8]>, prev_len: usize },
    /// Exact-sized fallback when XOR-RLE did not shrink the state.
    Full(Box<[u8]>),
}

impl DeltaPayload {
    fn byte_len(&self) -> usize {
        match self {
            Self::XorRle { bytes, .. } | Self::Full(bytes) => bytes.len(),
        }
    }

    fn apply_in_place(&self, buf: &mut Vec<u8>) -> bool {
        match self {
            Self::XorRle { bytes, prev_len } => {
                let extra = prev_len.saturating_sub(buf.len());
                let Some(split) = bytes.len().checked_sub(extra) else {
                    return false;
                };
                let (delta, tail) = bytes.split_at(split);
                buf.truncate(*prev_len);
                if !apply_xor_rle(buf, delta) {
                    return false;
                }
                // A sealed checkpoint has no spare capacity. Restoring a
                // short trailer must not double the entire decoded image.
                if buf.capacity() < *prev_len {
                    buf.reserve_exact(extra + 64);
                }
                buf.extend_from_slice(tail);
                true
            }
            Self::Full(bytes) => {
                buf.clear();
                buf.extend_from_slice(bytes);
                true
            }
        }
    }
}

#[derive(Debug)]
struct RewindDelta {
    frame: i64,
    payload: DeltaPayload,
}

/// Lossless delta-compressed rewind ring buffer.
#[derive(Debug, Default)]
pub struct RewindBuffer {
    latest: Option<(i64, Vec<u8>)>,
    deltas: VecDeque<RewindDelta>,
    payload_bytes: usize,
    scratch: Vec<u8>,
    delta_scratch: Vec<u8>,
}

impl RewindBuffer {
    /// Creates an empty rewind buffer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of buffered snapshots.
    pub fn len(&self) -> usize {
        match self.latest {
            Some(_) => self.deltas.len() + 1,
            None => 0,
        }
    }

    /// True when no snapshots are buffered.
    pub fn is_empty(&self) -> bool {
        self.latest.is_none()
    }

    /// Drops all buffered snapshots and releases scratch allocations.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Heap space for the current full checkpoint and reusable encoder buffers.
    pub fn working_bytes(&self) -> usize {
        self.latest.as_ref().map_or(0, |(_, buf)| buf.capacity())
            + self.scratch.capacity()
            + self.delta_scratch.capacity()
    }

    /// Approximate heap bytes currently allocated by this buffer.
    pub fn memory_bytes(&self) -> usize {
        self.working_bytes()
            + self.payload_bytes
            + self.deltas.capacity() * std::mem::size_of::<RewindDelta>()
    }

    /// Takes the reusable serialization buffer (emptied, keeping its capacity).
    pub fn take_scratch(&mut self) -> Vec<u8> {
        let mut buf = std::mem::take(&mut self.scratch);
        buf.clear();
        if let Some((_, latest)) = &self.latest {
            // Size the second serialization buffer from the first checkpoint.
            // Allow a small optional trailer without doubling a large buffer.
            if buf.capacity() < latest.len() {
                buf.reserve_exact(latest.len() + 64);
            }
        }
        buf
    }

    /// Returns a buffer back into the reusable scratch slot.
    pub fn recycle_scratch(&mut self, mut buf: Vec<u8>) {
        buf.clear();
        if buf.capacity() >= self.scratch.capacity() {
            self.scratch = buf;
        }
    }

    /// Pushes a new snapshot and enforces `capacity`.
    pub fn push(&mut self, frame: i64, state: Vec<u8>, capacity: usize) {
        if capacity == 0 {
            self.clear();
            return;
        }

        let Some((prev_frame, prev_state)) = self.latest.replace((frame, state)) else {
            self.shrink_deltas_for(capacity);
            return;
        };

        if capacity == 1 {
            self.shrink_deltas_for(capacity);
            self.recycle_scratch(prev_state);
            return;
        }

        let curr_state = &self.latest.as_ref().expect("latest set").1;
        // Optional trailers can come and go between checkpoints. A length
        // change should not force a full copy of unchanged cartridge RAM.
        let shared = prev_state.len().min(curr_state.len());
        encode_xor_rle(
            &prev_state[..shared],
            &curr_state[..shared],
            &mut self.delta_scratch,
        );
        let payload = if self.delta_scratch.len() < shared {
            self.delta_scratch.extend_from_slice(&prev_state[shared..]);
            DeltaPayload::XorRle {
                bytes: self.delta_scratch.as_slice().into(),
                prev_len: prev_state.len(),
            }
        } else {
            DeltaPayload::Full(prev_state.as_slice().into())
        };

        self.payload_bytes += payload.byte_len();
        self.deltas.push_back(RewindDelta {
            frame: prev_frame,
            payload,
        });
        self.recycle_scratch(prev_state);
        self.shrink_deltas_for(capacity);
    }

    fn shrink_deltas_for(&mut self, capacity: usize) {
        let max_deltas = capacity.saturating_sub(1);
        if max_deltas == 0 {
            self.deltas = VecDeque::new();
            self.payload_bytes = 0;
        } else {
            while self.deltas.len() > max_deltas {
                self.payload_bytes -= self.deltas.pop_front().unwrap().payload.byte_len();
            }
            if self.deltas.capacity() > max_deltas.saturating_mul(2).max(16) {
                self.deltas.shrink_to(max_deltas);
            }
        }
    }

    fn pop_delta(&mut self) -> Option<RewindDelta> {
        let delta = self.deltas.pop_back()?;
        self.payload_bytes -= delta.payload.byte_len();
        Some(delta)
    }

    /// Discards snapshots at or after `now_frame` and pops the most recent
    /// remaining snapshot, returning its full bytes.
    ///
    /// Callers should return the buffer via [`RewindBuffer::recycle_scratch`]
    /// after restoring it so steady-state rewinding performs no allocations.
    pub fn pop_before(&mut self, now_frame: i64) -> Option<Vec<u8>> {
        while self
            .latest
            .as_ref()
            .is_some_and(|(frame, _)| *frame >= now_frame)
        {
            self.discard_latest();
        }

        let (_, target_state) = self.latest.take()?;
        if let Some(prev_delta) = self.pop_delta() {
            let mut prev_buf = self.take_scratch();
            prev_buf.clear();
            prev_buf.extend_from_slice(&target_state);
            if prev_delta.payload.apply_in_place(&mut prev_buf) {
                self.latest = Some((prev_delta.frame, prev_buf));
            } else {
                // Defensive fallback: never leave a half-decoded chain.
                self.deltas.clear();
                self.payload_bytes = 0;
                self.recycle_scratch(prev_buf);
            }
        }
        Some(target_state)
    }

    /// Reconstructs the last checkpoint strictly before a frame without
    /// consuming history. A rendered preview must simulate at least one frame.
    pub fn snapshot_before(&self, end: i64) -> Option<(i64, Vec<u8>)> {
        let (mut at, mut bytes) = self.latest.clone()?;
        for delta in self.deltas.iter().rev() {
            if at < end {
                break;
            }
            if !delta.payload.apply_in_place(&mut bytes) {
                return None;
            }
            at = delta.frame;
        }
        (at < end).then_some((at, bytes))
    }

    /// Removes only checkpoints on the abandoned branch.
    pub fn truncate_after(&mut self, end: i64) {
        while self.latest.as_ref().is_some_and(|(at, _)| *at > end) {
            self.discard_latest();
        }
    }

    /// Release working storage without discarding checkpoints. Subsequent
    /// pushes can allocate new scratch buffers if the segment is still active.
    pub fn seal(&mut self) {
        self.scratch = Vec::new();
        self.delta_scratch = Vec::new();
        if let Some((_, bytes)) = &mut self.latest {
            bytes.shrink_to_fit();
        }
    }

    fn discard_latest(&mut self) {
        let Some((_, mut state)) = self.latest.take() else {
            return;
        };
        if let Some(prev_delta) = self.pop_delta() {
            if prev_delta.payload.apply_in_place(&mut state) {
                self.latest = Some((prev_delta.frame, state));
            } else {
                self.deltas.clear();
                self.payload_bytes = 0;
                self.recycle_scratch(state);
            }
        } else {
            self.recycle_scratch(state);
        }
    }
}

/// Encodes `prev ^ curr` using a compact Zero-RLE packet format:
/// * `0x00..=0x7E`: skip `(tag + 1)` unchanged bytes (1..=127);
/// * `0x7F` + `u16` LE `extra`: skip `(128 + extra)` unchanged bytes (128..=65663);
/// * `0x80..=0xFF`: followed by `((tag & 0x7F) + 1)` literal XOR bytes (1..=128).
///
/// Trailing unchanged bytes are omitted completely.
/// Returns `false` (leaving `out` empty) if `prev.len() != curr.len()`.
pub fn encode_xor_rle(prev: &[u8], curr: &[u8], out: &mut Vec<u8>) -> bool {
    out.clear();
    if prev.len() != curr.len() {
        return false;
    }
    let n = prev.len();
    let mut i = 0usize;

    while i < n {
        let zero_start = i;
        // Compare long unchanged RAM runs in blocks before locating the
        // first changed byte. Short fields still use the word/byte loops.
        while i + 32 <= n && prev[i..i + 32] == curr[i..i + 32] {
            i += 32;
        }
        while i + 8 <= n && prev[i..i + 8] == curr[i..i + 8] {
            i += 8;
        }
        while i < n && prev[i] == curr[i] {
            i += 1;
        }
        if i == n {
            // Trailing zero bytes do not alter the target on XOR decode.
            break;
        }

        let mut zeros = i - zero_start;
        while zeros > 0 {
            if zeros <= SHORT_ZERO_MAX {
                out.push((zeros - 1) as u8);
                zeros = 0;
            } else {
                let chunk = zeros.min(LONG_ZERO_MAX);
                let extra = (chunk - LONG_ZERO_BASE) as u16;
                out.push(LONG_ZERO_TAG);
                out.extend_from_slice(&extra.to_le_bytes());
                zeros -= chunk;
            }
        }

        let lit_start = i;
        while i < n && i - lit_start < LITERAL_MAX {
            if prev[i] == curr[i] && (i + 1 == n || prev[i + 1] == curr[i + 1]) {
                break;
            }
            i += 1;
        }
        let lit_len = i - lit_start;
        debug_assert!((1..=LITERAL_MAX).contains(&lit_len));
        out.push(LITERAL_TAG_BIT | ((lit_len - 1) as u8));
        for j in lit_start..i {
            out.push(prev[j] ^ curr[j]);
        }
    }
    true
}

/// Applies an [`encode_xor_rle`] delta in place. Returns `false` if the stream
/// is malformed or exceeds `buf.len()`.
pub fn apply_xor_rle(buf: &mut [u8], delta: &[u8]) -> bool {
    let mut pos = 0usize;
    let mut di = 0usize;

    while di < delta.len() {
        let tag = delta[di];
        di += 1;

        if tag < LONG_ZERO_TAG {
            let skip = usize::from(tag) + 1;
            match pos.checked_add(skip) {
                Some(next) if next <= buf.len() => pos = next,
                _ => return false,
            }
        } else if tag == LONG_ZERO_TAG {
            let Some(extra_bytes) = delta.get(di..di + 2) else {
                return false;
            };
            di += 2;
            let extra = u16::from_le_bytes([extra_bytes[0], extra_bytes[1]]);
            let skip = LONG_ZERO_BASE + usize::from(extra);
            match pos.checked_add(skip) {
                Some(next) if next <= buf.len() => pos = next,
                _ => return false,
            }
        } else {
            let len = usize::from(tag & 0x7F) + 1;
            let Some(xor_slice) = delta.get(di..di + len) else {
                return false;
            };
            let Some(dst_slice) = buf.get_mut(pos..pos + len) else {
                return false;
            };
            for (dst, &xor_byte) in dst_slice.iter_mut().zip(xor_slice) {
                *dst ^= xor_byte;
            }
            pos += len;
            di += len;
        }
    }

    true
}
