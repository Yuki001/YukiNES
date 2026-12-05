use std::collections::HashMap;
use std::time::Instant;

const EQUAL_TOLERANCE: f64 = 30.0;
const STEEP_THRESHOLD: f64 = 2.2;
const DOMINANT_THRESHOLD: f64 = 3.6;
const CENTER_BIAS: f64 = 4.0;
const MAX_PALETTE_COLORS: usize = 1024;

#[derive(Debug, Clone, Copy)]
pub struct XbrzClassifyStats {
    pub rebuilt: bool,
    pub palette_colors: usize,
    pub elapsed_us: u128,
}

pub struct XbrzClassifier {
    palette: HashMap<u32, u16>,
    colors: Vec<u32>,
    dist_lut: Vec<f64>,
    indices: Vec<u16>,
    preprocess_grid: Vec<[u8; 4]>,
}

impl XbrzClassifier {
    pub fn new() -> Self {
        Self {
            palette: HashMap::with_capacity(256),
            colors: Vec::with_capacity(256),
            dist_lut: Vec::new(),
            indices: Vec::new(),
            preprocess_grid: Vec::new(),
        }
    }

    pub fn palette_len(&self) -> usize {
        self.colors.len()
    }

    #[inline]
    fn dist(&self, idx_a: u16, idx_b: u16) -> f64 {
        let count = self.colors.len();
        self.dist_lut[(idx_a as usize) * count + (idx_b as usize)]
    }

    #[inline]
    fn eq(&self, idx_a: u16, idx_b: u16) -> bool {
        self.dist(idx_a, idx_b) < EQUAL_TOLERANCE
    }

    fn rebuild_dist_lut(&mut self) {
        let count = self.colors.len();
        self.dist_lut.resize(count * count, 0.0);
        for y in 0..count {
            let b = self.colors[y];
            let br = ((b >> 16) & 255) as i32;
            let bg = ((b >> 8) & 255) as i32;
            let bb = (b & 255) as i32;
            for x in 0..count {
                let a = self.colors[x];
                let r = (((a >> 16) & 255) as i32 - br) as f64;
                let g = (((a >> 8) & 255) as i32 - bg) as f64;
                let bl = ((a & 255) as i32 - bb) as f64;
                let yy = 0.2627 * r + (1.0 - 0.0593 - 0.2627) * g + 0.0593 * bl;
                let cb = (0.5 / (1.0 - 0.0593)) * (bl - yy);
                let cr = (0.5 / (1.0 - 0.2627)) * (r - yy);
                self.dist_lut[y * count + x] = (yy * yy + cb * cb + cr * cr).sqrt();
            }
        }
    }

    fn ensure_palette(&mut self, rgba: &[u8], pixel_count: usize) -> Result<bool, String> {
        self.indices.resize(pixel_count, 0);
        let mut changed = false;
        let mut rebuilt = false;

        let mut i = 0usize;
        while i < pixel_count {
            let off = i * 4;
            let color =
                ((rgba[off] as u32) << 16) | ((rgba[off + 1] as u32) << 8) | (rgba[off + 2] as u32);
            if let Some(&idx) = self.palette.get(&color) {
                self.indices[i] = idx;
                i += 1;
            } else if self.colors.len() >= MAX_PALETTE_COLORS {
                // Verify whether the current frame itself exceeds 1024 unique colors before clearing cache.
                let mut distinct = std::collections::HashSet::with_capacity(MAX_PALETTE_COLORS + 1);
                for chunk in rgba[..pixel_count * 4].chunks_exact(4) {
                    let c = ((chunk[0] as u32) << 16) | ((chunk[1] as u32) << 8) | (chunk[2] as u32);
                    distinct.insert(c);
                    if distinct.len() > MAX_PALETTE_COLORS {
                        return Err("xBRZ palette limit (1024 colors) exceeded.".to_string());
                    }
                }
                self.palette.clear();
                self.colors.clear();
                changed = true;
                rebuilt = true;
                i = 0;
            } else {
                let idx = self.colors.len() as u16;
                self.colors.push(color);
                self.palette.insert(color, idx);
                self.indices[i] = idx;
                changed = true;
                i += 1;
            }
        }

        if changed {
            self.rebuild_dist_lut();
        }
        Ok(rebuilt)
    }

    #[inline]
    fn idx_at(&self, px: i32, py: i32, w: i32, h: i32) -> u16 {
        let cx = px.clamp(0, w - 1) as usize;
        let cy = py.clamp(0, h - 1) as usize;
        self.indices[cy * (w as usize) + cx]
    }

    /// Generates `w * h` packed 16-bit commands (`4 rotations * 4 bits`: 3-bit shape + 1-bit `f/h`),
    /// mathematically identical to `xbrz.frag` IEEE-754 `f64` decisions including `x=-1, y=-1` boundary.
    pub fn classify_rgba(
        &mut self,
        rgba: &[u8],
        width: u32,
        height: u32,
        out_cmds: &mut Vec<u16>,
    ) -> Result<XbrzClassifyStats, String> {
        let t0 = Instant::now();
        let w = width as i32;
        let h = height as i32;
        let pixel_count = (w * h) as usize;
        if rgba.len() < pixel_count * 4 {
            return Err("Input RGBA buffer too small for xBRZ classify".to_string());
        }

        let rebuilt = self.ensure_palette(rgba, pixel_count)?;

        // Preprocess grid over p.x in -1..w, p.y in -1..h (covers center+(-1,-1) up to center+(0,0)).
        let gw = (w + 1) as usize;
        let gh = (h + 1) as usize;
        self.preprocess_grid.resize(gw * gh, [0; 4]);

        for gy in 0..gh {
            let py = gy as i32 - 1;
            for gx in 0..gw {
                let px = gx as i32 - 1;
                let b = self.idx_at(px, py - 1, w, h);
                let c = self.idx_at(px + 1, py - 1, w, h);
                let e = self.idx_at(px - 1, py, w, h);
                let f = self.idx_at(px, py, w, h);
                let g = self.idx_at(px + 1, py, w, h);
                let h_px = self.idx_at(px + 2, py, w, h);
                let i = self.idx_at(px - 1, py + 1, w, h);
                let j = self.idx_at(px, py + 1, w, h);
                let k = self.idx_at(px + 1, py + 1, w, h);
                let l = self.idx_at(px + 2, py + 1, w, h);
                let n = self.idx_at(px, py + 2, w, h);
                let o = self.idx_at(px + 1, py + 2, w, h);

                let mut res = [0u8; 4];
                if !((f == g && j == k) || (f == j && g == k)) {
                    let jg = self.dist(i, f)
                        + self.dist(f, c)
                        + self.dist(n, k)
                        + self.dist(k, h_px)
                        + CENTER_BIAS * self.dist(j, g);
                    let fk = self.dist(e, j)
                        + self.dist(j, o)
                        + self.dist(b, g)
                        + self.dist(g, l)
                        + CENTER_BIAS * self.dist(f, k);
                    if jg < fk {
                        let ty = if DOMINANT_THRESHOLD * jg < fk { 2 } else { 1 };
                        if f != g && f != j {
                            res[0] = ty;
                        }
                        if k != j && k != g {
                            res[3] = ty;
                        }
                    } else if fk < jg {
                        let ty = if DOMINANT_THRESHOLD * fk < jg { 2 } else { 1 };
                        if j != f && j != k {
                            res[2] = ty;
                        }
                        if g != f && g != k {
                            res[1] = ty;
                        }
                    }
                }
                self.preprocess_grid[gy * gw + gx] = res;
            }
        }

        out_cmds.clear();
        out_cmds.resize(pixel_count, 0);

        for cy in 0..h {
            for cx in 0..w {
                let p_nw = self.preprocess_grid[(cy as usize) * gw + (cx as usize)][3];
                let p_n = self.preprocess_grid[(cy as usize) * gw + ((cx + 1) as usize)][2];
                let p_c = self.preprocess_grid[((cy + 1) as usize) * gw + ((cx + 1) as usize)][0];
                let p_w = self.preprocess_grid[((cy + 1) as usize) * gw + (cx as usize)][1];
                let info: u8 = p_nw | (p_n << 2) | (p_c << 4) | (p_w << 6);

                let e = self.idx_at(cx, cy, w, h);
                let mut packed = 0u16;

                for rot in 0..4u32 {
                    let b = info.rotate_left(rot * 2);
                    if ((b >> 4) & 3) == 0 {
                        continue;
                    }

                    let (fo, ho, go, co, io, w_off, n_off) = match rot {
                        0 => ((1, 0), (0, 1), (-1, 1), (1, -1), (1, 1), (-1, 0), (0, -1)),
                        1 => ((0, -1), (1, 0), (1, 1), (-1, -1), (1, -1), (0, 1), (-1, 0)),
                        2 => ((-1, 0), (0, -1), (1, -1), (-1, 1), (-1, -1), (1, 0), (0, 1)),
                        _ => ((0, 1), (-1, 0), (-1, -1), (1, 1), (-1, 1), (0, -1), (1, 0)),
                    };
                    let f = self.idx_at(cx + fo.0, cy + fo.1, w, h);
                    let h_px = self.idx_at(cx + ho.0, cy + ho.1, w, h);
                    let g = self.idx_at(cx + go.0, cy + go.1, w, h);
                    let c = self.idx_at(cx + co.0, cy + co.1, w, h);
                    let i_px = self.idx_at(cx + io.0, cy + io.1, w, h);

                    let mut line = true;
                    if ((b >> 4) & 3) >= 2 {
                        line = true;
                    } else if (((b >> 2) & 3) != 0 && !self.eq(e, g))
                        || (((b >> 6) & 3) != 0 && !self.eq(e, c))
                        || (!self.eq(e, i_px)
                            && self.eq(g, h_px)
                            && self.eq(h_px, i_px)
                            && self.eq(i_px, f)
                            && self.eq(f, c))
                    {
                        line = false;
                    }

                    let use_h: u16 = if self.dist(e, f) <= self.dist(e, h_px) {
                        0
                    } else {
                        8
                    };

                    let shape: u16 = if !line {
                        1
                    } else {
                        let fg = self.dist(f, g);
                        let hc = self.dist(h_px, c);
                        let w_px = self.idx_at(cx + w_off.0, cy + w_off.1, w, h);
                        let n_px = self.idx_at(cx + n_off.0, cy + n_off.1, w, h);
                        let shallow = STEEP_THRESHOLD * fg <= hc && e != g && w_px != g;
                        let steep = STEEP_THRESHOLD * hc <= fg && e != c && n_px != c;
                        match (shallow, steep) {
                            (true, true) => 2,
                            (true, false) => 3,
                            (false, true) => 4,
                            (false, false) => 5,
                        }
                    };

                    packed |= (use_h | shape) << (rot * 4);
                }
                out_cmds[(cy as usize) * (w as usize) + (cx as usize)] = packed;
            }
        }

        Ok(XbrzClassifyStats {
            rebuilt,
            palette_colors: self.colors.len(),
            elapsed_us: t0.elapsed().as_micros(),
        })
    }

    /// Reference pure-CPU xBRZ 2× blend used as oracle by `--probe-filters` counterexamples and first-diff locator.
    pub fn blend_cpu_reference(&mut self, rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
        let mut cmds = Vec::new();
        self.classify_rgba(rgba, width, height, &mut cmds)?;
        let ow = width * 2;
        let oh = height * 2;
        let mut out = vec![0u8; (ow * oh * 4) as usize];

        let read_rgb = |px: i32, py: i32| -> [i32; 3] {
            let cx = px.clamp(0, width as i32 - 1) as usize;
            let cy = py.clamp(0, height as i32 - 1) as usize;
            let o = (cy * width as usize + cx) * 4;
            [rgba[o] as i32, rgba[o + 1] as i32, rgba[o + 2] as i32]
        };

        for oy in 0..oh as i32 {
            for ox in 0..ow as i32 {
                let cx = ox / 2;
                let cy = oy / 2;
                let qx = ox & 1;
                let qy = oy & 1;
                let cmd = cmds[(cy as usize) * (width as usize) + (cx as usize)];
                let mut res = read_rgb(cx, cy);

                for rot in 0..4u32 {
                    let nibble = (cmd >> (rot * 4)) & 15;
                    let shape = nibble & 7;
                    if shape == 0 {
                        continue;
                    }
                    let use_h = (nibble & 8) != 0;
                    let (mut lx, mut ly) = (qx, qy);
                    for _ in 0..rot {
                        (lx, ly) = (1 - ly, lx);
                    }
                    let (m, denom) = match shape {
                        1 => {
                            if lx == 1 && ly == 1 {
                                (21, 100)
                            } else {
                                (0, 1)
                            }
                        }
                        2 => {
                            if lx == 1 && ly == 1 {
                                (5, 6)
                            } else if (lx == 0 && ly == 1) || (lx == 1 && ly == 0) {
                                (1, 4)
                            } else {
                                (0, 1)
                            }
                        }
                        3 => {
                            if ly == 1 {
                                (if lx == 0 { 1 } else { 3 }, 4)
                            } else {
                                (0, 1)
                            }
                        }
                        4 => {
                            if lx == 1 {
                                (if ly == 0 { 1 } else { 3 }, 4)
                            } else {
                                (0, 1)
                            }
                        }
                        5 => {
                            if lx == 1 && ly == 1 {
                                (1, 2)
                            } else {
                                (0, 1)
                            }
                        }
                        _ => (0, 1),
                    };
                    if m != 0 {
                        let (mut dx, mut dy) = if use_h { (0, 1) } else { (1, 0) };
                        for _ in 0..rot {
                            (dx, dy) = (dy, -dx);
                        }
                        let px = read_rgb(cx + dx, cy + dy);
                        for c in 0..3 {
                            res[c] = (px[c] * m + res[c] * (denom - m)) / denom;
                        }
                    }
                }
                let doff = ((oy as usize) * (ow as usize) + (ox as usize)) * 4;
                out[doff] = res[0] as u8;
                out[doff + 1] = res[1] as u8;
                out[doff + 2] = res[2] as u8;
                out[doff + 3] = 255;
            }
        }
        Ok(out)
    }
}

/// Pure IEEE-754 `f64` BT.2020 distance helper exposed for threshold counterexample setup.
pub fn bt2020_distance_f64(rgb_a: [u8; 3], rgb_b: [u8; 3]) -> f64 {
    let r = (rgb_a[0] as i32 - rgb_b[0] as i32) as f64;
    let g = (rgb_a[1] as i32 - rgb_b[1] as i32) as f64;
    let bl = (rgb_a[2] as i32 - rgb_b[2] as i32) as f64;
    let yy = 0.2627 * r + (1.0 - 0.0593 - 0.2627) * g + 0.0593 * bl;
    let cb = (0.5 / (1.0 - 0.0593)) * (bl - yy);
    let cr = (0.5 / (1.0 - 0.2627)) * (r - yy);
    (yy * yy + cb * cb + cr * cr).sqrt()
}
