//! RFC 3284 windows, the four-byte window checksum extension, and DJW/LZMA sections.
use crate::error::{EmuError, EmuResult};

mod secondary;
use secondary::Secondary;

const MAGIC: &[u8] = &[0xd6, 0xc3, 0xc4, 0];
/// Maximum decoded target size, and ceiling for any single decompressed delta section.
const LIMIT: usize = 256 * 1024 * 1024;
const TABLE_LEN: usize = 6 * 256;
const ADD: u8 = 1;
const RUN: u8 = 2;
const COPY: u8 = 3;

fn invalid() -> EmuError {
    EmuError::invalid_patch("Malformed or truncated VCDIFF patch.")
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> EmuResult<&'a [u8]> {
        let (bytes, rest) = self.0.split_at_checked(len).ok_or_else(invalid)?;
        self.0 = rest;
        Ok(bytes)
    }

    fn byte(&mut self) -> EmuResult<u8> {
        Ok(self.take(1)?[0])
    }

    fn int(&mut self) -> EmuResult<usize> {
        let mut value = 0usize;
        loop {
            let byte = self.byte()?;
            if value == 0 && byte == 0x80 {
                return Err(invalid());
            }
            value = value
                .checked_mul(128)
                .and_then(|v| v.checked_add(usize::from(byte & 127)))
                .ok_or_else(invalid)?;
            if byte < 128 {
                return Ok(value);
            }
        }
    }

    fn block(&mut self) -> EmuResult<Reader<'a>> {
        let len = self.int()?;
        Ok(Reader(self.take(len)?))
    }

    fn finish(self) -> EmuResult<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(invalid())
        }
    }
}

// Six parallel byte arrays are also the dictionary for custom table deltas.
struct Table {
    bytes: [u8; TABLE_LEN],
    near: usize,
    same: usize,
}

impl Default for Table {
    fn default() -> Self {
        let mut bytes = [0; TABLE_LEN];
        let mut index = 0;
        let mut push = |first: [u8; 3], second: [u8; 3]| {
            for (i, (a, b)) in first.into_iter().zip(second).enumerate() {
                bytes[i * 512 + index] = a;
                bytes[i * 512 + 256 + index] = b;
            }
            index += 1;
        };
        push([RUN, 0, 0], [0; 3]);
        for size in 0..=17 {
            push([ADD, size, 0], [0; 3]);
        }
        for mode in 0..=8 {
            for size in std::iter::once(0).chain(4..=18) {
                push([COPY, size, mode], [0; 3]);
            }
        }
        for mode in 0..=8 {
            for add in 1..=4 {
                for size in 4..=if mode < 6 { 6 } else { 4 } {
                    push([ADD, add, 0], [COPY, size, mode]);
                }
            }
        }
        for mode in 0..=8 {
            push([COPY, 4, mode], [ADD, 1, 0]);
        }
        Self {
            bytes,
            near: 4,
            same: 3,
        }
    }
}

impl Table {
    fn custom(&self, mut encoded: Reader<'_>, outer_secondary: Option<u8>) -> EmuResult<Self> {
        let near = usize::from(encoded.byte()?);
        let same = usize::from(encoded.byte()?);
        if near + same > 254 {
            return Err(invalid());
        }
        // Accept a framed delta or the window alone (inheriting the outer compressor).
        // Nested custom tables are forbidden.
        let secondary = if encoded.0.starts_with(MAGIC) {
            header(&mut encoded, None)?
        } else {
            outer_secondary
        };
        let bytes: [u8; TABLE_LEN] = self
            .windows(&self.bytes, encoded, secondary, TABLE_LEN)?
            .try_into()
            .map_err(|_| invalid())?;
        for i in 0..512 {
            let mode = usize::from(bytes[1024 + i]);
            match bytes[i] {
                0 if bytes[512 + i] == 0 && mode == 0 => (),
                ADD | RUN if mode == 0 => (),
                COPY if mode < 2 + near + same => (),
                _ => return Err(invalid()),
            }
        }
        Ok(Self { bytes, near, same })
    }

    fn windows(
        &self,
        rom: &[u8],
        mut input: Reader<'_>,
        secondary: Option<u8>,
        limit: usize,
    ) -> EmuResult<Vec<u8>> {
        let mut out = Vec::new();
        let mut streams = Secondary::new(secondary);
        if input.0.is_empty() {
            return Err(invalid());
        }
        while !input.0.is_empty() {
            let flags = input.byte()?;
            if flags & !7 != 0 || flags & 3 == 3 {
                return Err(invalid());
            }
            let start = out.len();
            let from_target = flags & 2 != 0;
            let (length, offset) = if flags & 3 != 0 {
                (input.int()?, input.int()?)
            } else {
                (0, 0)
            };
            let available = if from_target { start } else { rom.len() };
            if offset > available || length > available - offset {
                return Err(invalid());
            }
            let mut delta = input.block()?;
            let size = delta.int()?;
            if size > limit - start {
                return Err(EmuError::invalid_patch("VCDIFF output exceeds size limit."));
            }
            let compression = delta.byte()?;
            if compression & !7 != 0 {
                return Err(invalid());
            }
            if compression != 0 && secondary.is_none() {
                return Err(invalid());
            }
            let (data_len, inst_len, addr_len) = (delta.int()?, delta.int()?, delta.int()?);
            let checksum = if flags & 4 != 0 {
                Some(delta.take(4)?)
            } else {
                None
            };
            let raw_data = delta.take(data_len)?;
            let raw_inst = delta.take(inst_len)?;
            let raw_addr = delta.take(addr_len)?;
            delta.finish()?;
            // Each section opts in independently; LZMA streams persist across windows.
            // Cap instruction/address sections by the global LIMIT rather than `limit` so
            // small-target deltas (such as 1,536-byte custom tables) keep full headroom.
            let data_buf = streams.decode(0, compression & 1 != 0, raw_data, size)?;
            let inst_cap = size.saturating_mul(10).saturating_add(4096).min(LIMIT);
            let inst_buf = streams.decode(1, compression & 2 != 0, raw_inst, inst_cap)?;
            let addr_cap = size.saturating_mul(10).min(LIMIT);
            let addr_buf = streams.decode(2, compression & 4 != 0, raw_addr, addr_cap)?;
            let mut data = Reader(&data_buf);
            let mut inst = Reader(&inst_buf);
            let mut addr = Reader(&addr_buf);
            let mut cache = Cache::new(self);
            let end = start + size;
            while !inst.0.is_empty() {
                let code = usize::from(inst.byte()?);
                for i in [code, code + 256] {
                    let kind = self.bytes[i];
                    if kind == 0 {
                        continue;
                    }
                    let fixed = self.bytes[512 + i];
                    let count = if fixed == 0 {
                        inst.int()?
                    } else {
                        usize::from(fixed)
                    };
                    if count == 0 || count > end - out.len() {
                        return Err(invalid());
                    }
                    out.try_reserve(count).map_err(|_| invalid())?;
                    match kind {
                        ADD => out.extend_from_slice(data.take(count)?),
                        RUN => out.resize(out.len() + count, data.byte()?),
                        COPY => {
                            let here = length.checked_add(out.len() - start).ok_or_else(invalid)?;
                            let mode = usize::from(self.bytes[1024 + i]);
                            let pos = cache.address(mode, here, &mut addr)?;
                            if pos < length {
                                if count > length - pos {
                                    return Err(invalid());
                                }
                                let begin = offset + pos;
                                if from_target {
                                    out.extend_from_within(begin..begin + count);
                                } else {
                                    out.extend_from_slice(&rom[begin..begin + count]);
                                }
                            } else {
                                // The copied run can read bytes it has just produced.
                                let begin = start + (pos - length);
                                for j in 0..count {
                                    out.push(out[begin + j]);
                                }
                            }
                        }
                        _ => return Err(invalid()),
                    }
                }
            }
            data.finish()?;
            addr.finish()?;
            if out.len() != end {
                return Err(invalid());
            }
            if checksum.is_some_and(|expected| expected != adler32(&out[start..]).to_be_bytes()) {
                return Err(EmuError::invalid_patch("VCDIFF Adler-32 mismatch."));
            }
        }
        Ok(out)
    }
}

struct Cache {
    near: Vec<usize>,
    next: usize,
    same: Vec<usize>,
}

impl Cache {
    fn new(table: &Table) -> Self {
        Self {
            near: vec![0; table.near],
            next: 0,
            same: vec![0; table.same * 256],
        }
    }

    fn address(&mut self, mode: usize, here: usize, input: &mut Reader<'_>) -> EmuResult<usize> {
        let pos = match mode {
            0 => input.int()?,
            1 => here.checked_sub(input.int()?).ok_or_else(invalid)?,
            m if m < 2 + self.near.len() => self.near[m - 2]
                .checked_add(input.int()?)
                .ok_or_else(invalid)?,
            m => self.same[(m - 2 - self.near.len()) * 256 + usize::from(input.byte()?)],
        };
        if pos >= here {
            return Err(invalid());
        }
        if !self.near.is_empty() {
            self.near[self.next] = pos;
            self.next = (self.next + 1) % self.near.len();
        }
        let len = self.same.len();
        if len != 0 {
            self.same[pos % len] = pos;
        }
        Ok(pos)
    }
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn header(input: &mut Reader<'_>, table: Option<&mut Table>) -> EmuResult<Option<u8>> {
    if input.take(4)? != MAGIC {
        return Err(invalid());
    }
    let flags = input.byte()?;
    if flags & !7 != 0 {
        return Err(invalid());
    }
    let secondary = if flags & 1 != 0 {
        Some(input.byte()?)
    } else {
        None
    };
    if flags & 2 != 0 {
        let table = table.ok_or_else(invalid)?;
        *table = table.custom(input.block()?, secondary)?;
    }
    if flags & 4 != 0 {
        input.block()?;
    }
    Ok(secondary)
}

/// Decode a VCDIFF stream (including DJW/LZMA secondary compression) with a bounded target size.
pub fn apply_vcdiff(rom: &[u8], patch: &[u8]) -> EmuResult<Vec<u8>> {
    let mut input = Reader(patch);
    let mut table = Table::default();
    let secondary = header(&mut input, Some(&mut table))?;
    table.windows(rom, input, secondary, LIMIT)
}
