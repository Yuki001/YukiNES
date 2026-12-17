//! Secondary decompressors for VCDIFF delta sections: DJW (ID 1) and LZMA (ID 2).

use std::borrow::Cow;
use std::io::{self, Read};

use lzma_rust2::Lzma2Reader;

use super::{invalid, Reader};
use crate::error::{EmuError, EmuResult};
use crate::rom::patcher::crc32;

/// Matches the maximum preset-9 dictionary (64 MiB per section, 192 MiB across all three).
const MAX_LZMA_DICT: u32 = 64 * 1024 * 1024;
const MIN_LZMA_DICT: u32 = 4096;
const XZ_MAGIC: &[u8; 6] = b"\xfd7zXZ\0";
const READ_CHUNK: usize = 64 * 1024;

const ALPHABET_SIZE: usize = 256;
const DJW_MAX_CODELEN: usize = 20;
const DJW_TOTAL_CODES: usize = DJW_MAX_CODELEN + 2;
const DJW_EXTRA_OFFSET: usize = 7;
const DJW_MAX_CLCLEN: usize = 15;
const DJW_MAX_GBCLEN: usize = 7;
const DJW_MAX_GROUPS: usize = 8;
const DJW_SECTORSZ_MULT: usize = 5;
const DJW_CLEN_INIT_MTF: [u8; DJW_MAX_CODELEN + 1] = [
    0, 4, 5, 6, 7, 8, 9, 10, 3, 11, 2, 12, 13, 1, 14, 15, 16, 17, 18, 19, 20,
];

/// Persistent per-section secondary decoder state for one VCDIFF stream.
pub(super) struct Secondary<'a> {
    id: Option<u8>,
    lzma: [Option<Lzma2Reader<SliceFeed<'a>>>; 3],
}

impl<'a> Secondary<'a> {
    pub(super) fn new(id: Option<u8>) -> Self {
        Self {
            id,
            lzma: [None, None, None],
        }
    }

    pub(super) fn decode(
        &mut self,
        slot: usize,
        compressed: bool,
        raw: &'a [u8],
        max_out: usize,
    ) -> EmuResult<Cow<'a, [u8]>> {
        if !compressed {
            return Ok(Cow::Borrowed(raw));
        }
        let id = self.id.ok_or_else(invalid)?;
        if !matches!(id, 1 | 2) {
            let name = match id {
                16 => "FGK",
                _ => "unknown",
            };
            return Err(EmuError::invalid_patch(format!(
                "Unsupported VCDIFF secondary compressor {id} ({name})."
            )));
        }
        let mut reader = Reader(raw);
        let dec_size = reader.int()?;
        if dec_size == 0 {
            return Err(invalid());
        }
        if dec_size > max_out {
            return Err(EmuError::invalid_patch("VCDIFF output exceeds size limit."));
        }
        let out = match id {
            1 => decode_djw(reader.0, dec_size)?,
            2 => decode_lzma(&mut self.lzma[slot], reader.0, dec_size)?,
            _ => unreachable!(),
        };
        Ok(Cow::Owned(out))
    }
}

struct SliceFeed<'a>(&'a [u8]);

impl Read for SliceFeed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = buf.len().min(self.0.len());
        buf[..n].copy_from_slice(&self.0[..n]);
        self.0 = &self.0[n..];
        Ok(n)
    }
}

/// Parses the XZ stream header and single LZMA2 block header preceding sync-flushed chunks.
fn parse_xz_header(input: &[u8]) -> EmuResult<(u32, &[u8])> {
    let mut reader = Reader(input);
    let stream_hdr = reader.take(12)?;
    if &stream_hdr[..6] != XZ_MAGIC || stream_hdr[6..8] != [0, 0] {
        return Err(invalid());
    }
    if crc32(&[&stream_hdr[6..8]]).to_le_bytes() != stream_hdr[8..12] {
        return Err(invalid());
    }
    let encoded_size = reader.byte()?;
    if encoded_size == 0 {
        return Err(invalid());
    }
    let header_len = (usize::from(encoded_size) + 1) * 4;
    let body_and_crc = reader.take(header_len - 1)?;
    let (body, crc_bytes) = body_and_crc.split_at(header_len - 5);
    if crc32(&[&[encoded_size], body]).to_le_bytes() != crc_bytes {
        return Err(invalid());
    }
    let mut hdr = Reader(body);
    // Require a single LZMA2 filter with no reserved bits or optional size fields.
    if hdr.byte()? != 0 || hdr.take(2)? != [0x21, 0x01] {
        return Err(invalid());
    }
    let props = hdr.byte()?;
    if props > 40 || hdr.0.iter().any(|&b| b != 0) {
        return Err(invalid());
    }
    let dict_size = if props == 40 {
        u32::MAX
    } else {
        (2u32 | u32::from(props & 1)) << (props / 2 + 11)
    };
    if !(MIN_LZMA_DICT..=MAX_LZMA_DICT).contains(&dict_size) {
        return Err(EmuError::invalid_patch("VCDIFF LZMA dictionary exceeds limit."));
    }
    Ok((dict_size, reader.0))
}

/// Ensures sync-flushed LZMA2 chunks are complete and sum to `expected_out` bytes exactly,
/// so the reader cannot buffer excess uncompressed output across window boundaries.
fn validate_lzma2_chunks(chunks: &[u8], expected_out: usize) -> EmuResult<()> {
    let mut reader = Reader(chunks);
    let mut total = 0usize;
    while !reader.0.is_empty() {
        let control = reader.byte()?;
        let uncomp = if control >= 0x80 {
            let hi = usize::from(control & 0x1f) << 16;
            let lo = usize::from(u16::from_be_bytes(reader.take(2)?.try_into().unwrap()));
            let comp = usize::from(u16::from_be_bytes(reader.take(2)?.try_into().unwrap())) + 1;
            if control >= 0xc0 {
                reader.byte()?;
            }
            reader.take(comp)?;
            hi + lo + 1
        } else if matches!(control, 1 | 2) {
            let len = usize::from(u16::from_be_bytes(reader.take(2)?.try_into().unwrap())) + 1;
            reader.take(len)?;
            len
        } else {
            return Err(invalid());
        };
        total = total.checked_add(uncomp).ok_or_else(invalid)?;
        if total > expected_out {
            return Err(invalid());
        }
    }
    if total == expected_out {
        Ok(())
    } else {
        Err(invalid())
    }
}

fn decode_lzma<'a>(
    slot: &mut Option<Lzma2Reader<SliceFeed<'a>>>,
    input: &'a [u8],
    dec_size: usize,
) -> EmuResult<Vec<u8>> {
    let reader = match slot {
        Some(existing) => {
            validate_lzma2_chunks(input, dec_size)?;
            *existing.inner_mut() = SliceFeed(input);
            existing
        }
        None => {
            let (dict_size, rest) = parse_xz_header(input)?;
            validate_lzma2_chunks(rest, dec_size)?;
            slot.insert(Lzma2Reader::new(SliceFeed(rest), dict_size, None))
        }
    };
    let mut out = Vec::new();
    let mut remaining = dec_size;
    while remaining > 0 {
        let step = remaining.min(READ_CHUNK);
        let start = out.len();
        out.try_reserve(step).map_err(|_| invalid())?;
        out.resize(start + step, 0);
        reader.read_exact(&mut out[start..]).map_err(|_| invalid())?;
        remaining -= step;
    }
    if !reader.inner().0.is_empty() {
        return Err(invalid());
    }
    Ok(out)
}

struct BitReader<'a> {
    input: &'a [u8],
    cur_byte: u8,
    cur_mask: u16,
}

impl<'a> BitReader<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self {
            input,
            cur_byte: 0,
            cur_mask: 0x100,
        }
    }

    fn remaining_bits(&self) -> usize {
        let cur = if self.cur_mask == 0x100 {
            0
        } else {
            8 - self.cur_mask.trailing_zeros() as usize
        };
        self.input.len().saturating_mul(8).saturating_add(cur)
    }

    #[inline]
    fn bit(&mut self) -> EmuResult<u32> {
        if self.cur_mask == 0x100 {
            let (&first, rest) = self.input.split_first().ok_or_else(invalid)?;
            self.input = rest;
            self.cur_byte = first;
            self.cur_mask = 1;
        }
        let value = u32::from((u16::from(self.cur_byte) & self.cur_mask) != 0);
        self.cur_mask <<= 1;
        Ok(value)
    }

    fn bits(&mut self, n: usize) -> EmuResult<usize> {
        let mut value = 0usize;
        for _ in 0..n {
            value = (value << 1) | self.bit()? as usize;
        }
        Ok(value)
    }

    fn finish(self) -> EmuResult<()> {
        if self.input.is_empty() {
            Ok(())
        } else {
            Err(invalid())
        }
    }
}

struct HuffmanTable {
    count: [u32; DJW_MAX_CODELEN + 1],
    first_code: [u32; DJW_MAX_CODELEN + 1],
    first_sym: [u16; DJW_MAX_CODELEN + 1],
    inorder: [u8; ALPHABET_SIZE],
    max_len: usize,
}

impl HuffmanTable {
    fn empty() -> Self {
        Self {
            count: [0; DJW_MAX_CODELEN + 1],
            first_code: [0; DJW_MAX_CODELEN + 1],
            first_sym: [0; DJW_MAX_CODELEN + 1],
            inorder: [0; ALPHABET_SIZE],
            max_len: 0,
        }
    }

    fn build(clen: &[u8], abs_max: usize) -> EmuResult<Self> {
        debug_assert!(clen.len() <= ALPHABET_SIZE && abs_max <= DJW_MAX_CODELEN);
        let mut table = Self::empty();
        for &len in clen {
            let l = usize::from(len);
            if l > abs_max {
                return Err(invalid());
            }
            if l != 0 {
                table.count[l] += 1;
                table.max_len = table.max_len.max(l);
            }
        }
        if table.max_len == 0 {
            return Ok(table);
        }
        let mut code = 0u32;
        let mut sym = 0u16;
        let mut next = [0usize; DJW_MAX_CODELEN + 1];
        for (l, slot) in next.iter_mut().enumerate().take(table.max_len + 1).skip(1) {
            code <<= 1;
            let c = table.count[l];
            if code.checked_add(c).is_none_or(|end| end > (1u32 << l)) {
                return Err(invalid());
            }
            table.first_code[l] = code;
            table.first_sym[l] = sym;
            *slot = usize::from(sym);
            code += c;
            sym += c as u16;
        }
        for (i, &len) in clen.iter().enumerate() {
            let l = usize::from(len);
            if l != 0 {
                table.inorder[next[l]] = i as u8;
                next[l] += 1;
            }
        }
        Ok(table)
    }

    #[inline]
    fn decode(&self, br: &mut BitReader<'_>) -> EmuResult<u8> {
        let mut code = 0u32;
        for bits in 1..=self.max_len {
            code = (code << 1) | br.bit()?;
            let c = self.count[bits];
            if c != 0 && code >= self.first_code[bits] {
                let offset = (code - self.first_code[bits]) as usize;
                if offset < c as usize {
                    return Ok(self.inorder[usize::from(self.first_sym[bits]) + offset]);
                }
            }
        }
        Err(invalid())
    }
}

fn decode_rle_mtf(
    br: &mut BitReader<'_>,
    table: &HuffmanTable,
    mtf: &mut [u8],
    out: &mut [u8],
    skip_offset: usize,
) -> EmuResult<()> {
    let mut n = 0usize;
    let mut rep = 0usize;
    let mut pending = 0usize;
    let mut shift = 0u32;
    while n < out.len() {
        if skip_offset != 0 && n >= skip_offset && out[n - skip_offset] == 0 {
            out[n] = 0;
            n += 1;
            continue;
        }
        if rep != 0 {
            out[n] = mtf[0];
            n += 1;
            rep -= 1;
            continue;
        }
        if pending != 0 {
            if pending >= mtf.len() {
                return Err(invalid());
            }
            let sym = mtf[pending];
            mtf.copy_within(0..pending, 1);
            mtf[0] = sym;
            out[n] = sym;
            n += 1;
            pending = 0;
            continue;
        }
        let sym = usize::from(table.decode(br)?);
        if sym <= 1 {
            if shift >= 30 {
                return Err(invalid());
            }
            rep = (sym + 1) << shift;
            if rep > out.len() - n {
                return Err(invalid());
            }
            shift += 1;
        } else {
            pending = sym - 1;
            shift = 0;
        }
    }
    if rep != 0 || pending != 0 {
        return Err(invalid());
    }
    Ok(())
}

fn decode_djw(input: &[u8], dec_size: usize) -> EmuResult<Vec<u8>> {
    let mut br = BitReader::new(input);
    // Every emitted byte consumes at least one Huffman bit.
    if dec_size > br.remaining_bits() {
        return Err(invalid());
    }
    let groups = br.bits(3)? + 1;
    let sector_size = if groups > 1 {
        (br.bits(5)? + 1) * DJW_SECTORSZ_MULT
    } else {
        dec_size
    };
    let sectors = 1 + (dec_size - 1) / sector_size;

    let num_codes = br.bits(4)? + DJW_EXTRA_OFFSET;
    let mut cl_clen = [0u8; DJW_TOTAL_CODES];
    for slot in &mut cl_clen[..num_codes] {
        *slot = br.bits(4)? as u8;
    }
    let cl_table = HuffmanTable::build(&cl_clen, DJW_MAX_CLCLEN)?;
    let mut cl_mtf = DJW_CLEN_INIT_MTF;
    let mut clen = [0u8; DJW_MAX_GROUPS * ALPHABET_SIZE];
    decode_rle_mtf(
        &mut br,
        &cl_table,
        &mut cl_mtf,
        &mut clen[..groups * ALPHABET_SIZE],
        ALPHABET_SIZE,
    )?;
    let mut tables = std::array::from_fn::<_, DJW_MAX_GROUPS, _>(|_| HuffmanTable::empty());
    for gp in 0..groups {
        tables[gp] = HuffmanTable::build(
            &clen[gp * ALPHABET_SIZE..(gp + 1) * ALPHABET_SIZE],
            DJW_MAX_CODELEN,
        )?;
    }

    let mut sel_group = Vec::new();
    if groups > 1 {
        let mut sel_clen = [0u8; DJW_MAX_GROUPS + 1];
        for slot in &mut sel_clen[..groups + 1] {
            *slot = br.bits(3)? as u8;
        }
        let sel_table = HuffmanTable::build(&sel_clen[..groups + 1], DJW_MAX_GBCLEN)?;
        let mut sel_mtf = std::array::from_fn::<u8, DJW_MAX_GROUPS, _>(|i| i as u8);
        sel_group.try_reserve_exact(sectors).map_err(|_| invalid())?;
        sel_group.resize(sectors, 0);
        decode_rle_mtf(
            &mut br,
            &sel_table,
            &mut sel_mtf[..groups],
            &mut sel_group,
            0,
        )?;
    }

    if dec_size > br.remaining_bits() {
        return Err(invalid());
    }
    let mut out = Vec::new();
    out.try_reserve_exact(dec_size).map_err(|_| invalid())?;
    for c in 0..sectors {
        let table = &tables[if groups > 1 { usize::from(sel_group[c]) } else { 0 }];
        let count = sector_size.min(dec_size - out.len());
        for _ in 0..count {
            out.push(table.decode(&mut br)?);
        }
    }
    br.finish()?;
    Ok(out)
}
