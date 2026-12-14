//! ZMBV 0.1, top-down BGRX with a continuous zlib stream between keyframes.

use flate2::{write::ZlibEncoder, Compression};
use std::io::{self, Write};

const BLOCK: usize = 16;
pub(super) const KEY_HEADER: [u8; 7] = [1, 0, 1, 1, 8, BLOCK as u8, BLOCK as u8];

pub(super) struct Encoder {
    previous: Vec<u8>,
    current: Vec<u8>,
    delta: Vec<u8>,
    stream: ZlibEncoder<Vec<u8>>,
}

impl Encoder {
    pub fn new() -> Self {
        Self {
            previous: Vec::new(),
            current: Vec::new(),
            delta: Vec::new(),
            stream: ZlibEncoder::new(Vec::new(), Compression::fast()),
        }
    }

    pub fn encode(&mut self, rgba: &[u8], width: usize, key: bool) -> io::Result<&[u8]> {
        self.current.clear();
        for p in rgba.chunks_exact(4) {
            self.current.extend_from_slice(&[p[2], p[1], p[0], 0]);
        }
        self.stream.get_mut().clear();
        if key {
            if !self.previous.is_empty() {
                self.stream.reset(Vec::new())?;
            }
            self.stream.get_mut().extend_from_slice(&KEY_HEADER);
            self.stream.write_all(&self.current)?;
        } else {
            self.stream.get_mut().push(0);
            encode_delta(&self.previous, &self.current, width, &mut self.delta);
            self.stream.write_all(&self.delta)?;
        }
        // Flush only the packet boundary. The next delta references the same dictionary.
        self.stream.flush()?;
        std::mem::swap(&mut self.previous, &mut self.current);
        Ok(self.stream.get_ref())
    }
}

fn encode_delta(prev: &[u8], cur: &[u8], width: usize, out: &mut Vec<u8>) {
    let stride = width * 4;
    let height = cur.len() / stride;
    let blocks = width.div_ceil(BLOCK) * height.div_ceil(BLOCK);
    // Two vector bytes per block, followed by DWORD-aligned XOR residuals.
    out.clear();
    out.resize((blocks * 2).next_multiple_of(4), 0);
    let mut vector = 0;
    for y in (0..height).step_by(BLOCK) {
        let rows = BLOCK.min(height - y);
        for x in (0..width).step_by(BLOCK) {
            let cols = BLOCK.min(width - x);
            let start = y * stride + x * 4;
            let matches = |offset: usize| {
                (0..rows).all(|row| {
                    let a = start + row * stride;
                    let b = offset + row * stride;
                    cur[a..a + cols * 4] == prev[b..b + cols * 4]
                })
            };
            if !matches(start) {
                // Look for exact scrolling matches before emitting a same-position XOR.
                let motion = [1isize, -1, 2, -2, 4, -4, 8, -8]
                    .into_iter()
                    .flat_map(|d| [(d, 0), (0, d)])
                    .find(|&(dx, dy)| {
                        let sx = x.wrapping_add_signed(dx);
                        let sy = y.wrapping_add_signed(dy);
                        sx <= width - cols && sy <= height - rows && matches(sy * stride + sx * 4)
                    });
                if let Some((dx, dy)) = motion {
                    out[vector] = (dx * 2) as u8;
                    out[vector + 1] = (dy * 2) as u8;
                } else {
                    out[vector] = 1;
                    for row in 0..rows {
                        let a = start + row * stride;
                        out.extend((a..a + cols * 4).map(|i| cur[i] ^ prev[i]));
                    }
                }
            }
            vector += 2;
        }
    }
}
