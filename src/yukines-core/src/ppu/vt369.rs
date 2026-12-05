//! Packed-pixel VT369 PPU pipeline and compatibility frame export.

use super::{Ppu, FB_HEIGHT, FB_WIDTH};
use crate::rom::{CartData, Cartridge, GameGenieBios};
use crate::vt::palette::vt369_colors;
use crate::vt::ppu_ext::{Vt369Video, COLCOMP, VT369_HEIGHT, VT369_WIDTH};
use crate::vt::{vt369_outer8k, vt369_rom_byte, VtRegFile};

const SPRITE_COLOR: u16 = 0x100;
const BEHIND_BG: u16 = 0x200;
const SPRITE_ZERO: u16 = 0x400;

fn hires(regs: &VtRegFile) -> bool {
    regs.reg2000[0x1E] != 0 && regs.reg2000[0x1C] & 4 != 0
}

fn relative(cart: &CartData, regs: &VtRegFile) -> usize {
    (usize::from(regs.relative8k) | vt369_outer8k(cart.mapper_number, regs)) << 13
}

fn pattern_base(cart: &CartData, regs: &VtRegFile, index: usize) -> usize {
    let banks = u16::from_le_bytes([regs.reg2000[index], regs.reg2000[index + 1]]);
    let bank = (usize::from(banks) + usize::from(regs.relative8k)) & 0xFFF;
    (bank | vt369_outer8k(cart.mapper_number, regs)) << 13
}

fn packed_pixel(prg: &[u8], address: usize, pixel: usize, byte_per_pixel: bool) -> u8 {
    if byte_per_pixel {
        vt369_rom_byte(prg, address + pixel)
    } else {
        (vt369_rom_byte(prg, address + (pixel >> 1)) >> ((pixel & 1) * 4)) & 15
    }
}

impl Ppu {
    pub(crate) fn enable_vt369(&mut self) {
        self.extended.get_or_insert_with(Box::default).vt369 = Some(Box::default());
    }

    pub(crate) fn vt369_video(&self) -> Option<&Vt369Video> {
        self.extended.as_deref()?.vt369.as_deref()
    }

    pub(crate) fn vt369_video_mut(&mut self) -> Option<&mut Vt369Video> {
        self.extended.as_deref_mut()?.vt369.as_deref_mut()
    }

    pub(crate) fn vt369_dimensions(&self) -> (usize, usize) {
        if self.vt369_video().is_some_and(|video| video.frame_hires) {
            (VT369_WIDTH, VT369_HEIGHT)
        } else {
            (FB_WIDTH, FB_HEIGHT)
        }
    }

    pub(crate) fn vt369_read_register(
        &mut self,
        addr: u16,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: &VtRegFile,
    ) -> u8 {
        let enhanced = regs.reg2000[0x1E] != 0;
        let video = self.vt369_video().unwrap();
        if addr == 0x2008 {
            return u8::from(video.oam_address_high);
        }
        if addr == 0x2004 && enhanced {
            let oam = if video.oam_address_high {
                &video.oam_high
            } else {
                &self.oam
            };
            let result = oam[usize::from(self.oam_addr)];
            self.refresh_open_bus(result, 0xFF);
            return result;
        }
        if addr == 0x2007 {
            self.commit_pending_v();
            let address = self.v & 0x3FFF;
            if address >= if enhanced { 0x3C00 } else { 0x3F00 } {
                let result = self.vt369_video().unwrap().palette
                    [usize::from(address & 0x3FF) & if enhanced { 0x3FF } else { 0xFF }];
                self.read_buffer = self.peek_nametable(cart, gg, address);
                self.refresh_open_bus(result, 0xFF);
                self.post_access_bump();
                self.addr_bus = self.v & 0x3FFF;
                return result;
            }
        }
        self.read_register_vt((addr & 7) as u8, cart, gg, regs)
    }

    pub(crate) fn vt369_write_register(
        &mut self,
        addr: u16,
        value: u8,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: &VtRegFile,
    ) {
        let enhanced = regs.reg2000[0x1E] != 0;
        match addr {
            0x2008 => self.vt369_video_mut().unwrap().oam_address_high = value & 1 != 0,
            0x2004 if enhanced => {
                let video = self.extended.as_mut().unwrap().vt369.as_mut().unwrap();
                if regs.reg2000[0x1D] & 1 == 0 {
                    video.oam_address_high = false;
                }
                let oam = if video.oam_address_high {
                    &mut video.oam_high
                } else {
                    &mut self.oam
                };
                oam[usize::from(self.oam_addr)] = value;
                self.oam_addr = self.oam_addr.wrapping_add(1);
                if self.oam_addr == 0 {
                    video.oam_address_high ^= true;
                }
                self.refresh_open_bus(value, 0xFF);
            }
            0x2007 => {
                self.commit_pending_v();
                let address = self.v & 0x3FFF;
                if address >= if enhanced { 0x3C00 } else { 0x3F00 } {
                    self.vt369_write_palette(address, value, enhanced);
                    if !enhanced && (address as u8) & 0x63 == 0 {
                        self.vt369_write_palette(address ^ 0x10, value, false);
                    }
                    self.refresh_open_bus(value, 0xFF);
                    if enhanced {
                        self.v =
                            self.v.wrapping_add(if self.increment32 { 32 } else { 1 }) & 0x7FFF;
                    } else {
                        self.post_access_bump();
                    }
                    self.addr_bus = self.v & 0x3FFF;
                } else {
                    self.write_register_vt(7, value, cart, gg);
                }
            }
            _ => self.write_register_vt((addr & 7) as u8, value, cart, gg),
        }
    }

    pub(crate) fn vt369_write_palette(&mut self, addr: u16, value: u8, full: bool) {
        let mask = if full { 0x3FF } else { 0xFF };
        self.vt369_video_mut().unwrap().palette[usize::from(addr & mask)] = value;
    }

    pub(crate) fn vt369_dma_address(&self, current: u16, value: u8) -> u16 {
        if self.w {
            (current & 0x3F00) | u16::from(value)
        } else {
            (current & 0xFF) | (u16::from(value & 0x3F) << 8)
        }
    }

    pub(crate) fn vt369_dma_vram(
        &mut self,
        addr: u16,
        value: u8,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
    ) -> u16 {
        if addr >= 0x3C00 {
            self.vt369_write_palette(addr, value, true);
        } else {
            self.write_vram(cart, gg, addr, value);
        }
        (addr + if self.increment32 { 32 } else { 1 }) & 0x3FFF
    }

    pub(super) fn vt369_finish_frame(&mut self) {
        let video = self.extended.as_mut().unwrap().vt369.as_mut().unwrap();
        video.frame_hires = std::mem::take(&mut video.drawing_hires);
        // The compatibility frame samples the even row and even column
        // of every 2×2 group from the same frame as the native view.
        for (line, pixels) in self
            .framebuffer
            .chunks_exact_mut(FB_WIDTH)
            .zip(video.working.chunks_exact(VT369_WIDTH * 2))
        {
            for (color, group) in line.iter_mut().zip(pixels.chunks_exact(2)) {
                *color = group[0];
            }
        }
        if video.frame_hires {
            std::mem::swap(&mut video.working, &mut video.published);
        }
    }

    fn vt369_output(&mut self, pixel: usize, colors: [[u32; 2]; 2]) {
        let y = self.scanline as usize;
        let video = self.extended.as_mut().unwrap().vt369.as_mut().unwrap();
        let offset = y * 2 * VT369_WIDTH + pixel * 2;
        video.working[offset..offset + 2].copy_from_slice(&colors[0]);
        video.working[offset + VT369_WIDTH..offset + VT369_WIDTH + 2].copy_from_slice(&colors[1]);
    }

    pub(super) fn vt369_compat_pixel(&mut self, pixel: usize, index: usize, regs: &VtRegFile) {
        let video = self.vt369_video().unwrap();
        let index = if index & 0x63 == 0 { 0 } else { index };
        let lo = video.palette[index];
        let color = if regs.reg2000[0x10] & COLCOMP != 0 {
            let code = u16::from_le_bytes([lo, video.palette[index | 0x80]]);
            vt369_colors()[usize::from(code & 0x7FFF)]
        } else {
            self.palette
                .lookup(lo & self.grayscale_color_mask, self.tint_bits)
        };
        self.vt369_output(pixel, [[color; 2]; 2]);
    }

    pub(super) fn vt369_render_line(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: &VtRegFile,
    ) {
        let wide = hires(regs);
        let pre_render = self.scanline == self.pre_render_scanline();
        if !pre_render && (2..=257).contains(&self.dot) {
            self.vt369_pixel((self.dot - 2) as usize, wide);
        }
        if !self.render_enabled() {
            return;
        }
        let fetch = (1..=256).contains(&self.dot) || (321..=336).contains(&self.dot);
        if fetch {
            let v = self.v;
            match self.dot & 7 {
                1 => {
                    if regs.reg4100[6] & 2 != 0 {
                        self.v &= !0xC00;
                    }
                    self.addr_bus = 0x2000 | (self.v & 0xFFF);
                    self.nt_byte = self.read_nametable(cart, gg, self.addr_bus);
                }
                3 => {
                    self.addr_bus = 0x23C0 | (v & 0xC00) | ((v >> 4) & 0x38) | ((v >> 2) & 7);
                    self.at_byte = self.read_nametable(cart, gg, self.addr_bus);
                }
                5 => self.addr_bus = self.bg_pat_addr | (u16::from(self.nt_byte) << 4) | (v >> 12),
                6 => self.vt369_fetch_tile(&cart.data, regs, wide),
                0 => self.bump_horiz(),
                _ => {}
            }
            if self.dot == 256 {
                self.bump_vert();
            }
        } else if self.dot == 257 {
            self.copy_horiz();
            let next = if pre_render { 0 } else { self.scanline + 1 };
            self.vt369_fetch_sprites(&cart.data, regs, next, wide);
        } else if pre_render && (280..=304).contains(&self.dot) {
            self.copy_vert();
        } else if self.dot == 337 || self.dot == 339 {
            self.addr_bus = self.bg_pat_addr;
        }
    }

    fn vt369_fetch_tile(&mut self, cart: &CartData, regs: &VtRegFile, wide: bool) {
        let ppu = &regs.reg2000;
        let depth = ppu[0x1C] & 3;
        let bpp8 = depth == 2;
        let tile = usize::from(self.nt_byte);
        let attr = if ppu[0x1C] & 8 != 0 {
            0
        } else {
            usize::from(self.bg_eva())
        };
        let fine_y = usize::from(self.v >> 12);
        let offset = ((attr << 12) | (tile << 4) | (fine_y << 1)) << depth;
        let (mut rows, mut width) = (1, 8);
        if wide {
            rows = 2;
            width = 16;
        }
        let start = if self.dot >= 321 {
            self.dot - 326
        } else {
            self.dot + 10
        } as usize;
        let base = if ppu[0x1E] & 1 != 0 {
            pattern_base(cart, regs, 0x20)
        } else {
            let bank = usize::from(ppu[if self.bg_pat_addr != 0 { 0x12 } else { 0x16 }]);
            relative(cart, regs) + (bank << (if ppu[0x1C] & 8 != 0 { 10 } else { 13 } + depth))
        };
        let address = base + offset * if wide { 4 } else { 1 };
        let video = self.extended.as_mut().unwrap().vt369.as_mut().unwrap();
        for row in 0..rows {
            let bytes_per_row = if bpp8 { width } else { width / 2 };
            for x in 0..width {
                video.bg[row][start * if wide { 2 } else { 1 } + x] =
                    packed_pixel(&cart.prg, address + row * bytes_per_row, x, bpp8);
            }
        }
    }

    fn vt369_fetch_sprites(&mut self, cart: &CartData, regs: &VtRegFile, y: i32, wide: bool) {
        let video = self.extended.as_mut().unwrap().vt369.as_mut().unwrap();
        video.sprites.fill([0; VT369_WIDTH]);
        if wide {
            for i in (0..video.hires_oam.len() / 8).rev() {
                let oam: [u8; 8] = video.hires_oam[i * 8..][..8].try_into().unwrap();
                let width = 4usize << ((oam[3] >> 4) & 3);
                let height = 4usize << ((oam[3] >> 2) & 3);
                let mut row = y + 1 - i32::from(oam[0]);
                if !(0..height as i32).contains(&row) {
                    continue;
                }
                let flip_y = oam[6] & 0x80 != 0;
                if flip_y {
                    row = height as i32 - 1 - row;
                }
                let tile = usize::from(u16::from_le_bytes([oam[1], oam[2]]));
                let bpp8 = oam[3] & 0x80 != 0;
                let stride = if bpp8 { width * 2 } else { width };
                let address =
                    pattern_base(cart, regs, 0x22) + (tile * height + row as usize) * stride * 2;
                for field in 0..2 {
                    let source = field ^ usize::from(flip_y);
                    let line = SpriteLine {
                        prg: &cart.prg,
                        address: address + source * stride,
                        left: i32::from(oam[7]) * 2,
                        width: width * 2,
                        bpp8,
                        flip_x: oam[6] & 0x40 != 0,
                        palette: oam[6] << 4,
                        flags: if i == 0 { SPRITE_ZERO } else { 0 },
                    };
                    line.draw(&mut video.sprites[field]);
                }
            }
            return;
        }
        let ppu = &regs.reg2000;
        let count = if ppu[0x1D] & 1 != 0 { 128 } else { 64 };
        for i in (0..count).rev() {
            let oam = |index: usize| {
                if index < 256 {
                    self.oam[index]
                } else {
                    video.oam_high[index - 256]
                }
            };
            let [sy, tile, attr, sx] = if ppu[0x1E] & 4 != 0 {
                [oam(i), oam(0x80 + i), oam(0x100 + i), oam(0x180 + i)]
            } else {
                std::array::from_fn(|byte| oam(i * 4 + byte))
            };
            let signed = ppu[0x1D] & 8 != 0;
            let x = i32::from(sx) - if signed && attr & 0x40 != 0 { 256 } else { 0 };
            let sy = i32::from(sy) - if signed && attr & 0x80 != 0 { 256 } else { 0 };
            let tall = ppu[0x1D] & 4 != 0;
            let height = if tall || self.sprite_16 { 16 } else { 8 };
            let mut row = y - 1 - sy;
            if !(0..height).contains(&row) {
                continue;
            }
            if !signed && attr & 0x80 != 0 {
                row = height - 1 - row;
            }
            let wide = ppu[0x1D] & 2 != 0;
            let bpp8 = !wide && (tall || ppu[0x1C] & 0x20 != 0);
            let mut tile = usize::from(tile) | (usize::from(attr & 0x1C) << 6);
            if ppu[0x1C] & 0x80 != 0 {
                tile &= 0xFF;
            }
            if ppu[0x1E] == 0xF && ppu[0x1D] == 0xB && ppu[0x10] & 0x10 != 0 {
                tile = (tile & 0x3F) | ((tile >> 2) & !0x3F);
            }
            let right = if self.sprite_16 {
                tile & 1 != 0
            } else {
                self.sprite_pat_addr != 0
            };
            if self.sprite_16 {
                tile &= !1;
            }
            let base = if ppu[0x1E] & 1 != 0 {
                pattern_base(cart, regs, 0x22)
            } else {
                let bank = usize::from(ppu[if right { 0x12 } else { 0x16 }]);
                relative(cart, regs)
                    + (bank
                        << ((if ppu[0x1C] & 0x80 != 0 { 10 } else { 13 }) + (ppu[0x1C] >> 4 & 3)))
            };
            let stride = if wide || bpp8 { 8 } else { 4 };
            let address = base + (tile * if tall { 16 } else { 8 } + row as usize) * stride;
            let flags = (if i == 0 { SPRITE_ZERO } else { 0 })
                | (if !signed && attr & 0x20 != 0 {
                    BEHIND_BG
                } else {
                    0
                });
            let palette = ((attr & 3) << 4) | if signed { (attr & 0x20) << 1 } else { 0 };
            SpriteLine {
                prg: &cart.prg,
                address,
                left: x,
                width: if wide { 16 } else { 8 },
                bpp8,
                flip_x: !signed && attr & 0x40 != 0,
                palette,
                flags,
            }
            .draw(&mut video.sprites[0][..256]);
        }
    }

    fn vt369_pixel(&mut self, pixel: usize, wide: bool) {
        let video = self.extended.as_mut().unwrap().vt369.as_mut().unwrap();
        video.drawing_hires |= wide;
        let mut colors = [[0; 2]; 2];
        for (row, line) in colors.iter_mut().enumerate() {
            for (column, color) in line.iter_mut().enumerate() {
                let scale = if wide { 2 } else { 1 };
                let x = pixel * scale + if wide { column } else { 0 };
                let row = if wide { row } else { 0 };
                let bg = if self.show_bg && (pixel >= 8 || self.show_bg_left8) {
                    usize::from(video.bg[row][x + usize::from(self.fine_x & 7) * scale])
                } else {
                    0
                };
                let sprite = if self.show_sprites && (pixel >= 8 || self.show_sprites_left8) {
                    video.sprites[row][x]
                } else {
                    0
                };
                if sprite & SPRITE_ZERO != 0 {
                    self.sprite_zero_hit = true;
                }
                let index =
                    if sprite != 0 && !self.hide_sprites && !(sprite & BEHIND_BG != 0 && bg != 0) {
                        usize::from(sprite & 0x1FF)
                    } else if self.hide_background {
                        0
                    } else {
                        bg
                    };
                *color = video.rgb(index);
            }
        }
        self.vt369_output(pixel, colors);
    }
}

struct SpriteLine<'a> {
    prg: &'a [u8],
    address: usize,
    left: i32,
    width: usize,
    bpp8: bool,
    flip_x: bool,
    palette: u8,
    flags: u16,
}

impl SpriteLine<'_> {
    fn draw(&self, target: &mut [u16]) {
        for x in 0..self.width {
            let pixel = self.left + x as i32;
            if !(0..target.len() as i32).contains(&pixel) {
                continue;
            }
            let source = if self.flip_x { self.width - x - 1 } else { x };
            let color = packed_pixel(self.prg, self.address, source, self.bpp8);
            if color != 0 {
                let palette = if self.bpp8 { 0 } else { self.palette };
                target[pixel as usize] = SPRITE_COLOR | self.flags | u16::from(palette | color);
            }
        }
    }
}
