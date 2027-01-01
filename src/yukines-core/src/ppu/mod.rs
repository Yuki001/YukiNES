//! PPU: 2C02 dot-accurate renderer.
//!
//! The PPU owns its VRAM/OAM/palette state and receives cartridge access per step.
//! `nmi_asserted`/`sprite_fetch`/`sprite_16` (as the real chip owns its /NMI
//! pin and sprite fetch state) and receives `&mut Cartridge` plus an optional
//! Game Genie BIOS per call. Mapper accesses go through a stack `PpuBusCtx`.

pub mod composite;
pub mod palette;
mod shutter;
pub(crate) mod um6578;
mod vt369;

pub use composite::{CompositeDecoder, CompositeVideoMode, COMPOSITE_HEIGHT, COMPOSITE_WIDTH};
pub use palette::{Palette, VideoColorSettings, FULL_PALETTE_LEN, FULL_PAL_FILE_LEN};

use crate::vt::{
    palette::{vt03_color_table, vt32_colors, Vt03PaletteStyle, VT01_STN},
    ppu_ext::{self, ExtendedPpu, BK16EN, BKEXTEN, COLCOMP, SP16EN},
    VtChrAccess, VtRegFile,
};

static VT32_COLORS: std::sync::LazyLock<[u32; 4096]> =
    std::sync::LazyLock::new(|| vt32_colors(false));
static VT32_CORRECTED_COLORS: std::sync::LazyLock<[u32; 4096]> =
    std::sync::LazyLock::new(|| vt32_colors(true));

/// Nametable mirroring mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mirroring {
    #[default]
    Horizontal,
    Vertical,
    SingleLow,
    SingleHigh,
    FourScreen,
}

impl Mirroring {
    /// Mirroring selected by the iNES header flag.
    pub fn from_ines_flag(flag: u8) -> Mirroring {
        if flag & 0x08 != 0 {
            Mirroring::FourScreen
        } else if flag & 0x01 != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        }
    }

    /// True when the board exposes four independent nametables.
    #[inline]
    pub fn is_four_screen(self) -> bool {
        matches!(self, Mirroring::FourScreen)
    }

    /// Physical CIRAM index for a nametable offset (`$2000-$3EFF`).
    #[inline]
    pub fn ciram_index(self, addr: u16) -> usize {
        let addr = addr & 0x0FFF;
        match self {
            Mirroring::Vertical => (addr & 0x07FF) as usize,
            Mirroring::Horizontal => (((addr >> 1) & 0x0400) | (addr & 0x03FF)) as usize,
            Mirroring::SingleLow => (addr & 0x03FF) as usize,
            Mirroring::SingleHigh => (0x0400 | (addr & 0x03FF)) as usize,
            Mirroring::FourScreen => addr as usize,
        }
    }
}

use crate::error::EmuResult;
use crate::machine::Machine;
use crate::mappers::PpuBusCtx;
use crate::rom::{Cartridge, GameGenieBios, RomQuirk};
use crate::savestate::{StateReader, StateWriter};

/// Framebuffer width in pixels.
pub const FB_WIDTH: usize = 256;
/// Framebuffer height in pixels.
pub const FB_HEIGHT: usize = 240;

/// Deterministic hardware-observed power-on state
/// for blargg's legacy `power_up_palette` ROM. Real consoles vary.
const POWER_ON_PALETTE: [u8; 32] = [
    0x09, 0x01, 0x00, 0x01, 0x00, 0x02, 0x02, 0x0D, 0x08, 0x10, 0x08, 0x24, 0x00, 0x00, 0x04, 0x2C,
    0x09, 0x01, 0x34, 0x03, 0x00, 0x04, 0x00, 0x14, 0x08, 0x3A, 0x00, 0x02, 0x00, 0x20, 0x2C, 0x08,
];

/// 2C02 Picture Processing Unit.
pub struct Ppu {
    // ---- registers ----
    nmi_on_vblank: bool,
    increment32: bool,
    sprite_pat_addr: u16,
    bg_pat_addr: u16,
    sprite_size8: bool,

    grayscale_color_mask: u8,
    show_bg_left8: bool,
    show_sprites_left8: bool,
    show_bg: bool,
    show_sprites: bool,
    tint_bits: u8,
    bg_clip: i32,
    sprite_clip: i32,
    /// Dots remaining until background reloads resume after forced blank.
    render_start_delay: i32,

    in_vblank: bool,
    sprite_zero_hit: bool,
    sprite_overflow: bool,
    vblank_just_cleared: bool,
    /// `$2002` samples sprite flags near the end of the CPU read cycle.
    sprite_zero_hit_delayed: bool,
    sprite_overflow_delayed: bool,
    /// Primary OAM address register.
    pub oam_addr: u8,
    /// Primary OAM.
    pub oam: [u8; 256],
    secondary_oam: [u8; 32],
    oam_data: u8,
    oam_data_delayed: u8,

    // ---- loopy registers ----
    v: u16,
    t: u16,
    fine_x: u8,
    w: bool,
    pending_v_update: i32,

    read_buffer: u8,
    ppu_bus_data: u8,
    pending2007_read: i32,
    read2007_cooldown: i32,
    ale_read_collision_pending: bool,
    ppu_open_bus: u8,
    open_bus_stamp: [i64; 8],

    // ---- timing ----
    /// Current scanline (`0..PreRenderScanline`).
    pub scanline: i32,
    /// Current dot within the scanline.
    pub dot: i32,
    pub odd_frame: bool,
    skip_at_frame_end: bool,
    pub frame_count: i64,
    pub frame_complete: bool,

    // ---- background pipeline ----
    nt_byte: u8,
    at_byte: u8,
    bg_lo: u8,
    bg_hi: u8,
    bg_shift_lo: u16,
    bg_shift_hi: u16,
    at_shift_lo: u8,
    at_shift_hi: u8,
    at_latch_lo: u8,
    at_latch_hi: u8,

    // ---- sprite units ----
    sprite_x: [u8; 8],
    sprite_attribs: [u8; 8],
    sprite_pat_lo: [u8; 8],
    sprite_pat_hi: [u8; 8],
    s0_on_cur_scanline: bool,
    s0_on_next_scanline: bool,
    sprite_y: u8,
    sprite_index: u8,
    sprite_in_range: bool,

    // ---- OAM corruption ----
    oam_corruption_pending: bool,
    oam_corruption_delay: i32,
    oam_corruption_index: u8,

    // ---- sprite evaluation state ----
    copy_sprite_signal: i32,
    oam_addr_overflow: bool,
    sec_oam_addr_overflow: bool,
    overflow_detection: bool,
    sec_oam_addr: u8,

    // ---- memory ----
    vram: Box<[u8; 4096]>,
    palette_ram: [u8; 32],

    /// PPU address bus, snooped by mappers (MMC3 A12 timing).
    addr_bus: u16,

    /// ARGB8888 framebuffer (`0xAARRGGBB`).
    pub framebuffer: Box<[u32; FB_WIDTH * FB_HEIGHT]>,
    /// Raw 9-bit PPU output (`color_index | (emphasis << 6)`) for composite
    /// NTSC/PAL waveform synthesis.
    pub raw_pixels: Box<[u16; FB_WIDTH * FB_HEIGHT]>,
    /// True once a complete standard visible frame (`(0,0)..=(255,239)`) has
    /// been written to `raw_pixels` and still corresponds to `framebuffer`.
    pub(crate) has_raw_frame: bool,
    /// True once the current frame began writing standard `raw_pixels` at `(0,0)`.
    pub(crate) raw_frame_building: bool,
    /// Subcarrier phase (0..12) at the start of the current frame.
    pub composite_phase: u8,
    /// Subcarrier phase at the start of the previous frame.
    pub prev_composite_phase: u8,

    /// Debug/display overrides: suppress background/sprite pixel output without
    /// affecting timing or sprite-0 hit evaluation.
    pub hide_background: bool,
    pub hide_sprites: bool,

    /// Allow more than 8 sprites per scanline (display-time extension;
    /// hardware sprite evaluation, overflow flag and sprite-0 hit stay intact).
    pub unlimited_sprites: bool,
    /// Keep hardware-only lines when the game uses sprites as a mask.
    pub adaptive_sprite_limit: bool,
    ext_pat_lo: [u8; 64],
    ext_pat_hi: [u8; 64],
    ext_attr: [u8; 64],
    ext_x: [i32; 64],
    ext_count: usize,
    ext_scanline: i32,

    /// Machine region/timing.
    pub machine: Machine,

    /// PPU overclock: extra idle scanlines inserted before VBlank / NMI
    /// (reduces in-game CPU slowdown without altering audio pitch).
    pub overclock_before_nmi: i32,
    /// PPU overclock: extra idle vblank scanlines inserted after NMI, before
    /// the pre-render line.
    pub overclock_extra_lines: i32,
    /// Latched `(before_nmi, after_nmi)` for the current frame once scanline
    /// execution crosses line 240, preventing mid-frame VBlank/pre-render skips
    /// or duplicate/missed NMI when settings change dynamically.
    active_overclock: Option<(i32, i32)>,

    /// `/NMI` output pin state (owned here, sampled by the CPU).
    pub nmi_asserted: bool,
    /// True while fetching background nametable/attribute/pattern data.
    pub bg_fetch: bool,
    /// True while fetching sprite pattern data (MMC5 page select).
    pub sprite_fetch: bool,
    /// True while fetching 8x16 sprite patterns (MMC5 page select).
    pub sprite_16: bool,

    /// Active master palette (64 base colors + full 512-color emphasis table).
    pub palette: Palette,
    color_settings: VideoColorSettings,
    color_neutral: bool,
    adjusted_palette: [u32; FULL_PALETTE_LEN],
    adjusted_palette_source: Palette,
    adjusted_vs_rgb: [u32; FULL_PALETTE_LEN],
    stn_lcd: bool,
    extended: Option<Box<ExtendedPpu>>,
    pub(crate) shutter: Option<Box<shutter::Shutter>>,
    pub(crate) um6578: Option<Box<um6578::Video>>,
}

impl Ppu {
    /// Creates a PPU in power-on state.
    pub fn new(machine: Machine) -> Self {
        let mut palette_ram = [0u8; 32];
        palette_ram.copy_from_slice(&POWER_ON_PALETTE);
        let mut ppu = Ppu {
            nmi_on_vblank: false,
            increment32: false,
            sprite_pat_addr: 0,
            bg_pat_addr: 0,
            sprite_size8: true,
            grayscale_color_mask: 0x3F,
            show_bg_left8: false,
            show_sprites_left8: false,
            show_bg: false,
            show_sprites: false,
            tint_bits: 0,
            bg_clip: 256,
            sprite_clip: 256,
            render_start_delay: 0,
            in_vblank: false,
            sprite_zero_hit: false,
            sprite_overflow: false,
            vblank_just_cleared: false,
            sprite_zero_hit_delayed: false,
            sprite_overflow_delayed: false,
            oam_addr: 0,
            oam: [0u8; 256],
            secondary_oam: [0u8; 32],
            oam_data: 0,
            oam_data_delayed: 0,
            v: 0,
            t: 0,
            fine_x: 0,
            w: false,
            pending_v_update: 0,
            read_buffer: 0,
            ppu_bus_data: 0,
            pending2007_read: 0,
            read2007_cooldown: 0,
            ale_read_collision_pending: false,
            ppu_open_bus: 0,
            open_bus_stamp: [0; 8],
            scanline: 0,
            dot: 0,
            odd_frame: false,
            skip_at_frame_end: false,
            frame_count: 0,
            frame_complete: false,
            nt_byte: 0,
            at_byte: 0,
            bg_lo: 0,
            bg_hi: 0,
            bg_shift_lo: 0,
            bg_shift_hi: 0,
            at_shift_lo: 0,
            at_shift_hi: 0,
            at_latch_lo: 0,
            at_latch_hi: 0,
            sprite_x: [0; 8],
            sprite_attribs: [0; 8],
            sprite_pat_lo: [0; 8],
            sprite_pat_hi: [0; 8],
            s0_on_cur_scanline: false,
            s0_on_next_scanline: false,
            sprite_y: 0,
            sprite_index: 0,
            sprite_in_range: false,
            oam_corruption_pending: false,
            oam_corruption_delay: 0,
            oam_corruption_index: 0,
            copy_sprite_signal: 0,
            oam_addr_overflow: false,
            sec_oam_addr_overflow: false,
            overflow_detection: false,
            sec_oam_addr: 0,
            vram: Box::new([0u8; 4096]),
            palette_ram,
            addr_bus: 0,
            framebuffer: Box::new([0u32; FB_WIDTH * FB_HEIGHT]),
            raw_pixels: Box::new([0u16; FB_WIDTH * FB_HEIGHT]),
            has_raw_frame: false,
            raw_frame_building: false,
            composite_phase: 0,
            prev_composite_phase: 0,
            hide_background: false,
            hide_sprites: false,
            unlimited_sprites: false,
            adaptive_sprite_limit: false,
            ext_pat_lo: [0; 64],
            ext_pat_hi: [0; 64],
            ext_attr: [0; 64],
            ext_x: [0; 64],
            ext_count: 0,
            ext_scanline: -1,
            machine,
            overclock_before_nmi: 0,
            overclock_extra_lines: 0,
            active_overclock: None,
            nmi_asserted: false,
            bg_fetch: false,
            sprite_fetch: false,
            sprite_16: false,
            palette: Palette::default(),
            color_settings: VideoColorSettings::default(),
            color_neutral: VideoColorSettings::default().is_color_neutral(),
            adjusted_palette: VideoColorSettings::default().build_adjusted_lut(&Palette::default()),
            adjusted_palette_source: Palette::default(),
            adjusted_vs_rgb: VideoColorSettings::default().build_adjusted_vs_rgb(),
            stn_lcd: false,
            extended: None,
            um6578: None,
            shutter: None,
        };
        ppu.apply_mask(0);
        ppu
    }

    /// Selects the VT01 hardware palette when the machine is powered on.
    pub(crate) fn use_stn_palette(&mut self) {
        self.palette = Palette::from_colors(VT01_STN);
        self.stn_lcd = true;
        self.rebuild_adjusted_palettes();
    }

    /// Applies a host palette to a PPU with composite color output.
    pub fn set_palette(&mut self, palette: Palette) {
        if !self.stn_lcd {
            self.palette = palette;
            // Replays reapply the host palette. Compare the LUT source, since
            // callers can also change the public palette directly. Color
            // settings rebuild both tables independently when they change.
            if self.adjusted_palette_source != palette {
                self.rebuild_adjusted_palettes();
            }
        }
    }

    /// Returns the active picture-color tuning parameters.
    pub fn color_settings(&self) -> VideoColorSettings {
        self.color_settings
    }

    /// Applies picture-color tuning parameters and rebuilds the 512-entry LUTs.
    pub fn set_color_settings(&mut self, settings: VideoColorSettings) {
        let clamped = settings.clamped();
        if self.color_settings != clamped {
            self.color_settings = clamped;
            self.color_neutral = clamped.is_color_neutral();
            self.rebuild_adjusted_palettes();
        }
    }

    fn rebuild_adjusted_palettes(&mut self) {
        self.adjusted_palette = self.color_settings.build_adjusted_lut(&self.palette);
        self.adjusted_palette_source = self.palette;
        self.adjusted_vs_rgb = self.color_settings.build_adjusted_vs_rgb();
    }

    /// Rebuilds the adjusted palette LUT if the public `palette` field was
    /// mutated directly while non-neutral picture settings are active.
    // Keep the 512-entry LUT rebuild and its stack space out of the
    // per-dot loop. Direct palette edits are still sampled at dot zero.
    #[inline(never)]
    pub(crate) fn sync_adjusted_palette(&mut self) {
        if !self.color_neutral && self.adjusted_palette_source != self.palette {
            self.adjusted_palette = self.color_settings.build_adjusted_lut(&self.palette);
            self.adjusted_palette_source = self.palette;
        }
    }

    #[inline]
    pub(crate) fn needs_palette_sync(&self) -> bool {
        !self.color_neutral && self.adjusted_palette_source != self.palette
    }

    #[inline]
    pub(super) fn lookup_adjusted(&self, color_index: u8, tint_bits: u8) -> u32 {
        if self.color_neutral {
            self.palette.lookup(color_index, tint_bits)
        } else {
            let idx = ((usize::from(tint_bits & 0x07)) << 6) | usize::from(color_index & 0x3F);
            self.adjusted_palette[idx]
        }
    }

    #[inline]
    fn lookup_vs_adjusted(&self, color_index: u8, tint_bits: u8, ppu_model: u8) -> u32 {
        let idx = ((usize::from(tint_bits & 0x07)) << 6)
            | palette::vs_color_index(color_index, ppu_model);
        self.adjusted_vs_rgb[idx]
    }

    /// Recomputes `framebuffer` from the last rendered `raw_pixels` using the
    /// active palette and color settings, allowing paused frames to update live.
    pub fn recolor_from_raw(&mut self, console_type: u8, is_playchoice: bool, vs_ppu_model: u8) {
        if !self.has_raw_frame
            || self.shutter.is_some()
            || self.extended.is_some()
            || self.vt369_video().is_some()
        {
            return;
        }
        self.sync_adjusted_palette();
        let vs_lut = &self.adjusted_vs_rgb;
        if is_playchoice {
            for (dst, &raw) in self.framebuffer.iter_mut().zip(self.raw_pixels.iter()) {
                let color = (raw & 0x3F) as u8;
                let tint = ((raw >> 6) & 0x07) as u8;
                let idx = ((usize::from(tint & 0x07)) << 6) | palette::vs_color_index(color, 0);
                *dst = vs_lut[idx];
            }
        } else if console_type == 1 {
            for (dst, &raw) in self.framebuffer.iter_mut().zip(self.raw_pixels.iter()) {
                let color = (raw & 0x3F) as u8;
                let tint = ((raw >> 6) & 0x07) as u8;
                let idx =
                    ((usize::from(tint & 0x07)) << 6) | palette::vs_color_index(color, vs_ppu_model);
                *dst = vs_lut[idx];
            }
        } else if self.color_neutral {
            let full = self.palette.full_colors();
            for (dst, &raw) in self.framebuffer.iter_mut().zip(self.raw_pixels.iter()) {
                *dst = 0xFF00_0000 | full[(raw & 0x1FF) as usize];
            }
        } else {
            for (dst, &raw) in self.framebuffer.iter_mut().zip(self.raw_pixels.iter()) {
                let idx = (raw & 0x1FF) as usize;
                *dst = self.adjusted_palette[idx];
            }
        }
    }

    pub(crate) fn enable_extended_palette(&mut self) {
        self.extended = Some(Box::default());
    }

    pub(crate) fn set_vt03_palette_style(&mut self, style: Vt03PaletteStyle, submapper: u8) {
        if let Some(ext) = self.extended.as_deref_mut() {
            ext.vt03_colors = vt03_color_table(style, submapper);
        }
    }

    /// Selects the optional VT32 RGB444 red-channel correction.
    pub fn set_vt32_remove_blueish_cast(&mut self, enabled: bool) {
        if let Some(ext) = self.extended.as_deref_mut() {
            ext.remove_blueish_cast = enabled;
        }
    }

    pub(crate) fn vt32_remove_blueish_cast(&self) -> bool {
        self.extended.as_deref().is_some_and(|ext| ext.remove_blueish_cast)
    }

    /// True when background or sprite rendering is enabled.
    #[inline]
    pub fn render_enabled(&self) -> bool {
        self.show_bg || self.show_sprites
    }

    /// Maximum supported extra overclock scanlines per phase.
    pub const MAX_OVERCLOCK_LINES: i32 = 1000;

    #[inline]
    fn base_vblank_scanline(&self) -> i32 {
        if self.machine == Machine::Dendy {
            291
        } else {
            241
        }
    }

    #[inline]
    fn base_pre_render_scanline(&self) -> i32 {
        if self.machine == Machine::Ntsc {
            261
        } else {
            311
        }
    }

    #[inline]
    fn effective_overclock(&self) -> (i32, i32) {
        self.active_overclock.unwrap_or((
            self.overclock_before_nmi.clamp(0, Self::MAX_OVERCLOCK_LINES),
            self.overclock_extra_lines.clamp(0, Self::MAX_OVERCLOCK_LINES),
        ))
    }

    /// Pre-render scanline: 261 NTSC, 311 PAL/Dendy (+ BeforeNmi + AfterNmi overclock).
    #[inline]
    pub fn pre_render_scanline(&self) -> i32 {
        let (before, after) = self.effective_overclock();
        self.base_pre_render_scanline() + before + after
    }

    /// True while inside extra overclock scanlines (either before NMI or after NMI).
    #[inline]
    pub fn is_overclock_scanline(&self) -> bool {
        let (before, after) = self.effective_overclock();
        let base_vbl = self.base_vblank_scanline();
        let in_before =
            before > 0 && self.scanline >= base_vbl && self.scanline < base_vbl + before;
        let after_start = self.base_pre_render_scanline() + before;
        let in_after =
            after > 0 && self.scanline >= after_start && self.scanline < after_start + after;
        in_before || in_after
    }

    /// True on the pre-render scanline.
    #[inline]
    pub fn is_pre_render_line(&self) -> bool {
        self.scanline == self.pre_render_scanline()
    }

    /// Vblank NMI scanline: 241 NTSC/PAL, 291 Dendy (+ BeforeNmi overclock).
    #[inline]
    pub fn vblank_scanline(&self) -> i32 {
        let (before, _) = self.effective_overclock();
        self.base_vblank_scanline() + before
    }

    #[inline]
    fn open_bus_decay_frames(&self) -> i64 {
        if self.machine == Machine::Ntsc {
            37
        } else {
            30
        }
    }

    fn refresh_open_bus(&mut self, value: u8, refresh_mask: u8) {
        self.ppu_open_bus = value;
        for b in 0..8 {
            if (refresh_mask & (1 << b)) != 0 {
                self.open_bus_stamp[b] = self.frame_count;
            }
        }
    }

    fn decayed_open_bus(&mut self) -> u8 {
        for b in 0..8 {
            if self.frame_count - self.open_bus_stamp[b] > self.open_bus_decay_frames() {
                self.ppu_open_bus &= !(1 << b);
            }
        }
        self.ppu_open_bus
    }

    /// Release /RESET at the start of a new field. Keep the host frame
    /// counter, current VRAM address, palette, VRAM and primary OAM.
    pub fn soft_reset(&mut self) {
        self.nmi_on_vblank = false;
        self.increment32 = false;
        self.sprite_pat_addr = 0;
        self.bg_pat_addr = 0;
        self.sprite_size8 = true;
        self.sprite_16 = false;
        self.apply_mask(0);
        self.scanline = 0;
        self.dot = 0;
        self.active_overclock = None;
        self.odd_frame = false;
        self.skip_at_frame_end = false;
        self.frame_complete = false;
        self.t = 0;
        self.fine_x = 0;
        self.pending_v_update = 0;
        self.read2007_cooldown = 0;
        self.pending2007_read = 0;
        self.ale_read_collision_pending = false;
        self.read_buffer = 0;
        self.ppu_bus_data = 0;
        self.ppu_open_bus = 0;
        self.open_bus_stamp.fill(self.frame_count);
        self.addr_bus = 0;
        self.render_start_delay = 0;
        self.bg_fetch = false;
        self.sprite_fetch = false;
        self.bg_shift_lo = 0;
        self.bg_shift_hi = 0;
        self.at_shift_lo = 0;
        self.at_shift_hi = 0;
        self.at_latch_lo = 0;
        self.at_latch_hi = 0;
        self.oam_addr = 0;
        self.sec_oam_addr = 0;
        self.sec_oam_addr_overflow = false;
        self.s0_on_cur_scanline = false;
        self.s0_on_next_scanline = false;
        self.oam_corruption_pending = false;
        self.oam_corruption_delay = 0;
        self.copy_sprite_signal = 0;
        self.sprite_in_range = false;
        self.sprite_pat_lo.fill(0);
        self.sprite_pat_hi.fill(0);
        self.ext_scanline = -1;
        self.ext_count = 0;
        self.in_vblank = false;
        self.sprite_zero_hit = false;
        self.sprite_overflow = false;
        self.sprite_zero_hit_delayed = false;
        self.sprite_overflow_delayed = false;
        self.vblank_just_cleared = false;
        self.w = false;
        self.nmi_asserted = false;
    }

    /// Each DMA PUT goes through OAMDATA. A transfer that runs past
    /// vblank must respect rendering even if it began with OAM writable.
    pub fn oam_dma_write(&mut self, value: u8) {
        self.write_oam_data::<false>(value);
    }

    fn write_oam_data<const VT: bool>(&mut self, mut value: u8) {
        if self.render_enabled()
            && (self.scanline < 240 || self.scanline == self.pre_render_scanline())
        {
            // Sprite evaluation owns OAM. The write still bumps its address.
            self.oam_addr = if VT {
                (self.oam_addr.wrapping_add(1) & !3) | (self.oam_addr & 3)
            } else {
                self.oam_addr.wrapping_add(4) & 0xFC
            };
            return;
        }
        if !VT && (self.oam_addr & 3) == 2 {
            value &= 0xE3;
        }
        self.oam[self.oam_addr as usize] = value;
        self.oam_addr = self.oam_addr.wrapping_add(1);
    }

    #[inline]
    fn bus_ctx(&self) -> PpuBusCtx {
        PpuBusCtx {
            scanline: self.scanline,
            dot: self.dot,
            render_enabled: self.render_enabled(),
            is_pre_render_line: self.is_pre_render_line(),
            bg_fetch: self.bg_fetch,
            sprite_fetch: self.sprite_fetch,
            sprite_16: self.sprite_16,
            ..PpuBusCtx::default()
        }
    }

    // ------------------------------------------------------------------
    // Tick: advance one dot
    // ------------------------------------------------------------------

    /// Advances the PPU by one dot.
    #[inline]
    pub fn tick(&mut self, cart: &mut Cartridge, gg: Option<&GameGenieBios>) {
        self.tick_inner::<false, true>(cart, gg, None);
    }

    #[inline]
    pub(crate) fn tick_without_mapper_observer(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
    ) {
        self.tick_inner::<false, false>(cart, gg, None);
    }

    #[inline]
    pub(crate) fn tick_vt(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: &VtRegFile,
    ) {
        self.tick_inner::<true, true>(cart, gg, Some(regs));
    }

    fn tick_inner<const VT: bool, const MAPPER_OBSERVER: bool>(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: Option<&VtRegFile>,
    ) {
        self.dot += 1;
        if self.dot == 341 {
            self.dot = 0;
            self.scanline += 1;
            if self.scanline == 240 {
                self.frame_complete = true;
                self.frame_count += 1;
                if let Some(shutter) = &mut self.shutter {
                    shutter.finish(&mut self.framebuffer[..]);
                }
                if VT && self.vt369_video().is_some() {
                    self.vt369_finish_frame();
                }
                self.addr_bus = self.v & 0x3FFF;
            } else if self.scanline == 241 {
                self.active_overclock = Some((
                    self.overclock_before_nmi.clamp(0, Self::MAX_OVERCLOCK_LINES),
                    self.overclock_extra_lines.clamp(0, Self::MAX_OVERCLOCK_LINES),
                ));
            } else if self.scanline > self.pre_render_scanline() {
                self.scanline = 0;
                self.active_overclock = None;
                // A program may enable sprites on just one line per frame.
                self.ext_scanline = -1;
                if let Some(shutter) = &mut self.shutter {
                    shutter.right = shutter.next_right;
                }
                let phase_delta: u8 = match self.machine {
                    // 2C07 PAL has 312 * 341 = 106,392 dots/frame; 106,392 * 10 mod 12 = 0.
                    Machine::Pal | Machine::Dendy => 0,
                    Machine::Ntsc => {
                        if self.skip_at_frame_end {
                            8
                        } else {
                            4
                        }
                    }
                };
                self.prev_composite_phase = self.composite_phase;
                self.composite_phase = (self.composite_phase + phase_delta) % 12;
                if self.skip_at_frame_end {
                    self.dot += 1;
                }
                self.skip_at_frame_end = false;
                self.odd_frame = !self.odd_frame;
            }
        }

        self.sprite_zero_hit_delayed = self.sprite_zero_hit;
        self.sprite_overflow_delayed = self.sprite_overflow;
        self.oam_data_delayed = self.oam_data;
        if self.read2007_cooldown > 0 {
            self.read2007_cooldown -= 1;
        }

        if self.pending_v_update > 0 {
            self.pending_v_update -= 1;
            if self.pending_v_update == 0 {
                self.v = self.t;
                if (self.scanline >= 240 && self.scanline < self.pre_render_scanline())
                    || !self.render_enabled()
                {
                    self.addr_bus = self.v & 0x3FFF;
                }
            }
        }

        if self.oam_corruption_pending
            && self.render_enabled()
            && (self.scanline < 240 || self.scanline == self.pre_render_scanline())
        {
            let target = ((self.oam_corruption_index & 0x1F) as usize) * 8;
            if target != 0 {
                let mut row = [0u8; 8];
                row.copy_from_slice(&self.oam[0..8]);
                self.oam[target..target + 8].copy_from_slice(&row);
            }
            self.secondary_oam[(self.oam_corruption_index & 0x1F) as usize] = self.secondary_oam[0];
            self.oam_corruption_pending = false;
        }

        // During fetch the previous dot clocks the OAM2 address. Advance
        // through Y, tile, attributes and X, then hold X until the next
        // slot. The last X is released at dot 321, normally wrapping to 0.
        if (258..=321).contains(&self.dot)
            && (self.dot - 1) & 7 < 4
            && self.rendered_previous_dot()
            && (self.scanline < 240 || self.scanline == self.pre_render_scanline())
        {
            self.increment_secondary_oam();
        }

        if self.scanline <= 239 {
            if self.dot == 0 {
                self.sync_adjusted_palette();
            }
            self.do_visible_line_ops::<VT>(cart, gg, regs);
        } else if self.scanline == self.vblank_scanline() {
            self.do_line241_ops();
        } else if self.scanline == self.pre_render_scanline() {
            self.do_pre_render_line_ops::<VT>(cart, gg, regs);
        }

        // Clear and evaluation sample rendering at dots 63 and 255. Finish
        // the last even-dot OAM access before resetting the counter. The
        // end-of-line reset at 339 can also be missed during forced blank.
        if (self.dot == 339 && self.render_enabled()
            || matches!(self.dot, 64 | 256) && self.rendered_previous_dot())
            && (self.scanline < 240 || self.scanline == self.pre_render_scanline())
        {
            self.sec_oam_addr_overflow = false;
            self.sec_oam_addr = 0;
        }

        // Dot 339 changes freshly loaded sprite X counters from their load/hold
        // state into counting state. If rendering is blanked at that dot they
        // remain halted, so stale sprite data appears once rendering resumes.
        if self.dot == 339
            && !self.render_enabled()
            && (self.scanline < 240 || self.scanline == self.pre_render_scanline())
        {
            self.sprite_x = [0; 8];
        }

        // These effects land after the dot's accesses and before the
        // mapper sees the address. If any timer is live, clock all three.
        if (self.oam_corruption_delay | self.render_start_delay | self.pending2007_read) != 0 {
            self.advance_register_delays();
        }

        if MAPPER_OBSERVER && gg.map(|g| g.booting()) != Some(true) {
            let ctx = self.bus_ctx();
            if VT {
                cart.mapper
                    .ppu_clock_vt(&mut cart.data, self.addr_bus, &ctx, regs.unwrap());
            } else {
                cart.ppu_clock(self.addr_bus, &ctx);
            }
        }
    }

    fn advance_register_delays(&mut self) {
        // $2001's rendering-disable signal reaches the OAM corruption logic
        // several PPU dots after the CPU write.
        if self.oam_corruption_delay > 0 {
            self.oam_corruption_delay -= 1;
            if self.oam_corruption_delay == 0
                && !self.render_enabled()
                && (self.scanline < 240 || self.scanline == self.pre_render_scanline())
            {
                self.oam_corruption_pending = true;
            }
        }

        if self.render_start_delay > 0 {
            self.render_start_delay -= 1;
        }

        if self.pending2007_read > 0 {
            self.pending2007_read -= 1;
            if self.pending2007_read == 0 {
                self.read_buffer = self.ppu_bus_data;
                self.ale_read_collision_pending = self.render_enabled()
                    && (self.scanline < 240 || self.scanline == self.pre_render_scanline());
                self.post_access_bump();
                self.addr_bus = self.v & 0x3FFF;
            }
        }
    }

    #[inline(always)]
    fn do_visible_line_ops<const VT: bool>(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: Option<&VtRegFile>,
    ) {
        if VT && self.vt369_video().is_some() && regs.unwrap().reg2000[0x1E] != 0 {
            self.vt369_render_line(cart, gg, regs.unwrap());
            return;
        }
        if (2..=257).contains(&self.dot) {
            let pixel = self.dot - 2;
            let sprite = self.clock_sprite_units::<VT>(pixel);
            self.do_pixel_output::<VT>(pixel, sprite, cart, gg, regs);
        }

        if self.render_enabled() {
            self.do_render_line_ops::<VT>(cart, gg, regs);

            if (1..=64).contains(&self.dot) {
                // secondary OAM clear
                if (self.dot & 1) == 1 {
                    self.oam_data = 0xFF;
                } else {
                    self.secondary_oam[self.sec_oam_addr as usize] = self.oam_data;
                    self.increment_secondary_oam();
                }
            } else if (65..=256).contains(&self.dot) {
                self.do_sprite_evaluation::<VT>();
            }
        }
    }

    fn do_line241_ops(&mut self) {
        if self.dot == 1 {
            self.in_vblank = true;
            self.nmi_asserted = self.nmi_on_vblank;
        }
    }

    fn do_pre_render_line_ops<const VT: bool>(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: Option<&VtRegFile>,
    ) {
        if self.dot == 1 {
            self.sprite_overflow = false;
            self.sprite_zero_hit = false;
            self.sprite_overflow_delayed = false;
            self.sprite_zero_hit_delayed = false;
            // VBL flag clears at dot 1 of the pre-render line; a $2002 read at
            // that exact dot races the clear and returns the flag as set.
            self.vblank_just_cleared = self.in_vblank;
            self.in_vblank = false;
        } else if self.dot == 2 {
            self.vblank_just_cleared = false;
        }

        if VT && self.vt369_video().is_some() && regs.unwrap().reg2000[0x1E] != 0 {
            self.vt369_render_line(cart, gg, regs.unwrap());
            return;
        }

        // The odd/even frame skip decision is sampled at dot 339 of the
        // pre-render line.
        if self.dot == 339 {
            self.skip_at_frame_end =
                self.render_enabled() && self.odd_frame && self.machine == Machine::Ntsc;
        }

        if self.render_enabled() {
            self.do_render_line_ops::<VT>(cart, gg, regs);
            if (280..=304).contains(&self.dot) {
                self.copy_vert();
            }
        }
    }

    fn do_render_line_ops<const VT: bool>(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: Option<&VtRegFile>,
    ) {
        // Prefetch aligns the first background bit. The first visible pixel is
        // sampled at dot 2 before advancing the shifters.
        if (2..=257).contains(&self.dot) || (322..=337).contains(&self.dot) {
            self.do_shifts_and_reloads::<VT>(regs);
        }

        if (1..=256).contains(&self.dot) || (321..=336).contains(&self.dot) {
            self.do_bg_fetches::<VT>(cart, gg, regs);
            // Enabling rendering on dot 256 misses the vertical increment.
            if self.dot == 256 && self.rendered_previous_dot() {
                self.bump_vert();
            }
        } else if (257..=320).contains(&self.dot) {
            self.do_sprite_loading::<VT>(cart, gg, regs);
            self.oam_addr = 0;
            if self.dot == 257 {
                self.copy_horiz();
            }
        } else if self.dot == 337 || self.dot == 339 {
            // dummy NT fetches
            self.addr_bus = 0x2000 | (self.v & 0x0FFF);
        } else if self.dot == 338 || self.dot == 340 {
            self.read_render_bus::<VT>(cart, gg, regs);
            if VT && self.dot == 340 {
                // OneBus drives the background pattern address again after
                // the last dummy read. Otherwise PA12 stays low long enough
                // to count the first $1000 tile as a second scanline edge.
                self.addr_bus = self.bg_pat_addr | (u16::from(self.nt_byte) << 4) | (self.v >> 12);
            }
        }
    }

    fn do_shifts_and_reloads<const VT: bool>(&mut self, regs: Option<&VtRegFile>) {
        if VT {
            if let Some(ext) = self.extended.as_deref_mut() {
                for (shift, fetched) in ext.bg_shift.iter_mut().zip(ext.bg_fetch) {
                    *shift <<= 1;
                    if self.dot % 8 == 1 && self.render_start_delay == 0 {
                        *shift = (*shift & 0xFF00) | u16::from(fetched);
                    }
                }
            }
        }
        if let Some(video) = &mut self.um6578 {
            video.clock(self.dot % 8 == 1 && self.render_start_delay == 0);
        }
        self.bg_shift_lo <<= 1;
        // The pattern shifters' serial inputs are hard-wired low/high. The high
        // plane therefore shifts in ones until the next pattern reload.
        self.bg_shift_hi = (self.bg_shift_hi << 1) | 1;
        self.at_shift_lo = (self.at_shift_lo << 1) | self.at_latch_lo;
        self.at_shift_hi = (self.at_shift_hi << 1) | self.at_latch_hi;

        if self.dot % 8 == 1 && self.render_start_delay == 0 {
            self.bg_shift_lo = (self.bg_shift_lo & 0xFF00) | self.bg_lo as u16;
            self.bg_shift_hi = (self.bg_shift_hi & 0xFF00) | self.bg_hi as u16;

            // attribute quadrant for the tile just fetched (v was already bumped)
            let shift = (((self.v >> 4) & 4) | (self.v.wrapping_sub(1) & 2)) as u8;
            let at_bits = if VT && self.extended.is_some() && regs.unwrap().reg2000[0x10] & BKEXTEN != 0
            {
                0
            } else {
                self.at_byte >> shift
            };
            self.at_latch_lo = at_bits & 1;
            self.at_latch_hi = (at_bits >> 1) & 1;
        }
    }

    #[inline(always)]
    fn do_bg_fetches<const VT: bool>(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: Option<&VtRegFile>,
    ) {
        if self.um6578.is_some() {
            return self.fetch_um6578();
        }
        self.bg_fetch = true;
        match (self.dot - 1) & 7 {
            0 => {
                if VT && regs.unwrap().reg4100[6] & 2 != 0 {
                    self.v &= !0x0C00;
                }
                self.set_render_address(0x2000 | (self.v & 0x0FFF));
            }
            1 => self.nt_byte = self.read_render_bus::<VT>(cart, gg, regs),
            2 => self.set_render_address(
                0x23C0 | (self.v & 0x0C00) | ((self.v >> 4) & 0x38) | ((self.v >> 2) & 7),
            ),
            3 => self.at_byte = self.read_render_bus::<VT>(cart, gg, regs),
            phase @ (4 | 6) => {
                // Sample PEC-586 mode on each pattern address dot. In 1 bpp
                // mode nametable A9 and A0 drive CHR A12 and A3 for both planes.
                let pat_base = if cart.mapper.pec586_bg_fetch() {
                    (self.v & 0x0201) << 3
                } else {
                    self.bg_pat_addr.wrapping_add(if phase == 6 { 8 } else { 0 })
                };
                let addr = pat_base
                    .wrapping_add(16u16.wrapping_mul(self.nt_byte as u16))
                    .wrapping_add(self.v >> 12);
                self.set_render_address(addr);
            }
            5 => {
                self.bg_lo = self.read_render_bus::<VT>(cart, gg, regs);
                if VT && self.extended.is_some() {
                    self.fetch_vt03_bg_high(cart, gg, regs.unwrap(), 0);
                }
            }
            7 => {
                // Sample the RC666 tile before the high-plane read clocks
                // its MMC2 latch. A bank change applies to the next tile.
                let tile = if !VT
                    && cart.data.mapper_number == 666
                    && Self::outer_mirroring(cart, gg).is_none()
                {
                    cart.mapper.background_tile(
                        &cart.data,
                        &self.vram[..],
                        self.v,
                        self.bg_pat_addr,
                        &self.bus_ctx(),
                    )
                } else {
                    None
                };
                self.bg_hi = self.read_render_bus::<VT>(cart, gg, regs);
                if VT && self.extended.is_some() {
                    self.fetch_vt03_bg_high(cart, gg, regs.unwrap(), 1);
                } else if let Some([lo, hi, palette]) = tile {
                    self.bg_lo = lo;
                    self.bg_hi = hi;
                    self.ppu_bus_data = hi;
                    // Per-tile colors bypass the normal attribute quadrant.
                    self.at_byte = (palette & 3) * 0x55;
                }
                self.bump_horiz();
            }
            _ => {}
        }
        self.bg_fetch = false;
    }

    fn fetch_vt03_bg_high(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: &VtRegFile,
        plane: usize,
    ) {
        let value = if regs.reg2000[0x10] & BK16EN != 0 {
            self.read_vt_pattern(
                cart,
                gg,
                regs,
                self.addr_bus,
                VtChrAccess::Bg,
                self.bg_eva(),
                true,
            )
        } else {
            0
        };
        self.extended.as_deref_mut().unwrap().bg_fetch[plane] = value;
    }

    fn bg_eva(&self) -> u8 {
        (self.at_byte >> (((self.v >> 4) & 4) | (self.v & 2))) & 3
    }

    /// Ordinary snapshots omit the framebuffer. The seven CPU reset cycles
    /// already advanced row zero by 21 dots (22 or 23 on PAL) in forced blank.
    pub(crate) fn restore_reset_pixels(&mut self, cart: &mut Cartridge) {
        if self.scanline != 0 || self.render_enabled() || !(21..=23).contains(&self.dot) {
            return;
        }
        for dot in 2..=self.dot {
            self.do_pixel_output::<false>(dot - 2, None, cart, None, None);
        }
    }

    #[inline(always)]
    fn do_pixel_output<const VT: bool>(
        &mut self,
        pixel: i32,
        sprite: Option<(usize, u8)>,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: Option<&VtRegFile>,
    ) {
        if !(0..=255).contains(&pixel) {
            return;
        }
        let pal_index: usize;
        if !self.render_enabled() {
            // "background palette hack": if v points into palette range while
            // rendering is disabled, output that palette entry
            pal_index = if self.um6578.is_none() && (self.v & 0x3F00) == 0x3F00 {
                usize::from(
                    self.v
                        & if VT && self.extended.is_some() {
                            0x7F
                        } else {
                            0x1F
                        },
                )
            } else {
                0
            };
        } else {
            let mut bg_pixel = 0u8;
            let mut um_palette = 0;
            if pixel >= self.bg_clip {
                let bit = 15 - self.fine_x;
                bg_pixel = (((self.bg_shift_hi >> bit) & 1) as u8) << 1
                    | ((self.bg_shift_lo >> bit) & 1) as u8;
                if let Some(video) = &self.um6578 {
                    (bg_pixel, um_palette) = video.pixel(bit, bg_pixel);
                }
                if VT {
                    if let Some(ext) = self.extended.as_deref() {
                        bg_pixel |= ppu_ext::pixel_bits(ext.bg_shift[0], ext.bg_shift[1], bit) << 5;
                    }
                }
            }

            let (mut spr_pat, mut spr_pal, mut spr_behind, spr_is_s0) =
                if let Some((i, pattern)) = sprite {
                    let attr = self.sprite_attribs[i];
                    (pattern, attr & 3, attr & 0x20 != 0, self.s0_on_cur_scanline && i == 0)
                } else {
                    (0, 0, false, false)
                };

            // The first eight slots always come from the actual shifters.
            // A display-only sprite cannot replace their priority or set a hit.
            if self.unlimited_sprites && pixel >= self.sprite_clip && spr_pat == 0 {
                if self.ext_scanline != self.scanline {
                    self.evaluate_unlimited_sprites::<VT>(cart, gg, regs);
                }
                for i in 0..self.ext_count {
                    let offset = pixel - self.ext_x[i];
                    let ext = if VT { self.extended.as_deref() } else { None };
                    let wide = ext.is_some_and(|ext| ext.unlimited_wide[i] != 0);
                    if !(0..if wide { 16 } else { 8 }).contains(&offset) {
                        continue;
                    }
                    let shift = 7 - (offset & 7) as u8;
                    let mut p = ppu_ext::pixel_bits(
                        self.ext_pat_lo[i].into(),
                        self.ext_pat_hi[i].into(),
                        shift,
                    );
                    if let Some(ext) = ext {
                        let [lo, hi] = ext.unlimited_planes[i];
                        let high = ppu_ext::pixel_bits(lo.into(), hi.into(), shift);
                        p = if offset >= 8 {
                            high
                        } else if wide {
                            p
                        } else {
                            p | high << 5
                        };
                    }
                    if p != 0 {
                        spr_pat = p;
                        spr_pal = self.ext_attr[i] & 3;
                        spr_behind = (self.ext_attr[i] & 0x20) != 0;
                        break;
                    }
                }
            }

            if spr_pat != 0 && spr_is_s0 && bg_pixel != 0 && pixel != 255 {
                self.sprite_zero_hit = true;
            }

            // display-only hiding (after the sprite-0 evaluation above)
            if self.hide_sprites {
                spr_pat = 0;
            }
            if self.hide_background {
                bg_pixel = 0;
            }

            if spr_pat != 0 && !(spr_behind && bg_pixel != 0) {
                pal_index = 0x10 | ((spr_pal as usize) << 2) | spr_pat as usize;
            } else if bg_pixel == 0 {
                pal_index = 0;
            } else if self.um6578.is_some() {
                pal_index = usize::from(um_palette | bg_pixel);
            } else {
                let shift = 7 - self.fine_x;
                let attr_bits = (((self.at_shift_hi >> shift) & 1) << 1)
                    | ((self.at_shift_lo >> shift) & 1);
                pal_index = ((attr_bits as usize) << 2) | bg_pixel as usize;
            }
        }

        if VT {
            if self.vt369_video().is_some() {
                self.vt369_compat_pixel(pixel as usize, pal_index, regs.unwrap());
                return;
            }
            if let Some(ext) = self.extended.as_deref() {
                let vt32 = cart.data.console_kind == crate::rom::ConsoleKind::Vt32;
                let pal_index = if vt32 && pal_index & 0x63 == 0 {
                    0
                } else {
                    pal_index
                };
                let lo = ext.palette[pal_index] & self.grayscale_color_mask;
                let rgb = if regs.unwrap().reg2000[0x10] & COLCOMP != 0 {
                    let hi = ext.palette[pal_index | 0x80] & 0x3F;
                    let code = (usize::from(hi) << 6) | usize::from(lo);
                    if !vt32 {
                        ext.vt03_colors[code]
                    } else if ext.remove_blueish_cast {
                        VT32_CORRECTED_COLORS[code]
                    } else {
                        VT32_COLORS[code]
                    }
                } else {
                    self.lookup_adjusted(lo, self.tint_bits)
                };
                self.framebuffer[pixel as usize + self.scanline as usize * FB_WIDTH] = rgb;
                return;
            }
        }
        let color = if let Some(video) = &self.um6578 {
            video.palette[pal_index & 63]
        } else {
            self.palette_ram[pal_index & 0x1F]
        } & self.grayscale_color_mask;
        let idx = pixel as usize + (self.scanline as usize) * 256;
        let raw = u16::from(color & 0x3F) | (u16::from(self.tint_bits & 7) << 6);
        self.raw_pixels[idx] = raw;
        if self.scanline == 0 && pixel == 0 {
            self.raw_frame_building = true;
        } else if self.scanline == 239 && pixel == 255 && self.raw_frame_building {
            self.has_raw_frame = true;
            self.raw_frame_building = false;
        }
        let rgb = if cart.data.console_kind == crate::rom::ConsoleKind::PlayChoice10 {
            self.lookup_vs_adjusted(color, self.tint_bits, 0)
        } else if cart.data.console_type == 1 {
            self.lookup_vs_adjusted(color, self.tint_bits, cart.data.vs_ppu_model)
        } else {
            self.lookup_adjusted(color, self.tint_bits)
        };
        self.framebuffer[idx] = rgb;
    }

    // One byte per sprite, slot 0 first. Adding 127 to the low seven
    // bits sets bit 7 for any nonzero low part, without cross-byte carry.
    // Including the original high bit covers counters 128..=255.
    const SPRITE_HIGH: u64 = 0x8080_8080_8080_8080;
    const SPRITE_ONE: u64 = 0x0101_0101_0101_0101;

    #[inline]
    fn waiting_sprites(&self) -> u64 {
        let x = u64::from_le_bytes(self.sprite_x);
        let low = !Self::SPRITE_HIGH;
        (((x & low) + low) | x) & Self::SPRITE_HIGH
    }

    /// Sample the highest priority opaque sprite before clocking its shifter.
    /// During forced blank the X counters keep counting, but patterns freeze.
    fn clock_sprite_units<const VT: bool>(&mut self, pixel: i32) -> Option<(usize, u8)> {
        if VT {
            return self.clock_vt_sprites(pixel);
        }

        // Only nonzero counters decrement. Use their pre-clock values so
        // a counter reaching zero doesn't consume its first pixel early.
        let waiting = self.waiting_sprites();
        let decrement = waiting >> 7;
        self.sprite_x = (u64::from_le_bytes(self.sprite_x) - decrement).to_le_bytes();
        if !self.render_enabled() {
            return None;
        }

        let lo = u64::from_le_bytes(self.sprite_pat_lo);
        let hi = u64::from_le_bytes(self.sprite_pat_hi);
        // Expand each decrement bit to a byte mask. Clear the low bit of
        // every shifted byte so adjacent slots never shift into each other.
        let hold = decrement * 0xff;
        let shift = |plane: u64| {
            let shifted = (plane << 1) & !Self::SPRITE_ONE;
            ((plane & hold) | (shifted & !hold)).to_le_bytes()
        };
        self.sprite_pat_lo = shift(lo);
        self.sprite_pat_hi = shift(hi);

        let opaque = (lo | hi) & Self::SPRITE_HIGH & !waiting;
        if opaque == 0 || pixel < self.sprite_clip {
            return None;
        }
        let bit = opaque.trailing_zeros();
        let pattern = ((lo >> bit) & 1) as u8 | (((hi >> bit) & 1) as u8) << 1;
        Some(((bit / 8) as usize, pattern))
    }

    // Wide sprites feed the extra planes into the normal shifters instead
    // of using them as additional color bits.
    fn clock_vt_sprites(&mut self, pixel: i32) -> Option<(usize, u8)> {
        let mut selected = None;
        for i in 0..8 {
            if self.sprite_x[i] != 0 {
                self.sprite_x[i] -= 1;
            } else if self.render_enabled() {
                let mut p = (self.sprite_pat_hi[i] >> 7) << 1 | (self.sprite_pat_lo[i] >> 7);
                self.sprite_pat_lo[i] <<= 1;
                self.sprite_pat_hi[i] <<= 1;
                if let Some(ext) = self.extended.as_deref_mut() {
                    let [lo, hi] = &mut ext.sprite_planes[i];
                    if ext.sprite_wide[i] != 0 {
                        self.sprite_pat_lo[i] |= *lo >> 7;
                        self.sprite_pat_hi[i] |= *hi >> 7;
                    } else {
                        p |= ppu_ext::pixel_bits((*lo).into(), (*hi).into(), 7) << 5;
                    }
                    *lo <<= 1;
                    *hi <<= 1;
                }
                if p != 0 && selected.is_none() && pixel >= self.sprite_clip {
                    selected = Some((i, p));
                }
            }
        }
        selected
    }

    // ------------------------------------------------------------------
    // Sprite evaluation (with overflow bug)
    // ------------------------------------------------------------------

    // The two PPUMASK transition timers still hold their initial values
    // on the first dot after a rendering change.
    fn rendered_previous_dot(&self) -> bool {
        if self.render_enabled() {
            self.render_start_delay != 2
        } else {
            self.oam_corruption_delay == 3
        }
    }

    // Carry out of bit 4 inhibits further increments in every OAM phase.
    fn increment_secondary_oam(&mut self) {
        if !self.sec_oam_addr_overflow {
            self.sec_oam_addr = self.sec_oam_addr.wrapping_add(1) & 0x1F;
            self.sec_oam_addr_overflow = self.sec_oam_addr == 0;
        }
    }

    fn do_sprite_evaluation<const VT: bool>(&mut self) {
        if self.dot == 65 {
            self.overflow_detection = false;
            self.oam_addr_overflow = false;
            self.copy_sprite_signal = 0;
        }

        if (self.dot & 1) == 1 {
            // odd cycle: read from OAM
            self.oam_data = self.oam[self.oam_addr as usize];
            if (!VT || self.extended.is_none()) && (self.oam_addr & 3) == 2 {
                self.oam_data &= 0xE3; // unimplemented attribute bits never reach the internal bus
            }
            return;
        }

        // After primary OAM wraps, evaluation only cycles its high address while
        // the internal bus reads secondary OAM.
        if self.oam_addr_overflow {
            self.oam_addr = self.oam_addr.wrapping_add(4) & 0xFC;
            self.oam_data = self.secondary_oam[self.sec_oam_addr as usize];
            return;
        }

        let pre_increment_address = self.oam_addr;
        if !self.sec_oam_addr_overflow {
            self.secondary_oam[self.sec_oam_addr as usize] = self.oam_data;
        }
        let secondary_read = self.secondary_oam[self.sec_oam_addr as usize];

        // Wrapping 8-bit subtraction `(scanline as u8).wrapping_sub(oam_y) < size`
        // subtraction, so negative results wrap to a huge uint and are out of
        // range. `wrapping_sub` on u8 is NOT equivalent (0 - 0xFF would be 1).
        let diff = (self.scanline as u8) as i32 - self.oam_data as i32;
        let in_range = (diff as u32) < if self.sprite_size8 { 8 } else { 16 };
        if self.copy_sprite_signal == 0 {
            // Y / range-check phase
            if !self.overflow_detection && in_range {
                if !self.sec_oam_addr_overflow {
                    self.oam_addr = self.oam_addr.wrapping_add(1);
                    self.increment_secondary_oam();
                } else {
                    self.overflow_detection = true; // ninth sprite found
                    self.sprite_overflow = true;
                    self.oam_addr = self.oam_addr.wrapping_add(1);
                }

                if self.dot == 66 && !self.sec_oam_addr_overflow {
                    self.s0_on_next_scanline = true;
                }
                self.copy_sprite_signal = 1;
            } else {
                if self.dot == 66 {
                    self.s0_on_next_scanline = false;
                }

                if self.sec_oam_addr_overflow && !self.overflow_detection {
                    self.oam_addr = self
                        .oam_addr
                        .wrapping_add(if (self.oam_addr & 3) == 3 { 1 } else { 5 });
                } else {
                    self.oam_addr = self.oam_addr.wrapping_add(4) & 0xFC;
                }
            }
        } else {
            // tile, attribute and X phases
            if self.copy_sprite_signal == 3 {
                if in_range {
                    self.oam_addr = self
                        .oam_addr
                        .wrapping_add(if self.sec_oam_addr_overflow { 4 } else { 1 });
                } else {
                    self.oam_addr = self.oam_addr.wrapping_add(1) & 0xFC;
                }
            } else {
                self.oam_addr = self.oam_addr.wrapping_add(1);
            }

            self.copy_sprite_signal = (self.copy_sprite_signal + 1) & 3;
            self.increment_secondary_oam();
        }

        if self.oam_addr < pre_increment_address && self.oam_addr < 4 {
            self.oam_addr_overflow = true;
        }

        // On even evaluation dots the internal OAM bus is driven by the
        // secondary-OAM read port, not by the primary byte just checked.
        self.oam_data = secondary_read;
    }

    // ------------------------------------------------------------------
    // Sprite pattern fetches (dots 257-320)
    // ------------------------------------------------------------------

    fn do_sprite_loading<const VT: bool>(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: Option<&VtRegFile>,
    ) {
        let sprite_n = ((self.dot - 257) / 8) as usize;

        self.s0_on_cur_scanline = self.s0_on_next_scanline;

        match (self.dot - 1) & 7 {
            0 => {
                self.addr_bus = 0x2000 | (self.v & 0x0FFF); // dummy NT fetch
                self.oam_data = self.secondary_oam[self.sec_oam_addr as usize];
                self.sprite_y = self.oam_data;
            }
            1 => {
                self.read_render_bus::<VT>(cart, gg, regs);
                self.oam_data = self.secondary_oam[self.sec_oam_addr as usize];
                self.sprite_index = self.oam_data;
            }
            2 => {
                self.addr_bus = 0x2000 | (self.v & 0x0FFF); // dummy "AT" fetch
                self.oam_data = self.secondary_oam[self.sec_oam_addr as usize];
                self.sprite_attribs[sprite_n] = self.oam_data;
            }
            3 => {
                self.read_render_bus::<VT>(cart, gg, regs);
                self.oam_data = self.secondary_oam[self.sec_oam_addr as usize];
                self.sprite_x[sprite_n] = self.oam_data;
            }
            4 => {
                self.sprite_in_range = self.calc_sprite_tile_addr(
                    self.sprite_y,
                    self.sprite_index,
                    self.sprite_attribs[sprite_n],
                    false,
                );
            }
            5 => {
                self.sprite_fetch = true;
                if VT && self.extended.is_some() {
                    let attr = self.sprite_attribs[sprite_n];
                    let (mut lo, mut hi, wide) = self.fetch_vt03_sprite_plane::<true>(
                        cart,
                        gg,
                        regs.unwrap(),
                        self.addr_bus,
                        attr,
                    );
                    if !self.sprite_in_range {
                        lo = 0;
                        hi = 0;
                    }
                    self.sprite_pat_lo[sprite_n] = lo;
                    let ext = self.extended.as_deref_mut().unwrap();
                    ext.sprite_planes[sprite_n][0] = hi;
                    ext.sprite_wide[sprite_n] = u8::from(wide);
                    self.sprite_fetch = false;
                    return;
                }
                let sprite_lo = self.read_render_bus::<VT>(cart, gg, regs);
                self.sprite_pat_lo[sprite_n] =
                    if self.sprite_in_range { sprite_lo } else { 0 };
                self.sprite_fetch = false;
                if (self.sprite_attribs[sprite_n] & 0x40) != 0 {
                    self.sprite_pat_lo[sprite_n] = reverse_bits(self.sprite_pat_lo[sprite_n]);
                }
            }
            6 => {
                self.sprite_in_range = self.calc_sprite_tile_addr(
                    self.sprite_y,
                    self.sprite_index,
                    self.sprite_attribs[sprite_n],
                    true,
                );
            }
            7 => {
                self.sprite_fetch = true;
                if VT && self.extended.is_some() {
                    let attr = self.sprite_attribs[sprite_n];
                    let (mut lo, mut hi, wide) = self.fetch_vt03_sprite_plane::<true>(
                        cart,
                        gg,
                        regs.unwrap(),
                        self.addr_bus,
                        attr,
                    );
                    if !self.sprite_in_range {
                        lo = 0;
                        hi = 0;
                    }
                    self.sprite_pat_hi[sprite_n] = lo;
                    let ext = self.extended.as_deref_mut().unwrap();
                    ext.sprite_planes[sprite_n][1] = hi;
                    ext.sprite_wide[sprite_n] = u8::from(wide);
                    self.sprite_fetch = false;
                    return;
                }
                let sprite_hi = self.read_render_bus::<VT>(cart, gg, regs);
                self.sprite_pat_hi[sprite_n] =
                    if self.sprite_in_range { sprite_hi } else { 0 };
                self.sprite_fetch = false;
                if (self.sprite_attribs[sprite_n] & 0x40) != 0 {
                    self.sprite_pat_hi[sprite_n] = reverse_bits(self.sprite_pat_hi[sprite_n]);
                }
            }
            _ => {}
        }
    }

    fn fetch_vt03_sprite_plane<const TIMED: bool>(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: &VtRegFile,
        addr: u16,
        attr: u8,
    ) -> (u8, u8, bool) {
        let mode = regs.reg2000[0x10];
        let eva = (attr >> 2) & 7;
        let mut lo = self.read_vt_pattern(cart, gg, regs, addr, VtChrAccess::Sprite, eva, false);
        if TIMED {
            self.ppu_bus_data = lo;
        }
        let mut hi = if mode & SP16EN != 0 {
            self.read_vt_pattern(cart, gg, regs, addr, VtChrAccess::Sprite, eva, true)
        } else {
            0
        };
        let wide = ppu_ext::wide_sprite(mode, attr);
        if attr & 0x40 != 0 {
            lo = reverse_bits(lo);
            hi = reverse_bits(hi);
            if wide {
                std::mem::swap(&mut lo, &mut hi);
            }
        }
        (lo, hi, wide)
    }

    /// Select excess sprites before fetching pattern data. The hardware
    /// evaluated this row one line earlier, so OAM Y holds top minus one.
    /// A repeated X or eight low-priority blockers followed by foreground
    /// sprites commonly indicates deliberate masking. Limit only that line.
    fn extra_sprite_indices(&self, indices: &mut [u8; 56]) -> usize {
        let mut seen = [0u64; 4];
        let mut count: usize = 0;
        let mut behind = true;
        let height = if self.sprite_size8 { 8 } else { 16 };
        for (index, sprite) in self.oam.chunks_exact(4).enumerate() {
            if !(0..height).contains(&(self.scanline - 1 - i32::from(sprite[0]))) {
                continue;
            }
            if self.adaptive_sprite_limit {
                let bits = &mut seen[usize::from(sprite[3] >> 6)];
                let mask = 1u64 << (sprite[3] & 63);
                if *bits & mask != 0 {
                    return 0;
                }
                *bits |= mask;
                let low_priority = sprite[2] & 0x20 != 0;
                if count < 8 {
                    behind &= low_priority;
                } else if behind && !low_priority {
                    return 0;
                }
            }
            if count >= 8 {
                indices[count - 8] = index as u8;
            }
            count += 1;
        }
        count.saturating_sub(8)
    }

    /// Display fetches never drive the PPU address bus or clock mapper logic.
    fn evaluate_unlimited_sprites<const VT: bool>(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: Option<&VtRegFile>,
    ) {
        self.ext_scanline = self.scanline;
        self.ext_count = 0;
        let height8 = self.sprite_size8;
        let h = if height8 { 8 } else { 16 };
        let mut indices = [0; 56];
        let count = self.extra_sprite_indices(&mut indices);
        for &slot in &indices[..count] {
            let i = usize::from(slot);
            let diff = self.scanline - 1 - i32::from(self.oam[i * 4]);
            let index = self.oam[i * 4 + 1];
            let attr = self.oam[i * 4 + 2];
            let n = self.ext_count;
            self.ext_count += 1;
            self.ext_x[n] = self.oam[i * 4 + 3] as i32;
            self.ext_attr[n] = attr;

            let diff_y = if (attr & 0x80) != 0 { h - 1 - diff } else { diff };
            let lo = if height8 {
                self.sprite_pat_addr
                    .wrapping_add(16u16.wrapping_mul(index as u16))
                    .wrapping_add((diff_y & 7) as u16)
            } else {
                0x1000u16
                    .wrapping_mul((index & 1) as u16)
                    .wrapping_add(16u16.wrapping_mul((index & 0xFE) as u16))
                    .wrapping_add(((diff_y & 8) << 1) as u16)
                    .wrapping_add((diff_y & 7) as u16)
            };
            if VT {
                self.sprite_fetch = true;
                if self.extended.is_some() {
                    let (low, lo_high, wide) =
                        self.fetch_vt03_sprite_plane::<false>(cart, gg, regs.unwrap(), lo, attr);
                    let (hi, hi_high, _) = self.fetch_vt03_sprite_plane::<false>(
                        cart,
                        gg,
                        regs.unwrap(),
                        lo + 8,
                        attr,
                    );
                    self.ext_pat_lo[n] = low;
                    self.ext_pat_hi[n] = hi;
                    let ext = self.extended.as_deref_mut().unwrap();
                    ext.unlimited_planes[n] = [lo_high, hi_high];
                    ext.unlimited_wide[n] = u8::from(wide);
                    self.sprite_fetch = false;
                    continue;
                }
            }
            let lo = self.um6578.as_ref().map_or(lo, |video| {
                (lo & if height8 { 0xfff } else { 0x1fff }) | video.sprite_base(height8)
            });
            let mut read = |addr| {
                if VT || self.um6578.is_some() || gg.is_some_and(|bios| bios.booting()) {
                    self.read_vram::<VT>(cart, gg, regs, addr)
                } else {
                    let ctx = PpuBusCtx {
                        display_only: true,
                        sprite_fetch: true,
                        bg_fetch: false,
                        ..self.bus_ctx()
                    };
                    cart.ppu_read(addr, &ctx)
                }
            };
            let mut p_lo = read(lo);
            let mut p_hi = read(lo.wrapping_add(8));
            if VT {
                self.sprite_fetch = false;
            }
            if (attr & 0x40) != 0 {
                p_lo = reverse_bits(p_lo);
                p_hi = reverse_bits(p_hi);
            }
            self.ext_pat_lo[n] = p_lo;
            self.ext_pat_hi[n] = p_hi;
        }
    }

    fn calc_sprite_tile_addr(&mut self, y: u8, index: u8, attrib: u8, is_high: bool) -> bool {
        // The sprite fetch subtractor is 8-bit. On the NTSC pre-render line
        // scanline 261 is therefore observed as 5, which can load retained
        // secondary-OAM data into the scanline-0 sprite shifters.
        // `(uint)((byte)Scanline - y)` in the reference: the subtraction happens in
        // int, so a sprite far below the scanline (e.g. the 0xFF empty-slot fill)
        // becomes a huge unsigned value instead of wrapping into range.
        // On the pre-render line, use the stock hardware line number so extra
        // overclock scanlines never shift the 8-bit sprite Y subtractor.
        let effective_line = if self.is_pre_render_line() {
            self.base_pre_render_scanline()
        } else {
            self.scanline
        };
        let diff = (i32::from(effective_line as u8) - i32::from(y)) as u32;
        let diff_y_flip = if (attrib & 0x80) != 0 { !diff } else { diff };

        if self.sprite_size8 {
            self.addr_bus = self
                .sprite_pat_addr
                .wrapping_add(16u16.wrapping_mul(u16::from(index)))
                .wrapping_add(if is_high { 8 } else { 0 })
                .wrapping_add((diff_y_flip & 7) as u16);
            if let Some(video) = &self.um6578 {
                self.addr_bus = self.addr_bus & 0xfff | video.sprite_base(true);
            }
            diff < 8
        } else {
            self.addr_bus = 0x1000u16
                .wrapping_mul(u16::from(index & 1))
                .wrapping_add(16u16.wrapping_mul(u16::from(index & 0xFE)))
                .wrapping_add(((diff_y_flip & 8) << 1) as u16)
                .wrapping_add(if is_high { 8 } else { 0 })
                .wrapping_add((diff_y_flip & 7) as u16);
            if let Some(video) = &self.um6578 {
                self.addr_bus |= video.sprite_base(false);
            }
            diff < 16
        }
    }

    // ------------------------------------------------------------------
    // Loopy scroll updates
    // ------------------------------------------------------------------

    fn bump_horiz(&mut self) {
        if (self.v & 0x1F) == 31 {
            self.v = (self.v & !0x1F) ^ 0x0400;
        } else {
            self.v = self.v.wrapping_add(1);
        }
    }

    fn bump_vert(&mut self) {
        if (self.v & 0x7000) != 0x7000 {
            self.v = self.v.wrapping_add(0x1000);
        } else {
            self.v &= 0x0FFF;
            let mut y = (self.v & 0x03E0) >> 5;
            if y == if self.um6578.is_some() { 31 } else { 29 } {
                y = 0;
                self.v ^= 0x0800;
            } else if y == 31 {
                y = 0;
            } else {
                y += 1;
            }
            self.v = (self.v & 0x7C1F) | (y << 5);
        }
    }

    fn copy_horiz(&mut self) {
        self.v = (self.v & 0x7BE0) | (self.t & 0x041F);
    }

    fn copy_vert(&mut self) {
        self.v = (self.v & 0x041F) | (self.t & 0x7BE0);
    }

    // ------------------------------------------------------------------
    // VRAM access
    // ------------------------------------------------------------------

    fn read_vram<const VT: bool>(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: Option<&VtRegFile>,
        addr: u16,
    ) -> u8 {
        if let Some(video) = &self.um6578 {
            return video.read(addr);
        }
        let addr = addr & 0x3FFF;
        if addr < 0x2000 {
            if let Some(gg) = gg.filter(|g| g.booting()) {
                return gg.read_chr(addr);
            }
            if VT {
                let access = if self.sprite_fetch {
                    VtChrAccess::Sprite
                } else if self.bg_fetch {
                    VtChrAccess::Bg
                } else {
                    VtChrAccess::Cpu2007
                };
                let eva = if self.bg_fetch { self.bg_eva() } else { 0 };
                return self.read_vt_pattern(cart, gg, regs.unwrap(), addr, access, eva, false);
            }
            return cart.ppu_read(addr, &self.bus_ctx());
        }
        if addr < 0x3F00 {
            return self.read_nametable(cart, gg, addr);
        }
        if VT {
            if let Some(ext) = self.extended.as_deref() {
                return ext.palette[usize::from(addr as u8)];
            }
        }
        self.read_palette(addr)
    }

    #[allow(clippy::too_many_arguments)]
    fn read_vt_pattern(
        &self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: &VtRegFile,
        addr: u16,
        access: VtChrAccess,
        eva: u8,
        high: bool,
    ) -> u8 {
        if let Some(gg) = gg.filter(|g| g.booting()) {
            return gg.read_chr(addr);
        }
        let mut ctx = self.bus_ctx();
        ppu_ext::pattern_context(cart.data.console_kind, &mut ctx, regs, access, eva, high);
        cart.mapper.ppu_read_vt(&cart.data, addr, &ctx, regs)
    }

    #[inline]
    fn read_render_bus<const VT: bool>(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: Option<&VtRegFile>,
    ) -> u8 {
        self.ppu_bus_data = self.read_vram::<VT>(cart, gg, regs, self.addr_bus);
        self.ppu_bus_data
    }

    fn set_render_address(&mut self, address: u16) {
        if self.ale_read_collision_pending {
            self.addr_bus = (address & 0xFF00) | self.ppu_bus_data as u16;
            self.ale_read_collision_pending = false;
        } else {
            self.addr_bus = address;
        }
    }

    fn write_vram(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        addr: u16,
        value: u8,
    ) {
        if let Some(video) = &mut self.um6578 {
            return video.write(addr, value);
        }
        let addr = addr & 0x3FFF;
        if addr < 0x2000 {
            if gg.map(|g| g.booting()) != Some(true) {
                let ctx = self.bus_ctx();
                cart.ppu_write(addr, value, &ctx);
            }
        } else if addr < 0x3F00 {
            self.poke_nametable(cart, gg, addr, value);
        } else {
            let mut index = (addr & 0x1F) as usize;
            if (index & 0x13) == 0x10 {
                index &= !0x10;
            }
            self.palette_ram[index] = value;
        }
    }

    // The outer device drives CIRAM while its BIOS or RAM is mapped.
    // Otherwise, None delegates the access to the board's own nametable ports.
    fn outer_mirroring(cart: &Cartridge, gg: Option<&GameGenieBios>) -> Option<Mirroring> {
        gg.filter(|g| g.booting())
            .map(GameGenieBios::bios_mirroring)
            .or_else(|| {
                cart.data
                    .plug_through
                    .as_ref()
                    .and_then(|dev| dev.mirroring())
            })
    }

    fn ciram_index(cart: &Cartridge, gg: Option<&GameGenieBios>, addr: u16) -> Option<usize> {
        Self::outer_mirroring(cart, gg)
            .map(|mode| mode.ciram_index(addr))
            .or_else(|| cart.mapper.ciram_index(&cart.data, addr))
    }

    fn read_nametable(&mut self, cart: &mut Cartridge, gg: Option<&GameGenieBios>, addr: u16) -> u8 {
        let ciram = Self::outer_mirroring(cart, gg)
            .map(|mode| mode.ciram_index(addr))
            .or_else(|| cart.mapper.begin_nt_read(&cart.data, addr));
        match ciram {
            Some(index) => self.vram[index],
            None => cart.read_nt(addr & cart.mapper.nametable_mask(), &self.bus_ctx()),
        }
    }

    /// Commits a pending PPUADDR (`$2006`) `t` → `v` transfer immediately.
    ///
    /// This core copies `t` into `v` a few dots
    /// after the second `$2006` write. The declarative NES 2.0 mapper cases
    /// replay declarative mapper test suites, which track the same value as
    /// `RefreshAddr` and updates it on the write itself, so the shared test
    /// executor asks for that transfer explicitly to hand the board the same
    /// VRAM address the reference does.
    pub fn commit_pending_v(&mut self) {
        if self.pending_v_update <= 0 {
            return;
        }
        self.pending_v_update = 0;
        self.v = self.t;
        if (self.scanline >= 240 && self.scanline < self.pre_render_scanline())
            || !self.render_enabled()
        {
            self.addr_bus = self.v & 0x3FFF;
        }
    }

    /// Side-effect-free nametable read (debug/tests). Never clocks mappers.
    pub fn peek_nametable(
        &self,
        cart: &Cartridge,
        gg: Option<&GameGenieBios>,
        addr: u16,
    ) -> u8 {
        if let Some(video) = &self.um6578 {
            return video.read(0x2000 | (addr & 0x0FFF));
        }
        match Self::ciram_index(cart, gg, addr) {
            Some(index) => self.vram[index],
            None => cart.peek_nt(addr & cart.mapper.nametable_mask(), &self.bus_ctx()),
        }
    }

    /// Nametable write, including the board's address latch even for CIRAM.
    pub fn poke_nametable(
        &mut self,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        addr: u16,
        value: u8,
    ) {
        if let Some(video) = &mut self.um6578 {
            return video.write(0x2000 | (addr & 0x0FFF), value);
        }
        let ciram = Self::outer_mirroring(cart, gg)
            .map(|mode| mode.ciram_index(addr))
            .or_else(|| cart.mapper.begin_nt_write(&cart.data, addr));
        match ciram {
            Some(index) => self.vram[index] = value,
            None => cart.write_nt(addr & cart.mapper.nametable_mask(), value),
        }
    }

    fn read_palette(&self, addr: u16) -> u8 {
        let mut index = (addr & 0x1F) as usize;
        if (index & 0x13) == 0x10 {
            index &= !0x10;
        }
        self.palette_ram[index]
    }

    // ------------------------------------------------------------------
    // Register access
    // ------------------------------------------------------------------

    /// CPU read of a PPU register (`reg` = address & 7).
    pub fn read_register(
        &mut self,
        reg: u8,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
    ) -> u8 {
        self.read_register_inner::<false>(reg, cart, gg, None)
    }

    pub(crate) fn read_register_vt(
        &mut self,
        reg: u8,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: &VtRegFile,
    ) -> u8 {
        match reg {
            0 => self.read_register_inner::<true>(2, cart, gg, Some(regs)),
            1..=7 => self.read_register_inner::<true>(reg, cart, gg, Some(regs)),
            0x1F => 0,
            _ => self.decayed_open_bus(),
        }
    }

    fn read_register_inner<const VT: bool>(
        &mut self,
        reg: u8,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        regs: Option<&VtRegFile>,
    ) -> u8 {
        let mut result;
        // The open-bus decay runs on every register read, even for registers
        // that return the driven value below.
        let _ = self.decayed_open_bus();
        match reg & 7 {
            2 => {
                if self.scanline == self.vblank_scanline() {
                    // VBlank flag race condition
                    match self.dot {
                        1 => {
                            self.in_vblank = false;
                            self.nmi_asserted = false;
                        }
                        2 | 3 => {
                            self.nmi_asserted = false;
                        }
                        _ => {}
                    }
                }
                let shown_vblank = self.in_vblank
                    || (self.scanline == self.pre_render_scanline()
                        && self.dot == 1
                        && self.vblank_just_cleared);
                result = (if shown_vblank { 0x80 } else { 0 })
                    | (if self.sprite_zero_hit_delayed { 0x40 } else { 0 })
                    | (if self.sprite_overflow_delayed { 0x20 } else { 0 })
                    | (self.ppu_open_bus & 0x1F);
                let security = if cart.data.console_type != 1 {
                    0xFF
                } else {
                    match cart.data.vs_ppu_model {
                        8 => 0x1B,
                        9 => 0x3D,
                        10 => 0x1C,
                        11 => 0x1B,
                        12 => 0x00,
                        _ => 0xFF,
                    }
                };
                if security != 0xFF {
                    result = (result & 0xC0) | security;
                }
                self.in_vblank = false;
                self.vblank_just_cleared = false;
                self.w = false;
                self.refresh_open_bus(result, if security == 0xFF { 0xE0 } else { 0xFF });
                result
            }
            4 => {
                let rendering = self.render_enabled()
                    && (self.scanline < 240 || self.scanline == self.pre_render_scanline());
                if rendering {
                    // The CPU read completes after the PPU dots already advanced
                    // for this CPU cycle, hence the +1 boundaries.
                    result = match self.dot {
                        2..=65 => 0xFF,
                        66..=321 => self.oam_data_delayed,
                        _ => self.secondary_oam[self.sec_oam_addr as usize],
                    };
                } else {
                    // bits 2-4 of attribute bytes do not exist
                    let mask = if !VT && (self.oam_addr & 3) == 2 {
                        0xE3
                    } else {
                        0xFF
                    };
                    result = self.oam[self.oam_addr as usize] & mask;
                }
                self.refresh_open_bus(result, 0xFF);
                result
            }
            7 => {
                // The $2007 read pipeline cannot accept another CPU read for six
                // PPU dots. RDY/DMC phantom reads inside this window keep the
                // value already driven and do not restart the pipeline.
                if self.read2007_cooldown > 0 {
                    return self.ppu_open_bus;
                }
                self.read2007_cooldown = 6;
                let rendering = self.render_enabled()
                    && (self.scanline < 240 || self.scanline == self.pre_render_scanline());
                let palette_read = self.um6578.is_none() && (self.v & 0x3FFF) >= 0x3F00;
                let delayed_rendering_read = rendering && !palette_read;
                if VT && palette_read {
                    if let Some(ext) = self.extended.as_deref() {
                        let mut val = ext.palette[usize::from(self.v as u8)];
                        if self.grayscale_color_mask == 0x30 {
                            val &= 0x30;
                        }
                        val |= self.ppu_open_bus & 0xC0;
                        self.read_buffer = self.read_vram::<VT>(cart, gg, regs, self.v & 0x2FFF);
                        self.post_access_bump();
                        self.addr_bus = self.v & 0x3FFF;
                        self.refresh_open_bus(val, 0x3F);
                        return val;
                    }
                }
                let val;
                if palette_read {
                    // Palette RAM only drives D0-D5. Grayscale additionally masks
                    // D0-D3 on reads; D6-D7 remain PPU open bus below.
                    val = self.read_palette(self.v) & self.grayscale_color_mask;
                    self.read_buffer = self.read_vram::<VT>(cart, gg, regs, self.v & 0x2FFF);
                } else {
                    val = self.read_buffer;
                    if delayed_rendering_read {
                        self.pending2007_read = 4;
                    } else {
                        self.read_buffer = self.read_vram::<VT>(cart, gg, regs, self.v);
                    }
                }
                if !delayed_rendering_read {
                    self.post_access_bump();
                    self.addr_bus = self.v & 0x3FFF;
                }
                if if VT {
                    palette_read
                } else {
                    self.um6578.is_none() && (self.v & 0x3FFF) >= 0x3F00
                } {
                    // palette reads: bits 6-7 are open bus
                    result = val | (self.ppu_open_bus & 0xC0);
                    self.refresh_open_bus(result, 0x3F);
                    return result;
                }
                self.refresh_open_bus(val, 0xFF);
                val
            }
            _ => self.ppu_open_bus,
        }
    }

    /// CPU write of a PPU register (`reg` = address & 7).
    pub fn write_register(
        &mut self,
        reg: u8,
        value: u8,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
    ) {
        self.write_register_inner::<false>(reg, value, cart, gg, false);
    }

    pub(crate) fn write_register_vt(
        &mut self,
        reg: u8,
        value: u8,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
    ) {
        self.write_register_inner::<true>(reg, value, cart, gg, false);
    }

    pub(crate) fn dma_write_vt(
        &mut self,
        reg: u8,
        value: u8,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
    ) {
        self.write_register_inner::<true>(reg, value, cart, gg, true);
    }

    fn write_register_inner<const VT: bool>(
        &mut self,
        reg: u8,
        value: u8,
        cart: &mut Cartridge,
        gg: Option<&GameGenieBios>,
        dma: bool,
    ) {
        self.refresh_open_bus(value, 0xFF);
        let mut reg = reg & 7;
        // Taabou rev. 0 enables NMI before the first vblank, while the
        // 2C02 still holds its control registers in reset. Only this dump
        // opts into the power-up write inhibit on the first visible field.
        if self.frame_count == 0
            && cart.data.quirk == RomQuirk::InhibitFirstFieldPpuWrites
            && matches!(reg, 0 | 1 | 5 | 6)
        {
            return;
        }
        if cart.data.console_type == 1 && (8..=12).contains(&cart.data.vs_ppu_model) && reg <= 1 {
            reg ^= 1; // 2C05 swaps the $2000 and $2001 register selects
        }
        match reg {
            0 => {
                // PPUCTRL
                self.t = (self.t & 0x73FF) | (((value & 0x03) as u16) << 10);
                self.increment32 = (value & 0x04) != 0;
                self.sprite_pat_addr = if (value & 0x08) != 0 { 0x1000 } else { 0x0000 };
                self.bg_pat_addr = if (value & 0x10) != 0 { 0x1000 } else { 0x0000 };
                self.sprite_size8 = (value & 0x20) == 0;
                self.sprite_16 = !self.sprite_size8;
                let new_nmi = (value & 0x80) != 0;
                if new_nmi {
                    // enabling NMI while in vblank triggers a new NMI
                    if !self.nmi_on_vblank && self.in_vblank {
                        self.nmi_asserted = true;
                    }
                } else {
                    self.nmi_asserted = false;
                }
                self.nmi_on_vblank = new_nmi;
            }
            1 => {
                // PPUMASK
                let was_rendering = self.render_enabled();
                self.apply_mask(value);
                if !was_rendering && self.render_enabled() {
                    self.render_start_delay = 2;
                }
                if was_rendering
                    && !self.render_enabled()
                    && (self.scanline < 240 || self.scanline == self.pre_render_scanline())
                {
                    let mut index = self.sec_oam_addr;
                    if self.dot <= 64 {
                        index = ((self.dot + 3) >> 1) as u8; // evaluation propagates through two more even dots
                    } else if self.dot <= 256 {
                        index = (index.wrapping_add(3)) & !3;
                    }
                    self.oam_corruption_index = index & 0x1F;
                    self.oam_corruption_delay = 3;
                }
            }
            2 => {}
            3 => {
                // OAMADDR
                self.oam_addr = value;
            }
            4 => self.write_oam_data::<VT>(value),
            5 => {
                // PPUSCROLL
                if !self.w {
                    self.t = (self.t & 0x7FE0) | ((value >> 3) as u16);
                    self.fine_x = value & 0x07;
                    self.w = true;
                } else {
                    self.t = (self.t & 0x0C1F)
                        | (((value & 0x07) as u16) << 12)
                        | (((value & 0xF8) as u16) << 2);
                    self.w = false;
                }
            }
            6 => {
                // PPUADDR
                if !self.w {
                    self.t = (self.t & 0x00FF)
                        | (u16::from(if self.um6578.is_some() {
                            value
                        } else {
                            value & 0x3f
                        }) << 8);
                    self.w = true;
                } else {
                    self.t = (self.t & 0xFF00) | value as u16;
                    // v is updated ~3 PPU ticks after the second write
                    self.pending_v_update = 3;
                    self.w = false;
                }
            }
            7 => {
                // PPUDATA
                if VT && (self.v & 0x3F00) == 0x3F00 {
                    if let Some(ext) = self.extended.as_deref_mut() {
                        let shifted = dma
                            && self.machine == Machine::Ntsc
                            && cart.data.console_kind == crate::rom::ConsoleKind::Vt03;
                        let index = (self.v as u8).wrapping_sub(u8::from(shifted));
                        ext.write_palette(index, value);
                        self.post_access_bump();
                        if shifted && self.v == 0x4000 {
                            self.v = 0x3F00;
                        }
                        self.addr_bus = self.v & 0x3FFF;
                        return;
                    }
                }
                self.write_vram(cart, gg, self.v, value);
                self.post_access_bump();
                self.addr_bus = self.v & 0x3FFF;
            }
            _ => {}
        }
    }

    fn apply_mask(&mut self, value: u8) {
        self.grayscale_color_mask = if (value & 0x01) != 0 { 0x30 } else { 0x3F };
        self.show_bg_left8 = (value & 0x02) != 0;
        self.show_sprites_left8 = (value & 0x04) != 0;
        self.show_bg = (value & 0x08) != 0;
        self.show_sprites = (value & 0x10) != 0;
        self.tint_bits = if self.stn_lcd { 0 } else { (value >> 5) & 7 };
        self.bg_clip = if self.show_bg {
            if self.show_bg_left8 {
                0
            } else {
                8
            }
        } else {
            256
        };
        self.sprite_clip = if self.show_sprites {
            if self.show_sprites_left8 {
                0
            } else {
                8
            }
        } else {
            256
        };
    }

    fn post_access_bump(&mut self) {
        if self.render_enabled()
            && (self.scanline < 240 || self.scanline == self.pre_render_scanline())
        {
            // $2007 access during rendering performs both increments
            self.bump_horiz();
            self.bump_vert();
        } else {
            self.v = self.v.wrapping_add(if self.increment32 { 32 } else { 1 })
                & if self.um6578.is_some() {
                    0xffff
                } else {
                    0x7fff
                };
        }
    }

    // ------------------------------------------------------------------
    // Persistence
    // ------------------------------------------------------------------

    /// Serializes the full PPU state in canonical save-state order.
    pub fn save_state(&self, w: &mut StateWriter) {
        w.write_bool(self.nmi_on_vblank);
        w.write_bool(self.increment32);
        w.write_u16(self.sprite_pat_addr);
        w.write_u16(self.bg_pat_addr);
        w.write_bool(self.sprite_size8);
        w.write_u8(self.grayscale_color_mask);
        w.write_bool(self.show_bg_left8);
        w.write_bool(self.show_sprites_left8);
        w.write_bool(self.show_bg);
        w.write_bool(self.show_sprites);
        w.write_u8(self.tint_bits);
        w.write_i32(self.render_start_delay);
        w.write_i32(self.bg_clip);
        w.write_i32(self.sprite_clip);
        w.write_bool(self.in_vblank);
        w.write_bool(self.sprite_zero_hit);
        w.write_bool(self.sprite_overflow);
        w.write_bool(self.vblank_just_cleared);
        w.write_bool(self.sprite_zero_hit_delayed);
        w.write_bool(self.sprite_overflow_delayed);
        w.write_u8(self.oam_addr);
        w.write_bytes(&self.oam);
        w.write_bytes(&self.secondary_oam);
        w.write_u8(self.oam_data);
        w.write_u8(self.oam_data_delayed);
        w.write_u16(self.v);
        w.write_u16(self.t);
        w.write_u8(self.fine_x);
        w.write_bool(self.w);
        w.write_i32(self.pending_v_update);
        w.write_u8(self.read_buffer);
        w.write_u8(self.ppu_bus_data);
        w.write_i32(self.pending2007_read);
        w.write_i32(self.read2007_cooldown);
        w.write_bool(self.ale_read_collision_pending);
        w.write_u8(self.ppu_open_bus);
        w.write_i32(self.scanline);
        w.write_i32(self.dot);
        w.write_bool(self.odd_frame);
        w.write_i64(self.frame_count);
        w.write_bool(self.frame_complete);
        w.write_u8(self.nt_byte);
        w.write_u8(self.at_byte);
        w.write_u8(self.bg_lo);
        w.write_u8(self.bg_hi);
        w.write_u16(self.bg_shift_lo);
        w.write_u16(self.bg_shift_hi);
        w.write_u8(self.at_shift_lo);
        w.write_u8(self.at_shift_hi);
        w.write_u8(self.at_latch_lo);
        w.write_u8(self.at_latch_hi);
        w.write_bytes(&self.sprite_x);
        w.write_bytes(&self.sprite_attribs);
        w.write_bytes(&self.sprite_pat_lo);
        w.write_bytes(&self.sprite_pat_hi);
        w.write_bool(self.s0_on_cur_scanline);
        w.write_bool(self.s0_on_next_scanline);
        w.write_u8(self.sprite_y);
        w.write_u8(self.sprite_index);
        w.write_bool(self.sprite_in_range);
        w.write_bool(self.oam_corruption_pending);
        w.write_i32(self.oam_corruption_delay);
        w.write_u8(self.oam_corruption_index);
        w.write_i32(self.copy_sprite_signal);
        w.write_bool(self.oam_addr_overflow);
        w.write_bool(self.sec_oam_addr_overflow);
        w.write_bool(self.overflow_detection);
        w.write_u8(self.sec_oam_addr);
        w.write_bytes(&self.vram[..]);
        w.write_bytes(&self.palette_ram);
        w.write_u16(self.addr_bus);
    }

    // A frame-boundary snapshot normally has its last bus refresh in the
    // previous frame. Only charged bits with a different age need a trailer.
    fn default_bus_stamp(&self) -> i64 {
        self.frame_count.saturating_sub(1).max(0)
    }

    pub(crate) fn save_overclock_latch(&self, w: &mut StateWriter) {
        if self.scanline > 240 {
            let (before, after) = self.effective_overclock();
            w.write_bytes(b"PPOC");
            w.write_u16(before as u16);
            w.write_u16(after as u16);
        }
    }

    pub(crate) fn load_overclock_latch(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        if r.consume_prefix(b"PPOC") {
            let before = i32::from(r.read_u16()?).clamp(0, Self::MAX_OVERCLOCK_LINES);
            let after = i32::from(r.read_u16()?).clamp(0, Self::MAX_OVERCLOCK_LINES);
            self.active_overclock = Some((before, after));
        }
        Ok(())
    }

    pub(crate) fn save_bus_decay(&self, w: &mut StateWriter) {
        let default = self.default_bus_stamp();
        if self.open_bus_stamp.iter().enumerate().any(|(bit, stamp)| {
            self.ppu_open_bus & (1 << bit) != 0 && *stamp != default
        }) {
            w.write_bytes(b"PPUD");
            for stamp in self.open_bus_stamp {
                w.write_u8(self.frame_count.saturating_sub(stamp).clamp(0, 255) as u8);
            }
        }
    }

    pub(crate) fn load_bus_decay(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        if r.consume_prefix(b"PPUD") {
            for stamp in &mut self.open_bus_stamp {
                *stamp = self.frame_count.saturating_sub(i64::from(r.read_u8()?));
            }
        }
        Ok(())
    }

    pub(crate) fn save_vt_state(&self, w: &mut StateWriter) {
        w.write_bool(self.skip_at_frame_end);
        for stamp in self.open_bus_stamp {
            w.write_i64(stamp);
        }
        w.write_i32(self.ext_scanline);
        w.write_u8(self.ext_count as u8);
        for i in 0..self.ext_count {
            w.write_u8(self.ext_x[i] as u8);
            w.write_u8(self.ext_attr[i]);
            w.write_u8(self.ext_pat_lo[i]);
            w.write_u8(self.ext_pat_hi[i]);
        }
        for &pixel in self.framebuffer.iter() {
            w.write_u32(pixel);
        }
    }

    pub(crate) fn load_vt_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.skip_at_frame_end = r.read_bool()?;
        for stamp in &mut self.open_bus_stamp {
            *stamp = r.read_i64()?;
        }
        self.ext_scanline = r.read_i32()?;
        self.ext_count = usize::from(r.read_u8()?);
        if self.ext_count > self.ext_x.len() {
            return Err(crate::EmuError::corrupt_state("Invalid VT sprite count."));
        }
        for i in 0..self.ext_count {
            self.ext_x[i] = i32::from(r.read_u8()?);
            self.ext_attr[i] = r.read_u8()?;
            self.ext_pat_lo[i] = r.read_u8()?;
            self.ext_pat_hi[i] = r.read_u8()?;
        }
        for pixel in self.framebuffer.iter_mut() {
            *pixel = r.read_u32()?;
        }
        Ok(())
    }

    pub(crate) fn save_extended_state(&self, w: &mut StateWriter) {
        if let Some(ext) = self.extended.as_deref() {
            ext.save(w, self.ext_count);
        }
    }

    pub(crate) fn load_extended_state(
        &mut self,
        r: &mut StateReader<'_>,
        has_extended_state: bool,
    ) -> EmuResult<()> {
        if let Some(ext) = self.extended.as_deref_mut() {
            if has_extended_state {
                ext.load(r, self.ext_count)?;
            } else {
                *ext = ExtendedPpu {
                    vt369: ext.vt369.take(),
                    vt03_colors: ext.vt03_colors,
                    ..ExtendedPpu::default()
                };
            }
        }
        Ok(())
    }

    pub(crate) fn reset_vt_runtime(&mut self) {
        self.open_bus_stamp.fill(self.frame_count);
        self.skip_at_frame_end = false;
        self.ext_count = 0;
        self.framebuffer.fill(0);
        self.raw_pixels.fill(0);
        self.has_raw_frame = false;
        self.raw_frame_building = false;
        self.composite_phase = 0;
        self.prev_composite_phase = 0;
    }

    pub(crate) fn open_bus_stamp(&self) -> [i64; 8] {
        self.open_bus_stamp
    }

    pub(crate) fn set_open_bus_stamp(&mut self, stamp: [i64; 8]) {
        self.open_bus_stamp = stamp;
    }

    /// Restores the PPU state written by [`Ppu::save_state`].
    pub fn load_state(&mut self, r: &mut StateReader<'_>, version: i32) -> EmuResult<()> {
        self.nmi_on_vblank = r.read_bool()?;
        self.increment32 = r.read_bool()?;
        self.sprite_pat_addr = r.read_u16()?;
        self.bg_pat_addr = r.read_u16()?;
        self.sprite_size8 = r.read_bool()?;
        self.sprite_16 = !self.sprite_size8;
        self.grayscale_color_mask = r.read_u8()?;
        self.show_bg_left8 = r.read_bool()?;
        self.show_sprites_left8 = r.read_bool()?;
        self.show_bg = r.read_bool()?;
        self.show_sprites = r.read_bool()?;
        self.tint_bits = r.read_u8()?;
        if self.stn_lcd {
            self.tint_bits = 0;
        }
        self.render_start_delay = r.read_i32()?;
        self.bg_clip = r.read_i32()?;
        self.sprite_clip = r.read_i32()?;
        self.in_vblank = r.read_bool()?;
        self.sprite_zero_hit = r.read_bool()?;
        self.sprite_overflow = r.read_bool()?;
        self.vblank_just_cleared = r.read_bool()?;
        self.sprite_zero_hit_delayed = r.read_bool()?;
        self.sprite_overflow_delayed = r.read_bool()?;
        self.oam_addr = r.read_u8()?;
        r.read_into(&mut self.oam)?;
        r.read_into(&mut self.secondary_oam)?;
        self.oam_data = r.read_u8()?;
        self.oam_data_delayed = r.read_u8()?;
        self.v = r.read_u16()?;
        self.t = r.read_u16()?;
        self.fine_x = r.read_u8()?;
        self.w = r.read_bool()?;
        self.pending_v_update = r.read_i32()?;
        self.read_buffer = r.read_u8()?;
        self.ppu_bus_data = r.read_u8()?;
        self.pending2007_read = r.read_i32()?;
        self.read2007_cooldown = if version >= 9 { r.read_i32()? } else { 0 };
        self.ale_read_collision_pending = r.read_bool()?;
        self.ppu_open_bus = r.read_u8()?;
        self.scanline = r.read_i32()?;
        self.dot = r.read_i32()?;
        self.odd_frame = r.read_bool()?;
        self.frame_count = r.read_i64()?;
        self.open_bus_stamp = [self.default_bus_stamp(); 8];
        self.frame_complete = r.read_bool()?;
        self.nt_byte = r.read_u8()?;
        self.at_byte = r.read_u8()?;
        self.bg_lo = r.read_u8()?;
        self.bg_hi = r.read_u8()?;
        self.bg_shift_lo = r.read_u16()?;
        self.bg_shift_hi = r.read_u16()?;
        self.at_shift_lo = r.read_u8()?;
        self.at_shift_hi = r.read_u8()?;
        self.at_latch_lo = r.read_u8()?;
        self.at_latch_hi = r.read_u8()?;
        r.read_into(&mut self.sprite_x)?;
        r.read_into(&mut self.sprite_attribs)?;
        r.read_into(&mut self.sprite_pat_lo)?;
        r.read_into(&mut self.sprite_pat_hi)?;
        self.s0_on_cur_scanline = r.read_bool()?;
        self.s0_on_next_scanline = r.read_bool()?;
        self.sprite_y = r.read_u8()?;
        self.sprite_index = r.read_u8()?;
        self.sprite_in_range = r.read_bool()?;
        self.oam_corruption_pending = r.read_bool()?;
        self.oam_corruption_delay = r.read_i32()?;
        self.oam_corruption_index = r.read_u8()?;
        self.copy_sprite_signal = r.read_i32()?;
        self.oam_addr_overflow = r.read_bool()?;
        self.sec_oam_addr_overflow = r.read_bool()?;
        self.overflow_detection = r.read_bool()?;
        self.sec_oam_addr = r.read_u8()?;
        let vram_len = if version >= 10 { 4096 } else { 2048 };
        r.read_into(&mut self.vram[..vram_len])?;
        r.read_into(&mut self.palette_ram)?;
        self.addr_bus = r.read_u16()?;
        self.ext_scanline = -1; // unlimited-sprites cache is per-scanline
        self.composite_phase = 0;
        self.prev_composite_phase = 0;
        if self.scanline <= 240 {
            self.active_overclock = None;
        } else {
            // Legacy snapshots without a PPOC trailer predate BeforeNmi, so their
            // in-flight frame always used before = 0 (overridden if PPOC follows).
            let before = 0;
            let mut after = self.overclock_extra_lines.clamp(0, Self::MAX_OVERCLOCK_LINES);
            let base_pre = self.base_pre_render_scanline();
            if self.scanline > base_pre + after {
                // Restoring a legacy state captured inside higher-overclock scanlines
                // onto a lower-overclock host: schedule a full pre-render line
                // on the next scanline so VBL/sprite flags and scroll state
                // reset cleanly before adopting the new overclock on line 0.
                after = (self.scanline + 1) - base_pre;
            }
            self.active_overclock = Some((before, after));
        }
        Ok(())
    }
}

fn reverse_bits(v: u8) -> u8 {
    let v = ((v & 0xF0) >> 4) | ((v & 0x0F) << 4);
    let v = ((v & 0xCC) >> 2) | ((v & 0x33) << 2);
    ((v & 0xAA) >> 1) | ((v & 0x55) << 1)
}
