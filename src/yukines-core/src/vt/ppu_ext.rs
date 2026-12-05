//! OneBus PPU register, pattern-bus, and extended pixel layout.

use crate::mappers::PpuBusCtx;
use crate::rom::ConsoleKind;
use crate::vt::{VtCapabilities, VtChrAccess};

pub(crate) fn register_address(kind: ConsoleKind, addr: u16) -> u16 {
    // The compatibility alias on A6 ends with VT09. VT32 retains that bit.
    if matches!(
        kind,
        ConsoleKind::Vt02 | ConsoleKind::Vt03 | ConsoleKind::Vt09
    ) && (0x2048..=0x20FF).contains(&addr)
    {
        addr & !0x40
    } else {
        addr
    }
}

use super::VtRegFile;
use crate::error::EmuResult;
use crate::savestate::{StateReader, StateWriter};

pub(crate) const PIX16EN: u8 = 0x01;
pub(crate) const BK16EN: u8 = 0x02;
pub(crate) const SP16EN: u8 = 0x04;
pub(crate) const SPEXTEN: u8 = 0x08;
pub(crate) const BKEXTEN: u8 = 0x10;
pub(crate) const SPOPEN: u8 = 0x20;
const V16BEN: u8 = 0x40;
pub(crate) const COLCOMP: u8 = 0x80;

pub(crate) fn pattern_context(
    kind: ConsoleKind,
    ctx: &mut PpuBusCtx,
    regs: &VtRegFile,
    access: VtChrAccess,
    eva: u8,
    plane_hi: bool,
) {
    debug_assert!(VtCapabilities::for_console(kind).onebus_ppu);
    ctx.vt_access = access;
    if VtCapabilities::for_console(kind).bpp4_ext_palette {
        let banks = regs.reg2000[0x18];
        ctx.vt_eva = match access {
            VtChrAccess::Cpu2007 => banks & 7,
            VtChrAccess::Bg => eva | ((banks >> 1) & 4),
            VtChrAccess::Sprite => eva,
        };
        ctx.vt_plane_hi = plane_hi;
        ctx.vt_v16b_en = regs.reg2000[0x10] & V16BEN != 0
            || kind == ConsoleKind::Vt09 && regs.reg4100[0x2B] == 0x61;
    }
}

pub(crate) fn wide_sprite(mode: u8, attr: u8) -> bool {
    // L955 only considers PIX16EN. RunSkip:L1321
    // also considers SPOPEN and EVA bit 2. Use the latter for every sprite
    // at fetch time, so displayed width and sprite 0 hit agree.
    let eva = (attr >> 2) & 7;
    mode & SP16EN != 0 && (mode & PIX16EN != 0 || mode & SPOPEN != 0 && eva & 4 != 0)
}

pub(crate) fn pixel_bits(lo: u16, hi: u16, bit: u8) -> u8 {
    (((hi >> bit) as u8 & 1) << 1) | ((lo >> bit) as u8 & 1)
}

pub(crate) struct ExtendedPpu {
    pub vt03_colors: &'static [u32; 4096],
    pub remove_blueish_cast: bool,
    pub vt369: Option<Box<Vt369Video>>,
    pub palette: [u8; 256],
    pub bg_fetch: [u8; 2],
    pub bg_shift: [u16; 2],
    pub sprite_planes: [[u8; 2]; 8],
    pub sprite_wide: [u8; 8],
    pub unlimited_planes: [[u8; 2]; 64],
    pub unlimited_wide: [u8; 64],
}

pub(crate) const VT369_WIDTH: usize = 512;
pub(crate) const VT369_HEIGHT: usize = 480;

pub(crate) struct Vt369Video {
    pub palette: [u8; 1024],
    pub oam_high: [u8; 256],
    pub hires_oam: [u8; 512],
    pub oam_address_high: bool,
    pub bg: [[u8; 544]; 2],
    // Color index with priority and sprite-zero bits above the nine-bit index.
    pub sprites: [[u16; VT369_WIDTH]; 2],
    pub working: Box<[u32]>,
    pub published: Box<[u32]>,
    pub drawing_hires: bool,
    pub frame_hires: bool,
}

impl Default for Vt369Video {
    fn default() -> Self {
        Self {
            palette: [0; 1024],
            oam_high: [0; 256],
            hires_oam: [0; 512],
            oam_address_high: false,
            bg: [[0; 544]; 2],
            sprites: [[0; VT369_WIDTH]; 2],
            working: vec![0xFF00_0000; VT369_WIDTH * VT369_HEIGHT].into_boxed_slice(),
            published: vec![0xFF00_0000; VT369_WIDTH * VT369_HEIGHT].into_boxed_slice(),
            drawing_hires: false,
            frame_hires: false,
        }
    }
}

impl Vt369Video {
    pub fn rgb(&self, index: usize) -> u32 {
        let word = u16::from_le_bytes([self.palette[index * 2], self.palette[index * 2 + 1]]);
        super::palette::vt369_colors()[usize::from(word & 0x7FFF)]
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.palette);
        w.write_bytes(&self.oam_high);
        w.write_bytes(&self.hires_oam);
        w.write_bool(self.oam_address_high);
        w.write_bool(self.drawing_hires);
        w.write_bool(self.frame_hires);
        for row in &self.bg {
            w.write_bytes(row);
        }
        for pixel in self.sprites.iter().flatten() {
            w.write_u16(*pixel);
        }
        for frame in [&self.working, &self.published] {
            for &pixel in frame.iter() {
                w.write_u32(pixel);
            }
        }
    }

    pub fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.palette)?;
        r.read_into(&mut self.oam_high)?;
        r.read_into(&mut self.hires_oam)?;
        self.oam_address_high = r.read_bool()?;
        self.drawing_hires = r.read_bool()?;
        self.frame_hires = r.read_bool()?;
        for row in &mut self.bg {
            r.read_into(row)?;
        }
        for pixel in self.sprites.iter_mut().flatten() {
            *pixel = r.read_u16()?;
        }
        for frame in [&mut self.working, &mut self.published] {
            for pixel in frame.iter_mut() {
                *pixel = r.read_u32()?;
            }
        }
        Ok(())
    }
}

impl Default for ExtendedPpu {
    fn default() -> Self {
        Self {
            vt03_colors: super::palette::vt03_color_table(Default::default(), 0),
            remove_blueish_cast: true,
            vt369: None,
            palette: [0; 256],
            bg_fetch: [0; 2],
            bg_shift: [0; 2],
            sprite_planes: [[0; 2]; 8],
            sprite_wide: [0; 8],
            unlimited_planes: [[0; 2]; 64],
            unlimited_wide: [0; 64],
        }
    }
}

impl ExtendedPpu {
    pub fn write_palette(&mut self, index: u8, value: u8) {
        self.palette[usize::from(index)] = value;
        if index & 0x63 == 0 {
            self.palette[usize::from(index ^ 0x10)] = value;
        }
    }

    pub fn save(&self, w: &mut StateWriter, unlimited_count: usize) {
        w.write_bytes(&self.palette);
        w.write_bytes(&self.bg_fetch);
        for shift in self.bg_shift {
            w.write_u16(shift);
        }
        w.write_bytes(&self.sprite_wide);
        for planes in &self.sprite_planes {
            w.write_bytes(planes);
        }
        w.write_bytes(&self.unlimited_wide[..unlimited_count]);
        for planes in &self.unlimited_planes[..unlimited_count] {
            w.write_bytes(planes);
        }
    }

    pub fn load(&mut self, r: &mut StateReader<'_>, unlimited_count: usize) -> EmuResult<()> {
        r.read_into(&mut self.palette)?;
        r.read_into(&mut self.bg_fetch)?;
        for shift in &mut self.bg_shift {
            *shift = r.read_u16()?;
        }
        r.read_into(&mut self.sprite_wide)?;
        for planes in &mut self.sprite_planes {
            r.read_into(planes)?;
        }
        r.read_into(&mut self.unlimited_wide[..unlimited_count])?;
        for planes in &mut self.unlimited_planes[..unlimited_count] {
            r.read_into(planes)?;
        }
        Ok(())
    }
}
