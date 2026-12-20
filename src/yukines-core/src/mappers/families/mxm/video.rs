//! MXM-1 fetch pipeline. The tile index, palette and two pattern bytes
//! travel on the ordinary PPU bus, including during background prefetch.
use super::{Bank, Mxm1, GRAPHICS, RAM};
use crate::mappers::PpuBusCtx;
use crate::rom::CartData;

fn graphics(c: &CartData, ram: bool, offset: usize) -> u8 {
    let data = if ram { &c.wram } else { &c.chr };
    data[offset % data.len()]
}
fn word(data: &[u8], i: usize) -> usize {
    data.get(i..i + 2)
        .map_or(0, |b| usize::from(u16::from_be_bytes([b[0], b[1]])))
}
impl Mxm1 {
    fn observe(&mut self, a: u16, ctx: &PpuBusCtx) {
        let r = &mut self.raster;
        // The two dummy nametable reads and the next line's first fetch
        // drive the same address three times in succession.
        if (0x2000..0x3000).contains(&a) && r.last == a {
            r.repeats = r.repeats.saturating_add(1);
            if r.repeats == 2 {
                if r.started {
                    r.line = r.line.wrapping_add(1);
                    if r.line == self.regs[0x31] {
                        r.pending = true;
                        r.irq |= self.regs[0x30] & 1 != 0;
                    }
                } else {
                    r.started = true;
                    r.line = 0;
                }
            }
        } else {
            r.repeats = 0;
        }
        r.last = a;
        // The second sprite slot advances Y before the next two tiles
        // are prefetched. Both dummy reads are visible to the PPU.
        if ctx.dot == 266 && ctx.render_enabled && a >= 0x2000 {
            r.y = r.y.wrapping_add(1);
            if self.rev801 {
                r.position = r.position.wrapping_add(1);
                if r.y == 240 {
                    r.y = 0;
                }
            }
        }
        if self.regs[0x4e] == 0 {
            if let Some(y) = r.scroll.take() {
                r.y = y;
            }
        }
    }

    fn remapped(&self, a: u16) -> (u16, u8) {
        let mut y = self.raster.y;
        let mut mapped = a;
        if self.regs[0xe0] & 1 != 0 {
            if self.rev801 {
                let pos = self.raster.position;
                let i = usize::from(self.regs[0xe2] & 1) * 512 + usize::from(pos) * 2;
                let row = u16::from(self.remap[i + 1]) + u16::from(self.regs[0xe3]);
                let flip = (row / 240) ^ u16::from(self.remap[i] ^ self.regs[0xe5]);
                mapped = (mapped & !0x800) | ((flip & 1) << 11);
                y = if pos < 80 { pos } else { (row % 240) as u8 };
            } else {
                y = self.remap[usize::from(self.regs[0xe2] & 3) * 256 + usize::from(y)];
            }
            mapped = (mapped & !0x3e0) | (u16::from(y >> 3) << 5);
        }
        (mapped, y & 7)
    }
    pub(super) fn vram(&self, c: &CartData, a: u16) -> u8 {
        let i = usize::from(a & 4095);
        if a >= 0x2000 {
            if self.nt_mapped & (1 << (i >> 10)) == 0 {
                return self.nt_ram[i];
            }
            let b = self.nt.active[i >> 10];
            if self.fmv {
                return c
                    .wram
                    .get(usize::from(b.number) * 1024 + (i & 1023))
                    .copied()
                    .unwrap_or(0);
            }
            graphics(c, b.ram(), usize::from(b.number) * 1024 + (i & 1023))
        } else {
            let b = self.chr.active[usize::from(a >> 9)];
            let extra = if self.regs[0x80] & self.regs[0x81] & 2 != 0 {
                4096
            } else {
                0
            };
            graphics(c, b.ram(), usize::from(b.number) * 512 + (i & 511) + extra)
        }
    }
    pub(super) fn upload(&mut self, c: &mut CartData, a: u16, v: u8) {
        if self.fmv && a >= 0x2000 && self.regs[0x50] & RAM != 0 {
            let b = self.nt.active[usize::from(a >> 10) & 3];
            if let Some(byte) = c
                .wram
                .get_mut(usize::from(b.number) * 1024 + usize::from(a & 1023))
            {
                *byte = v;
            }
            return;
        }
        // In banked nametable mode PPUDATA has its own write address.
        let dst = if self.regs[0x50] & RAM != 0 {
            (usize::from(self.word(0x92)) << 16) | usize::from(a)
        } else if a >= 0x2000 {
            self.nt_ram[usize::from(a & 4095)] = v;
            return;
        } else {
            let b = self.chr.active[usize::from(a >> 9)];
            if !b.ram() {
                return;
            }
            (usize::from(b.number) * 512 + usize::from(a & 511)) % c.wram.len()
        };
        if let Some(p) = c.wram.get_mut(dst) {
            *p = v;
        }
    }
    fn second_set(&self) -> bool {
        self.regs[0x80] & self.regs[0x81] & 1 != 0
    }
    fn descriptor(&self) -> (Bank, usize) {
        let tile = usize::from(self.raster.tile);
        let b = self.desc.staged[tile >> 10];
        (b, usize::from(b.number) * 2048 + 2 * (tile & 1023))
    }
    fn palette(&self, c: &CartData) -> u8 {
        let (b, base) = self.descriptor();
        let y = usize::from(self.raster.row);
        let (i, shift) = match self.regs[0x40] & 3 {
            2 => (base + 2048 + y / 4, 6 - 2 * (y & 3)),
            mode => (
                base + if mode == 1 { y * 2048 } else { 0 },
                if self.second_set() { 4 } else { 6 },
            ),
        };
        ((graphics(c, b.ram(), i) >> shift) & 3) * 0x55
    }
    fn pattern(&self, c: &CartData, a: u16) -> u8 {
        let (b, mut i) = self.descriptor();
        let mode = self.regs[0x40] & 3;
        if self.rev801 && mode == 1 {
            i += usize::from(self.raster.row) * 2048;
        }
        let mask = match (self.rev801, mode) {
            (true, 3) => 255,
            (true, _) => 2047,
            _ => 4095,
        };
        let mut bank = usize::from(u16::from_be_bytes([
            graphics(c, b.ram(), i),
            graphics(c, b.ram(), i + 1),
        ])) & mask;
        if self.regs[0x80] & 1 != 0 {
            bank = bank * 2 + usize::from(self.second_set());
        }
        if self.rev801 {
            bank &= 2047;
        }
        let mut offset = usize::from(a & 4095);
        if self.regs[0xe0] & 1 != 0 {
            offset = (offset & !7) | usize::from(self.raster.row);
        }
        graphics(c, b.flags & GRAPHICS != 0, bank * 4096 + offset)
    }

    // Metatile mode supplies all three bytes from a row ID. IDs in the
    // last quarter select a frame sequence, resolved once per fetch.
    fn metatile(&self, ram: &[u8]) -> [u8; 3] {
        let tile = usize::from(self.raster.tile);
        let base = match self.regs[0xd1 + (tile >> 10)] {
            n @ 0..=1 => 0xb8000 + usize::from(n) * 0x4000,
            n @ 2..=8 => 0xe4000 + usize::from(n - 2) * 0x4000,
            _ => 0xba800,
        };
        let cell = (tile & 0x3e0) * 8 + usize::from(self.raster.row) * 32 + (tile & 31);
        let mut id = word(ram, base + cell * 2);
        if id >= 0xc000 {
            let stride = 8 << (self.regs[0xd5] & 3);
            let frame = (id & 0x3fff) * stride + usize::from(self.regs[0xd6]);
            id = word(ram, 0xc0000 + 2 * frame);
        }
        let set = usize::from(self.second_set());
        let p = 0x80000 + 4 * id + 2 * set;
        let shift = 6 - 4 * (id & 1) - 2 * set;
        let read = |i: usize| ram.get(i).copied().unwrap_or(0);
        [
            ((read(0xb0000 + id / 2) >> shift) & 3) * 0x55,
            read(p),
            read(p + 1),
        ]
    }
    pub(super) fn fetch(&mut self, c: &CartData, a: u16, ctx: &PpuBusCtx) -> u8 {
        if self.fmv {
            return self.stream_fetch(c, a, ctx.bg_fetch && !ctx.display_only);
        }
        if !ctx.display_only {
            self.observe(a, ctx);
        }
        if self.regs[0x82] != 0 {
            return 0;
        }
        if ctx.sprite_fetch || (ctx.render_enabled && !ctx.bg_fetch) || ctx.display_only {
            return self.vram(c, a);
        }
        let meta = self.regs[0xd0] & 1 != 0;
        let ext = self.regs[0x40] & RAM != 0;
        if a >= 0x2000 && a & 1023 < 960 {
            let (mapped, y) = self.remapped(a);
            self.raster.tile = mapped & 4095;
            self.raster.row = y;
            if meta {
                self.raster.planes = self.metatile(&c.wram);
                return 0;
            }
            return self.vram(c, mapped);
        }
        if meta {
            return self.raster.planes[if a >= 0x2000 {
                0
            } else {
                1 + usize::from(a & 8 != 0)
            }];
        }
        if ext {
            if a >= 0x2000 && (self.rev801 || self.regs[0x40] & 3 != 3) {
                return self.palette(c);
            }
            return self.pattern(c, a);
        }
        self.vram(c, a)
    }
}
