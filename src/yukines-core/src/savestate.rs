//! Little-endian binary save-state codec (`YUKISTAT` v5..v14).
//!
//! Wire format rules:
//! * `bool` is one byte, written as 0/1 and read as "non-zero is true";
//! * integer and floating-point fields are little-endian;
//! * length-prefixed byte slices write a little-endian `i32` length prefix,
//!   while raw byte arrays are written with no length prefix.
//!
//! The integer-width discipline must remain stable across versions for
//! backward-compatible v5-v14 binary save-state serialization.

use crate::error::{EmuError, EmuResult};
use crate::rom::ConsoleKind;
use crate::vt::VtRegFile;

/// Save-state container magic.
pub const STATE_MAGIC: &[u8; 8] = b"YUKISTAT";
/// Oldest supported save-state version.
pub const MIN_STATE_VERSION: i32 = 5;
/// Current save-state version for non-VT consoles.
pub const CURRENT_STATE_VERSION: i32 = 13;
/// Save-state version for VT consoles, with a suffix after the v13 payload.
pub const VT_STATE_VERSION: i32 = 14;
/// M1 hardware payload marker between the legacy body and the fixed VT footer.
pub(crate) const VT_M1_MAGIC: &[u8; 4] = b"VTM1";
pub(crate) const VT_M2_MAGIC: &[u8; 4] = b"VTM2";
pub(crate) const VT_M3_MAGIC: &[u8; 4] = b"VTM3";
pub(crate) const VT_M4_MAGIC: &[u8; 4] = b"VTM4";
const VT_M1_FOOTER: &[u8; 4] = b"VT14";

pub(crate) struct VtState<'a> {
    pub high_ram: &'a [u8],
    pub regs: Option<Box<VtRegFile>>,
}

impl<'a> VtState<'a> {
    // Console code, upper 2 KiB of RAM, register-presence byte, then the two
    // 256-byte register banks and the little-endian relative 8 KiB base.
    const RAM_LEN: usize = 0x800;
    const REGS_LEN: usize = 2 * 256 + 2;

    pub fn write(w: &mut StateWriter, kind: ConsoleKind, high_ram: &[u8], regs: Option<&VtRegFile>) {
        w.write_u8(kind as u8);
        w.write_bytes(high_ram);
        w.write_bool(regs.is_some());
        if let Some(regs) = regs {
            w.write_bytes(&regs.reg2000);
            w.write_bytes(&regs.reg4100);
            w.write_u16(regs.relative8k);
        }
        w.write_bytes(VT_M1_FOOTER);
    }

    /// Validates the VT suffix before any machine state is restored.
    pub fn split_from(data: &'a [u8], kind: ConsoleKind) -> EmuResult<(&'a [u8], Self)> {
        // Libretro passes the whole zero-padded buffer back to the core.
        // Keep the original untagged M0 layout readable at its exact length.
        let last_nonzero = data.iter().rposition(|&byte| byte != 0);
        let data = last_nonzero
            .and_then(|index| data[..=index].strip_suffix(VT_M1_FOOTER))
            .unwrap_or(data);
        let has_regs = kind.is_onebus_vt();
        let len = 1 + Self::RAM_LEN + 1 + if has_regs { Self::REGS_LEN } else { 0 };
        let offset = data
            .len()
            .checked_sub(len)
            .ok_or_else(|| EmuError::corrupt_state("Truncated v14 VT save-state suffix."))?;
        let (legacy, suffix) = data.split_at(offset);
        let mut r = StateReader::new(suffix);
        if r.read_u8()? != kind as u8 {
            return Err(EmuError::corrupt_state(format!(
                "The v14 save state does not match the loaded {kind:?} console."
            )));
        }
        let high_ram = r.read_bytes(Self::RAM_LEN)?;
        if r.read_u8()? != u8::from(has_regs) {
            return Err(EmuError::corrupt_state(
                "Invalid v14 VT register presence flag.",
            ));
        }
        let regs = if has_regs {
            let mut regs = Box::new(VtRegFile::for_console(kind));
            r.read_into(&mut regs.reg2000)?;
            r.read_into(&mut regs.reg4100)?;
            regs.update_relative8k();
            if r.read_u16()? != regs.relative8k {
                return Err(EmuError::corrupt_state(
                    "Invalid v14 VT relative 8 KiB base.",
                ));
            }
            Some(regs)
        } else {
            None
        };
        Ok((legacy, Self { high_ram, regs }))
    }
}

/// Append-only little-endian state encoder.
#[derive(Debug, Default)]
pub struct StateWriter {
    buf: Vec<u8>,
}

impl StateWriter {
    /// Creates an empty writer.
    pub fn new() -> Self {
        StateWriter { buf: Vec::new() }
    }

    /// Creates a writer with pre-reserved capacity.
    pub fn with_capacity(capacity: usize) -> Self {
        StateWriter {
            buf: Vec::with_capacity(capacity),
        }
    }

    /// Reuses an existing buffer, clearing any prior contents while keeping its allocation.
    pub fn from_vec(mut buf: Vec<u8>) -> Self {
        buf.clear();
        StateWriter { buf }
    }

    /// Continue writing a checkpoint after its machine-state section.
    pub(crate) fn append_to(buf: Vec<u8>) -> Self {
        StateWriter { buf }
    }

    /// Reserve space for a large streamed block. Leave some headroom for
    /// the usual controller and replay fields so they don't double the
    /// entire buffer on the next small write. Reused buffers need only fit
    /// the block itself. Larger trailers still grow normally.
    pub(crate) fn reserve_block(&mut self, additional: usize) {
        if self.buf.capacity() - self.buf.len() < additional {
            self.buf.reserve_exact(additional.saturating_add(128));
        }
    }

    /// Consumes the writer and returns the encoded bytes.
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    /// Borrows the encoded bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }

    /// Number of bytes written so far.
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    /// True when nothing has been written.
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Raw access to the underlying buffer (used by length-prefixed sections).
    pub fn as_mut_vec(&mut self) -> &mut Vec<u8> {
        &mut self.buf
    }

    pub fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn write_i8(&mut self, v: i8) {
        self.buf.push(v as u8);
    }

    pub fn write_bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }

    pub fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_f32(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_f64(&mut self, v: f64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// Writes bytes with no length prefix`).
    pub fn write_bytes(&mut self, v: &[u8]) {
        self.buf.extend_from_slice(v);
    }

    /// Writes bytes prefixed with a little-endian `i32` length`).
    pub fn write_sized_bytes(&mut self, v: &[u8]) {
        self.write_i32(v.len() as i32);
        self.write_bytes(v);
    }
}

/// Bounds-checked little-endian state decoder.
#[derive(Debug)]
pub struct StateReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> StateReader<'a> {
    /// Creates a reader over the given slice.
    pub fn new(data: &'a [u8]) -> Self {
        StateReader { data, pos: 0 }
    }

    /// Current read offset.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Bytes left after the current offset.
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// True when the reader is exhausted.
    pub fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    pub(crate) fn consume_prefix(&mut self, prefix: &[u8]) -> bool {
        if self.data[self.pos..].starts_with(prefix) {
            self.pos += prefix.len();
            true
        } else {
            false
        }
    }

    fn ensure(&self, n: usize) -> EmuResult<()> {
        if self.remaining() < n {
            return Err(EmuError::corrupt_state(format!(
                "unexpected end of state at offset {} (need {} more bytes, have {})",
                self.pos,
                n,
                self.remaining()
            )));
        }
        Ok(())
    }

    /// Skips `n` bytes.
    pub fn skip(&mut self, n: usize) -> EmuResult<()> {
        self.ensure(n)?;
        self.pos += n;
        Ok(())
    }

    /// Reads `n` raw bytes as a sub-slice.
    pub fn read_bytes(&mut self, n: usize) -> EmuResult<&'a [u8]> {
        self.ensure(n)?;
        let out = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    /// Copies `n` raw bytes into `dst`.
    pub fn read_into(&mut self, dst: &mut [u8]) -> EmuResult<()> {
        let src = self.read_bytes(dst.len())?;
        dst.copy_from_slice(src);
        Ok(())
    }

    /// Reads a little-endian `i32` length prefix followed by that many bytes.
    pub fn read_sized_bytes(&mut self) -> EmuResult<&'a [u8]> {
        let len = self.read_i32()?;
        if len < 0 {
            return Err(EmuError::corrupt_state(format!(
                "negative byte-array length {len} at offset {}",
                self.pos - 4
            )));
        }
        self.read_bytes(len as usize)
    }

    pub fn read_u8(&mut self) -> EmuResult<u8> {
        self.ensure(1)?;
        let v = self.data[self.pos];
        self.pos += 1;
        Ok(v)
    }

    pub fn read_i8(&mut self) -> EmuResult<i8> {
        Ok(self.read_u8()? as i8)
    }

    pub fn read_bool(&mut self) -> EmuResult<bool> {
        Ok(self.read_u8()? != 0)
    }

    pub fn read_u16(&mut self) -> EmuResult<u16> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn read_i16(&mut self) -> EmuResult<i16> {
        Ok(self.read_u16()? as i16)
    }

    pub fn read_u32(&mut self) -> EmuResult<u32> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_i32(&mut self) -> EmuResult<i32> {
        Ok(self.read_u32()? as i32)
    }

    pub fn read_i64(&mut self) -> EmuResult<i64> {
        let b = self.read_bytes(8)?;
        Ok(i64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    pub fn read_f32(&mut self) -> EmuResult<f32> {
        Ok(f32::from_bits(self.read_u32()?))
    }

    pub fn read_f64(&mut self) -> EmuResult<f64> {
        Ok(f64::from_bits(self.read_i64()? as u64))
    }
}
