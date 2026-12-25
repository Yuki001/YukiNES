//! RC666 pattern banks, nametable routing and per-tile background attributes.

use crate::error::EmuResult;
use crate::mappers::PpuBusCtx;
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub(super) struct Video {
    pub(super) fpga: Vec<u8>,
    pub(super) chr_ram: Vec<u8>,
    // $4120..$4125. The low two bits of $4123 hold the live MMC2 latches.
    control: [u8; 6],
    nt_bank: [u8; 4],
    nt_ctrl: [u8; 4],
    chr_hi: [u8; 16],
    chr_lo: [u8; 16],
    // $412E/F and $4170..$4175: bank, control, X/Y bounds and scroll.
    split: [u8; 8],
    pixel: [u8; 3],
}

impl Video {
    pub(super) fn new(cart: &CartData) -> Self {
        let mut video = Self {
            fpga: vec![0; 8192],
            chr_ram: vec![0; cart.chr_ram_size],
            control: [0; 6],
            nt_bank: [0; 4],
            nt_ctrl: [0; 4],
            chr_hi: [0; 16],
            chr_lo: [0; 16],
            split: [0; 8],
            pixel: [0; 3],
        };
        video.reset(cart, false);
        video
    }

    pub(super) fn reset(&mut self, cart: &CartData, hard: bool) {
        if hard {
            self.fpga.fill(0);
            let volatile = self.chr_ram.len().saturating_sub(cart.chr_ram_save_size);
            self.chr_ram[..volatile].fill(0);
        }
        self.control.fill(0);
        self.nt_bank = if cart.mirroring == Mirroring::Vertical {
            [0, 1, 0, 1]
        } else {
            [0, 0, 1, 1]
        };
        self.nt_ctrl.fill(0);
        self.chr_hi.fill(0);
        self.chr_lo = std::array::from_fn(|i| if (8..12).contains(&i) { 0 } else { i as u8 });
        self.split = [0, 0x80, 0, 31, 0, 0, 0, 0];
        self.pixel.fill(0);
    }

    pub(super) fn read(&self, addr: u16) -> Option<u8> {
        Some(match addr {
            0x4120..=0x4123 => self.control[usize::from(addr - 0x4120)],
            0x412A..=0x412D => self.nt_ctrl[usize::from(addr - 0x412A)],
            0x412F => self.split[1],
            0x4176..=0x4178 => self.pixel[usize::from(addr - 0x4176)],
            _ => return None,
        })
    }

    pub(super) fn write(&mut self, addr: u16, value: u8) {
        match addr {
            0x4120..=0x4122 | 0x4124 => self.control[usize::from(addr - 0x4120)] = value,
            0x4123 => {
                // Disabling either 4 KiB window clears just that latch.
                let keep = (value >> 7) | ((value >> 5) & 2);
                self.control[3] = (value & 0xF0) | (self.control[3] & keep);
            }
            0x4125 => self.control[5] = value & 3,
            0x4126..=0x4129 => self.nt_bank[usize::from(addr - 0x4126)] = value,
            0x412A..=0x412D => self.nt_ctrl[usize::from(addr - 0x412A)] = value,
            0x412E..=0x412F => self.split[usize::from(addr - 0x412E)] = value,
            0x4130..=0x413F => self.chr_hi[usize::from(addr & 15)] = value,
            0x4140..=0x414F => self.chr_lo[usize::from(addr & 15)] = value,
            0x4170..=0x4175 => {
                let mask = if matches!(addr, 0x4170 | 0x4171 | 0x4174) {
                    31
                } else {
                    255
                };
                self.split[usize::from(addr - 0x4170) + 2] = value & mask;
            }
            0x4176..=0x4178 => self.pixel[usize::from(addr - 0x4176)] = value,
            _ => {}
        }
    }

    // Modes 0..3 select 8/4/2/1 KiB slots. The MMC2 pairs at indices
    // 8..11 can replace either half of the ROM mapping independently.
    fn pattern_offset(&self, addr: u16) -> usize {
        let a = usize::from(addr & 0x1FFF);
        let half = a >> 12;
        let latch = self.control[3];
        let (slot, size) = if !self.uses_ram() && latch & (0x80 >> half) != 0 {
            (8 + half * 2 + usize::from((latch >> half) & 1), 0x1000)
        } else {
            let size = 0x2000 >> (self.control[0] & 7).min(3);
            (a / size, size)
        };
        let bank = u16::from_be_bytes([self.chr_hi[slot], self.chr_lo[slot]]);
        usize::from(bank) * size + (a & (size - 1))
    }

    fn uses_ram(&self) -> bool {
        match self.control[0] >> 6 {
            1 => !self.chr_ram.is_empty(),
            2 => true,
            _ => false,
        }
    }

    fn pattern(&self, cart: &CartData, addr: usize) -> u8 {
        let data = match self.control[0] >> 6 {
            1 if !self.chr_ram.is_empty() => &self.chr_ram,
            2 => &self.fpga,
            _ => &cart.chr,
        };
        data.get(addr % data.len().max(1)).copied().unwrap_or(0)
    }

    pub(super) fn ppu_read(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        let offset = self.pattern_offset(addr);
        let mut value = self.pattern(cart, offset);
        if ctx.sprite_fetch && addr & 8 != 0 && self.pixel[0] & 0x80 != 0 {
            let mode = self.pixel_mode(addr, (self.pixel[0] >> 2) & 3);
            value = transform(self.pattern(cart, offset & !8), value, mode);
        }
        if !ctx.display_only {
            let half = (addr >> 12) & 1;
            if self.control[3] & (0x80 >> half) != 0 {
                match addr & 0x0FF8 {
                    0x0FD8 => self.control[3] &= !(1 << half),
                    0x0FE8 => self.control[3] |= 1 << half,
                    _ => {}
                }
            }
        }
        value
    }

    pub(super) fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        let offset = self.pattern_offset(addr);
        let data = match self.control[0] >> 6 {
            1 if !self.chr_ram.is_empty() => &mut self.chr_ram,
            2 => &mut self.fpga,
            _ if cart.chr_is_ram && !cart.chr.is_empty() => &mut cart.chr,
            _ => return,
        };
        let index = offset % data.len();
        data[index] = val;
    }

    pub(super) fn ciram_index(&self, cart: &CartData, addr: u16) -> Option<usize> {
        let slot = usize::from((addr >> 10) & 3);
        match self.nt_ctrl[slot] >> 6 {
            1 if !self.chr_ram.is_empty() => None,
            2 => None,
            3 if cart.chr_rom_size != 0 => None,
            _ => Some(usize::from(self.nt_bank[slot] & 1) * 1024 + usize::from(addr & 1023)),
        }
    }

    fn nt_address(&self, addr: u16) -> (u8, usize) {
        let slot = usize::from((addr >> 10) & 3);
        let bank = usize::from(self.nt_bank[slot]);
        (
            self.nt_ctrl[slot] >> 6,
            bank * 1024 + usize::from(addr & 1023),
        )
    }

    pub(super) fn peek_nt(&self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let (source, index) = self.nt_address(addr);
        match source {
            1 if !self.chr_ram.is_empty() => self.chr_ram[index % self.chr_ram.len()],
            2 => self.fpga[index & 0xFFF],
            3 if !cart.chr.is_empty() => cart.chr[index % cart.chr.len()],
            _ => 0,
        }
    }

    pub(super) fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        let (source, index) = self.nt_address(addr);
        match source {
            1 if !self.chr_ram.is_empty() => {
                let index = index % self.chr_ram.len();
                self.chr_ram[index] = value;
            }
            2 => self.fpga[index & 0xFFF] = value,
            _ => {}
        }
    }

    fn ext_bank(&self, ext: u8) -> usize {
        let upper = usize::from(self.control[1] & 31);
        let extra = usize::from(self.control[2] & 63);
        let ext = usize::from(ext);
        if self.control[1] & 0x20 == 0 {
            (upper << 6) | (ext & 63)
        } else if self.control[2] & 0x80 != 0 {
            ((upper & 1) << 11) | (extra << 5) | (ext & 31)
        } else {
            ((upper & 3) << 10) | (extra << 4) | (ext & 15)
        }
    }

    fn pixel_mode(&self, addr: u16, mode: u8) -> u8 {
        if mode != 0 {
            mode
        } else {
            let slot = usize::from((addr >> 10) & 7);
            (self.pixel[1 + slot / 4] >> ((slot & 3) * 2)) & 3
        }
    }

    // Screen columns zero and one are fetched at the end of the preceding
    // scanline. Both bounds can wrap, but only the X end is inclusive.
    fn split_position(&self, ctx: &PpuBusCtx) -> Option<(u16, u16)> {
        if self.control[0] & 0x10 == 0 {
            return None;
        }
        let [_, _, x0, x1, y0, y1, sx, sy] = self.split;
        let prefetch = ctx.dot >= 321;
        let line = if ctx.is_pre_render_line {
            -1
        } else {
            ctx.scanline
        } + i32::from(prefetch);
        if !(0..240).contains(&line) || (line as u8).wrapping_sub(y0) >= y1.wrapping_sub(y0) {
            return None;
        }
        let col = if prefetch {
            (ctx.dot - 321) / 8
        } else {
            (ctx.dot - 1) / 8 + 2
        } as u8
            & 31;
        if col.wrapping_sub(x0) > x1.wrapping_sub(x0) {
            return None;
        }
        let y = (line as u16 + u16::from(sy)) % 240;
        let x = (u16::from(col) + u16::from(sx)) & 31;
        Some((((y >> 3) << 5) | x, y & 7))
    }

    pub(super) fn background_tile(
        &self,
        cart: &CartData,
        ciram: &[u8],
        v: u16,
        pattern_base: u16,
        ctx: &PpuBusCtx,
    ) -> Option<[u8; 3]> {
        let window = self.split_position(ctx);
        let (offset, fine_y) = window.unwrap_or((v & 0x3FF, (v >> 12) & 7));
        let ctrl = if window.is_some() {
            self.split[1]
        } else {
            self.nt_ctrl[usize::from((v >> 10) & 3)]
        };
        let nt = |offset: u16| {
            if window.is_some() {
                self.fpga[usize::from(self.split[0] & 7) * 1024 + usize::from(offset)]
            } else {
                let addr = (v & 0xC00) | offset;
                match self.ciram_index(cart, addr) {
                    Some(index) => ciram.get(index).copied().unwrap_or(0),
                    None => self.peek_nt(cart, addr, ctx),
                }
            }
        };
        let ext = self.fpga[usize::from((ctrl >> 2) & 3) * 1024 + usize::from(offset)];
        let fill = ctrl & 0x20 != 0;
        let tile = if fill { self.control[4] } else { nt(offset) };
        let palette = if ctrl & 1 != 0 {
            ext >> 6
        } else if fill {
            self.control[5] & 3
        } else {
            let attr = nt(0x3C0 | ((offset >> 4) & 0x38) | ((offset >> 2) & 7));
            (attr >> (((offset >> 4) & 4) | (offset & 2))) & 3
        };

        let extended = ctrl & 2 != 0;
        let flips = window.is_none() || self.control[2] & 0x40 != 0;
        let per_tile = extended && self.control[1] & 0x20 != 0;
        let tile_v = per_tile && ext & 0x20 != 0;
        let tile_h = per_tile && self.control[2] & 0x80 == 0 && ext & 0x10 != 0;
        let flip_v = flips && (tile_v != (self.control[1] & 0x80 != 0));
        let flip_h = flips && (tile_h != (self.control[1] & 0x40 != 0));
        let row = (u16::from(tile) << 4) | (fine_y ^ if flip_v { 7 } else { 0 });
        let addr = pattern_base | row;
        let pos = if extended {
            (self.ext_bank(ext) << 12) | usize::from(row)
        } else {
            self.pattern_offset(addr)
        };
        let read = |pos: usize| {
            if extended && self.control[0] >> 6 == 3 {
                ciram.get(pos & 0x7FF).copied().unwrap_or(0)
            } else {
                self.pattern(cart, pos)
            }
        };
        let mut lo = read(pos);
        let mut hi = read(pos | 8);
        let px = self.pixel[0];
        if px & 0x80 != 0 && (window.is_none() || px & 0x40 != 0) {
            let mode = if extended && px & 3 == 0 {
                (px >> 4) & 3
            } else {
                self.pixel_mode(addr, px & 3)
            };
            hi = transform(lo, hi, mode);
        }
        if flip_h {
            lo = lo.reverse_bits();
            hi = hi.reverse_bits();
        }
        Some([lo, hi, palette])
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.control);
        w.write_bytes(&self.nt_bank);
        w.write_bytes(&self.nt_ctrl);
        w.write_bytes(&self.chr_hi);
        w.write_bytes(&self.chr_lo);
        w.write_bytes(&self.split);
        w.write_bytes(&self.pixel);
        w.write_bytes(&self.fpga);
        w.write_bytes(&self.chr_ram);
    }

    pub(super) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.control)?;
        r.read_into(&mut self.nt_bank)?;
        r.read_into(&mut self.nt_ctrl)?;
        r.read_into(&mut self.chr_hi)?;
        r.read_into(&mut self.chr_lo)?;
        r.read_into(&mut self.split)?;
        r.read_into(&mut self.pixel)?;
        r.read_into(&mut self.fpga)?;
        r.read_into(&mut self.chr_ram)
    }
}

fn transform(lo: u8, hi: u8, mode: u8) -> u8 {
    match mode {
        1 => hi ^ lo,
        2 => hi | lo,
        3 => hi & !lo,
        _ => hi,
    }
}
