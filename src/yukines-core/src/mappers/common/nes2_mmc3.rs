//! Shared MMC3 cores and window helpers for NES 2.0 MMC3-derivative boards
//! (`boards/mmc3.c` and `boards/asic_mmc3.c`).

use crate::error::EmuResult;
use crate::mappers::common::ax5202p::Ax5202pIrq;
use crate::mappers::PpuBusCtx;
use crate::ppu::Mirroring;
use crate::rom::{quirks, CartData};
use crate::savestate::{StateReader, StateWriter};

/// `MMC3_TYPE_NEC`: `$C000 = 00` fires a single IRQ.
pub(crate) const MMC3_TYPE_NEC: u8 = 0;
/// `MMC3_TYPE_SHARP`: continuous IRQs and `$A001`-gated WRAM.
pub(crate) const MMC3_TYPE_SHARP: u8 = 1;
/// `MMC3_TYPE_AX5202P`: WRAM access does not depend on `$A001` D7.
pub(crate) const MMC3_TYPE_AX5202P: u8 = 3;

/// Where one 1 KiB CHR page comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChrSrc {
    /// Main CHR chip (`ChrSlot` 0).
    Chip(i32),
    /// Board-private CHR RAM (`setchr1r(0x10, ...)`).
    Ram(i32),
}

/// What sits at `$6000-$7FFF` on a NES 2.0 MMC3 board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LowMap {
    /// Unmapped (`CartBR` zero page or open bus depending on board).
    Nothing,
    /// Board-private WRAM page (8 KiB page index).
    Wram(i32),
    /// PRG ROM 8 KiB bank (`setprg8(0x6000, ...)`).
    Prg(i32),
}

/// `$A000` D0 mirroring (`1` = Horizontal, `0` = Vertical).
pub(crate) fn mirror_from_a000(value: u8) -> Mirroring {
    if (value & 1) != 0 {
        Mirroring::Horizontal
    } else {
        Mirroring::Vertical
    }
}

/// Mirroring codes (`0` = H, `1` = V, `2` = SingleLow, `3` = SingleHigh).
pub(crate) fn mirror_from_code(code: u8) -> Mirroring {
    match code {
        0 => Mirroring::Horizontal,
        1 => Mirroring::Vertical,
        2 => Mirroring::SingleLow,
        3 => Mirroring::SingleHigh,
        _ => Mirroring::FourScreen,
    }
}

/// Inverse of [`mirror_from_code`].
pub(crate) fn mirror_code(mirror: Mirroring) -> u8 {
    match mirror {
        Mirroring::Horizontal => 0,
        Mirroring::Vertical => 1,
        Mirroring::SingleLow => 2,
        Mirroring::SingleHigh => 3,
        Mirroring::FourScreen => 4,
    }
}

/// Shared NES 2.0 MMC3 register file, whole-scanline IRQ counter, and PRG/CHR window table.
///
/// Covers both `boards/mmc3.c` (legacy) and `boards/asic_mmc3.c` (modern ASIC)
/// semantics so individual NES 2.0 MMC3 boards only declare their own outer
/// registers and bank-wrapping logic.
#[derive(Clone, Debug)]
pub(crate) struct Nes2Mmc3Core {
    pub(crate) cmd: u8,
    pub(crate) regs: [u8; 8],
    pub(crate) a000b: u8,
    pub(crate) a001b: u8,
    pub(crate) irq_latch: u8,
    pub(crate) irq_count: u8,
    pub(crate) irq_reload: bool,
    pub(crate) irq_enabled: bool,
    pub(crate) ax5202p: Option<Ax5202pIrq>,
    pub(crate) irq_asserted: bool,
    /// `isRevB` (`true` for Sharp/AX5202P, `false` for NEC).
    pub(crate) rev_b: bool,
    /// Active `MMC3_type` (`MMC3_TYPE_NEC`, `MMC3_TYPE_SHARP`, `MMC3_TYPE_AX5202P`).
    pub(crate) mmc3_type: u8,
    /// Four 8 KiB PRG windows (`$8000`, `$A000`, `$C000`, `$E000`).
    pub(crate) prg8: [i32; 4],
    /// Eight 1 KiB CHR windows (`$0000..$1FFF`).
    pub(crate) chr1k: [ChrSrc; 8],
    /// Main-chip CHR writability (`SetupCartCHRMapping`).
    pub(crate) chr_writable: bool,
    /// `$6000-$7FFF` mapping state.
    pub(crate) low: LowMap,
    /// Cached mirroring state.
    pub(crate) mirror: Mirroring,
}

impl Nes2Mmc3Core {
    pub(crate) fn new(mmc3_type: u8, mirror: Mirroring) -> Nes2Mmc3Core {
        Nes2Mmc3Core {
            cmd: 0,
            regs: [0, 2, 4, 5, 6, 7, 0, 1],
            a000b: 0,
            a001b: 0,
            irq_latch: 0,
            irq_count: 0,
            irq_reload: false,
            irq_enabled: false,
            ax5202p: None,
            irq_asserted: false,
            rev_b: mmc3_type != MMC3_TYPE_NEC,
            mmc3_type,
            prg8: [0, 1, 0xFE, 0xFF],
            chr1k: [ChrSrc::Chip(0); 8],
            chr_writable: true,
            low: LowMap::Nothing,
            mirror,
        }
    }

    /// Resets the MMC3 register file to power-on defaults.
    pub(crate) fn reset_regs(&mut self) {
        if let Some(irq) = &mut self.ax5202p {
            *irq = Ax5202pIrq::default();
        }
        self.cmd = 0;
        self.regs = [0, 2, 4, 5, 6, 7, 0, 1];
        self.a000b = 0;
        self.a001b = 0;
        self.irq_latch = 0;
        self.irq_count = 0;
        self.irq_reload = false;
        self.irq_enabled = false;
        self.irq_asserted = false;
    }

    /// `MMC3_getPRGBank` for 8 KiB slot `0..=3`.
    pub(crate) fn prg_bank(&self, slot: u8) -> i32 {
        let mut bank = i32::from(slot & 3);
        if (self.cmd & 0x40) != 0 && (bank & 1) == 0 {
            bank ^= 2;
        }
        if (bank & 2) != 0 {
            0xFE | (bank & 1)
        } else {
            i32::from(self.regs[6 | (bank & 1) as usize])
        }
    }

    /// `MMC3_getCHRBank` for 1 KiB slot `0..=7`.
    pub(crate) fn chr_bank(&self, slot: u8) -> i32 {
        let mut bank = i32::from(slot & 7);
        if (self.cmd & 0x80) != 0 {
            bank ^= 4;
        }
        if (bank & 4) != 0 {
            i32::from(self.regs[(bank - 2) as usize])
        } else {
            (i32::from(self.regs[(bank >> 1) as usize]) & !1) | (bank & 1)
        }
    }

    pub(crate) fn tick_ax5202p(&mut self) {
        if let Some(irq) = &mut self.ax5202p {
            irq.tick();
        }
    }

    pub(crate) fn clock_ppu(&mut self, addr: u16, ctx: &crate::mappers::PpuBusCtx) {
        if let Some(irq) = &mut self.ax5202p {
            if irq.clock(addr, &mut self.irq_count, self.irq_latch, &mut self.irq_reload)
                && self.irq_enabled
            {
                self.irq_asserted = true;
            }
        } else if ctx.rendered_hblank() {
            self.clock_irq_counter();
        }
    }

    /// Standard `$8000-$BFFF` register write (`MMC3_CMDWrite`).
    pub(crate) fn write_cmd(&mut self, addr: u16, value: u8) {
        match addr & 0xE001 {
            0x8000 => self.cmd = value,
            0x8001 => self.regs[usize::from(self.cmd & 7)] = value,
            0xA000 => self.a000b = value,
            0xA001 => self.a001b = value,
            _ => {}
        }
    }

    /// Standard `$C000-$FFFF` IRQ register write (`MMC3_IRQWrite`).
    pub(crate) fn write_irq(&mut self, addr: u16, value: u8) {
        match addr & 0xE001 {
            0xC000 => self.irq_latch = value,
            0xC001 => {
                if let Some(irq) = &mut self.ax5202p {
                    irq.request(&mut self.irq_count);
                } else {
                    self.irq_reload = true;
                    self.irq_count = 0;
                }
            }
            0xE000 => {
                self.irq_enabled = false;
                self.irq_asserted = false;
            }
            0xE001 => self.irq_enabled = true,
            _ => {}
        }
    }

    /// Combined `$8000-$FFFF` write (`MMC3_writeReg`). Returns `true` when
    /// `addr < $C000` (meaning windows should be re-synced).
    pub(crate) fn write_reg(&mut self, addr: u16, value: u8) -> bool {
        if addr < 0xC000 {
            self.write_cmd(addr, value);
            true
        } else {
            self.write_irq(addr, value);
            false
        }
    }

    /// CHR pages updated by a single MMC3 command, before changing the command latch.
    /// Some boards change the outer mask after power-on without refreshing the pages.
    pub(crate) fn chr_update_mask(&self, addr: u16, value: u8) -> u8 {
        match addr & 0xE001 {
            0x8000 if (self.cmd ^ value) & 0x80 != 0 => 0xFF,
            0x8001 => {
                let pages: u8 = match self.cmd & 7 {
                    0 => 3,
                    1 => 12,
                    n @ 2..=5 => 1 << (n + 2),
                    _ => 0,
                };
                if self.cmd & 0x80 != 0 {
                    pages.rotate_left(4)
                } else {
                    pages
                }
            }
            _ => 0,
        }
    }

    /// Only boards that probe the visible PRG after bank changes opt in.
    pub(crate) fn needs_extra_irq_clock(&self, cart: &CartData) -> bool {
        quirks::mmc3_extra_irq_clock(|addr| self.read_prg(cart, addr))
    }

    pub(crate) fn clock_hblank_irq(&mut self, ctx: &PpuBusCtx, extra_clock: bool) {
        if ctx.rendered_hblank() {
            if extra_clock && ctx.scanline == quirks::MMC3_EXTRA_IRQ_SCANLINE {
                self.clock_irq_counter();
            }
            self.clock_irq_counter();
        }
    }

    /// Single clock edge of the MMC3 scanline counter.
    pub(crate) fn clock_irq_counter(&mut self) {
        let old = self.irq_count;
        let reload = self.irq_reload;
        if old == 0 || reload {
            self.irq_count = self.irq_latch;
            self.irq_reload = false;
        } else {
            self.irq_count = self.irq_count.wrapping_sub(1);
        }
        if (old != 0 || reload || self.rev_b) && self.irq_count == 0 && self.irq_enabled {
            self.irq_asserted = true;
        }
    }

    /// Whether `asic_mmc3.c` permits WRAM reads (gated by `$A001` D7 unless AX5202P).
    pub(crate) fn asic_wram_readable(&self) -> bool {
        self.mmc3_type == MMC3_TYPE_AX5202P || (self.a001b & 0x80) != 0
    }

    /// Whether `asic_mmc3.c` permits WRAM / outer-register writes.
    ///
    /// AX5202P ignores `$A001` D7 (enable), but D6 (write-protect) still blocks writes.
    pub(crate) fn asic_wram_writable(&self) -> bool {
        ((self.a001b & 0x80) != 0 || self.mmc3_type == MMC3_TYPE_AX5202P)
            && (self.a001b & 0x40) == 0
    }

    // ---- window setters ----

    pub(crate) fn set_prg8(&mut self, addr: u16, bank: i32) {
        if addr == 0x6000 {
            self.low = LowMap::Prg(bank);
        } else {
            self.prg8[((addr >> 13) & 3) as usize] = bank;
        }
    }

    pub(crate) fn set_prg16(&mut self, addr: u16, bank: i32) {
        let slot = (((addr >> 13) & 3) as usize).min(2);
        self.prg8[slot] = bank * 2;
        self.prg8[slot + 1] = bank * 2 + 1;
    }

    pub(crate) fn set_prg32(&mut self, bank: i32) {
        for (i, slot) in self.prg8.iter_mut().enumerate() {
            *slot = bank * 4 + i as i32;
        }
    }

    pub(crate) fn set_chr1(&mut self, addr: u16, bank: i32) {
        self.chr1k[((addr >> 10) & 7) as usize] = ChrSrc::Chip(bank);
    }

    pub(crate) fn set_chr2(&mut self, addr: u16, bank: i32) {
        let slot = (((addr >> 10) & 7) as usize).min(6);
        self.chr1k[slot] = ChrSrc::Chip(bank * 2);
        self.chr1k[slot + 1] = ChrSrc::Chip(bank * 2 + 1);
    }

    pub(crate) fn set_chr4(&mut self, addr: u16, bank: i32) {
        let slot = (((addr >> 10) & 7) as usize).min(4);
        for i in 0..4 {
            self.chr1k[slot + i] = ChrSrc::Chip(bank * 4 + i as i32);
        }
    }

    pub(crate) fn set_chr8(&mut self, bank: i32) {
        for (i, slot) in self.chr1k.iter_mut().enumerate() {
            *slot = ChrSrc::Chip(bank * 8 + i as i32);
        }
    }

    pub(crate) fn sync_prg(&mut self, and: i32, or: i32) {
        for slot in 0..4u8 {
            self.prg8[usize::from(slot)] = (self.prg_bank(slot) & and) | or;
        }
    }

    pub(crate) fn sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            self.chr1k[usize::from(slot)] = ChrSrc::Chip((self.chr_bank(slot) & and) | or);
        }
    }

    pub(crate) fn sync_mirror(&mut self, cart: &mut CartData) {
        self.mirror = mirror_from_a000(self.a000b);
        cart.mirroring = self.mirror;
    }

    pub(crate) fn set_mirror(&mut self, cart: &mut CartData, mirror: Mirroring) {
        self.mirror = mirror;
        cart.mirroring = mirror;
    }

    // ---- memory access ----

    pub(crate) fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let slot = ((addr >> 13) & 3) as usize;
        cart.read_prg_bank(self.prg8[slot], 8192, usize::from(addr & 0x1FFF))
    }

    pub(crate) fn read_chr(&self, cart: &CartData, chr_ram: &[u8], addr: u16) -> u8 {
        let offset = usize::from(addr & 0x3FF);
        match self.chr1k[((addr >> 10) & 7) as usize] {
            ChrSrc::Chip(bank) => cart.read_chr_bank(bank, 1024, offset),
            ChrSrc::Ram(bank) => {
                if chr_ram.is_empty() {
                    0
                } else {
                    let banks = (chr_ram.len() / 1024).max(1) as i32;
                    let idx = bank.rem_euclid(banks) as usize * 1024 + offset;
                    chr_ram.get(idx).copied().unwrap_or(0)
                }
            }
        }
    }

    pub(crate) fn write_chr(&self, cart: &mut CartData, chr_ram: &mut [u8], addr: u16, value: u8) {
        let offset = usize::from(addr & 0x3FF);
        match self.chr1k[((addr >> 10) & 7) as usize] {
            ChrSrc::Chip(bank) => {
                if cart.chr_is_ram && self.chr_writable && !cart.chr.is_empty() {
                    let banks = (cart.chr.len() / 1024).max(1) as i32;
                    let idx = bank.rem_euclid(banks) as usize * 1024 + offset;
                    if let Some(cell) = cart.chr.get_mut(idx) {
                        *cell = value;
                    }
                }
            }
            ChrSrc::Ram(bank) => {
                if !chr_ram.is_empty() {
                    let banks = (chr_ram.len() / 1024).max(1) as i32;
                    let idx = bank.rem_euclid(banks) as usize * 1024 + offset;
                    if let Some(cell) = chr_ram.get_mut(idx) {
                        *cell = value;
                    }
                }
            }
        }
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.cmd);
        w.write_bytes(&self.regs);
        w.write_u8(self.a000b);
        w.write_u8(self.a001b);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_count);
        w.write_bool(self.irq_reload);
        w.write_bool(self.irq_enabled);
        w.write_bool(self.irq_asserted);
        w.write_bool(self.rev_b);
        w.write_u8(self.mmc3_type);
        for p in self.prg8 {
            w.write_i32(p);
        }
        for c in self.chr1k {
            match c {
                ChrSrc::Chip(b) => {
                    w.write_u8(0);
                    w.write_i32(b);
                }
                ChrSrc::Ram(b) => {
                    w.write_u8(1);
                    w.write_i32(b);
                }
            }
        }
        w.write_bool(self.chr_writable);
        match self.low {
            LowMap::Nothing => {
                w.write_u8(0);
                w.write_i32(0);
            }
            LowMap::Wram(p) => {
                w.write_u8(1);
                w.write_i32(p);
            }
            LowMap::Prg(p) => {
                w.write_u8(2);
                w.write_i32(p);
            }
        }
        w.write_u8(mirror_code(self.mirror));
        if let Some(irq) = &self.ax5202p {
            irq.save(w);
        }
    }

    pub(crate) fn load(&mut self, cart: &mut CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.cmd = r.read_u8()?;
        r.read_into(&mut self.regs)?;
        self.a000b = r.read_u8()?;
        self.a001b = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_count = r.read_u8()?;
        self.irq_reload = r.read_bool()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_asserted = r.read_bool()?;
        self.rev_b = r.read_bool()?;
        self.mmc3_type = r.read_u8()?;
        for p in &mut self.prg8 {
            *p = r.read_i32()?;
        }
        for c in &mut self.chr1k {
            let tag = r.read_u8()?;
            let b = r.read_i32()?;
            *c = if tag == 1 {
                ChrSrc::Ram(b)
            } else {
                ChrSrc::Chip(b)
            };
        }
        self.chr_writable = r.read_bool()?;
        let low_tag = r.read_u8()?;
        let low_val = r.read_i32()?;
        self.low = match low_tag {
            1 => LowMap::Wram(low_val),
            2 => LowMap::Prg(low_val),
            _ => LowMap::Nothing,
        };
        self.mirror = mirror_from_code(r.read_u8()?);
        cart.mirroring = self.mirror;
        if let Some(irq) = &mut self.ax5202p {
            irq.load(r, self.irq_reload)?;
        }
        Ok(())
    }
}
