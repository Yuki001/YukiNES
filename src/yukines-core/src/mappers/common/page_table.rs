//! Shared 1 KiB PRG / 1 KiB CHR page table for NES 2.0 standalone boards.
//!
//! Page-table bank mapping helpers for 2/4/8/16/32 KiB PRG and 1/2/4/8 KiB CHR windows
//! page table over power-of-two padded ROM sizes (`uppow2`), where reads past
//! the unpadded tail return `$FF` and unmapped slots read `0`.

use crate::error::EmuResult;
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Dot at which the once-per-line horizontal-blanking hook runs.
pub(crate) const HBLANK_DOT: i32 = 280;

/// Highest power of two that is `>= value` (`uppow2` in `ines.c`).
pub(crate) fn pow2_ceil(value: usize) -> usize {
    let mut size = 1usize;
    while size < value {
        size <<= 1;
    }
    size
}

/// Mirroring codes: `MI_H = 0`, `MI_V = 1`, `MI_0 = 2`, `MI_1 = 3`.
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
pub(crate) fn code_from_mirroring(mirror: Mirroring) -> u8 {
    match mirror {
        Mirroring::Horizontal => 0,
        Mirroring::Vertical => 1,
        Mirroring::SingleLow => 2,
        Mirroring::SingleHigh => 3,
        Mirroring::FourScreen => 4,
    }
}

/// Where a 1 KiB CPU page comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PrgSrc {
    /// PRG ROM; reads past the padded tail return `$FF`.
    Rom,
    /// Cartridge work RAM (`$10` chip).
    Wram,
    /// A cleared page (`nothing` in `cart.c`).
    Zero,
}

/// One 1 KiB CPU page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PrgPage {
    pub(crate) src: PrgSrc,
    /// Byte offset inside the source.
    pub(crate) base: usize,
}

impl PrgPage {
    pub(crate) const ZERO: PrgPage = PrgPage {
        src: PrgSrc::Zero,
        base: 0,
    };
}

/// Where a 1 KiB CHR page comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChrSrc {
    /// The main CHR chip (ROM, or cartridge CHR RAM when there is no CHR ROM).
    Cart,
    /// A cleared page.
    Zero,
}

/// One 1 KiB CHR page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChrPage {
    pub(crate) src: ChrSrc,
    /// Byte offset inside the cartridge CHR image.
    pub(crate) base: usize,
    /// `PPUCHRRAM` writability bit for this page.
    pub(crate) writable: bool,
}

impl ChrPage {
    pub(crate) const ZERO: ChrPage = ChrPage {
        src: ChrSrc::Zero,
        base: 0,
        writable: false,
    };
}

/// Unified 1 KiB PRG (`$0000-$FFFF`, indexed by `addr >> 10`) and 1 KiB CHR
/// (`$0000-$1FFF`) page table plus optional 2 KiB nametable wiring.
#[derive(Clone, Debug)]
pub(crate) struct PageTable {
    /// Power-of-two padded PRG ROM size (`PRGsize[0]`).
    pub(crate) prg_size: usize,
    /// PRG ROM size in 16 KiB units (`ROM_size` in `ines.c`).
    pub(crate) prg_units: u32,
    /// Power-of-two padded CHR ROM size, or the CHR RAM size (`CHRsize[0]`).
    pub(crate) chr_size: usize,
    /// CHR ROM size in 8 KiB units (`VROM_size`), `0` for CHR RAM.
    pub(crate) chr_units: u32,
    /// Size of the `$10` work-RAM chip (`PRGsize[0x10]`).
    pub(crate) wram_size: usize,
    /// `CHRram[0]`: whether the main CHR chip is RAM.
    pub(crate) chr_chip_ram: bool,
    /// Global CHR write enable (`PPUCHRRAM` fallback when not overridden per-page).
    pub(crate) chr_writable: bool,
    /// 1 KiB CPU pages covering `$0000-$FFFF` (index `addr >> 10`).
    pub(crate) prg: [PrgPage; 64],
    /// 1 KiB CHR pages covering `$0000-$1FFF`.
    pub(crate) chr: [ChrPage; 8],
    /// `$2000-$2FFF` page wiring for boards with independent nametable pages.
    pub(crate) nt_page: [u8; 4],
    /// Two physical 1 KiB nametable pages.
    pub(crate) nt_ram: [u8; 2048],
    /// Current mirroring mode.
    pub(crate) mirror: Mirroring,
    /// Mirroring code (`0` = H, `1` = V, `2` = 0, `3` = 1).
    pub(crate) mirror_code: u8,
}

impl PageTable {
    /// Creates a page table sized from `cart` (with `wram_size = cart.wram.len().max(8192)`).
    pub(crate) fn new(cart: &CartData) -> PageTable {
        let chr_size = if cart.chr_is_ram {
            cart.chr.len()
        } else {
            pow2_ceil(cart.chr.len())
        };
        PageTable {
            prg_size: pow2_ceil(cart.prg.len().max(8192)),
            prg_units: (cart.prg.len() / 16384) as u32,
            chr_size: chr_size.max(8192),
            chr_units: if cart.chr_is_ram {
                0
            } else {
                // Short NES 2.0 chips (e.g. 2 KiB RT-01) are still ROM.
                // Zero is reserved for boards with writable pattern RAM.
                cart.chr.len().div_ceil(8192) as u32
            },
            wram_size: cart.wram.len().max(8192),
            chr_chip_ram: cart.chr_is_ram,
            chr_writable: cart.chr_is_ram,
            prg: [PrgPage::ZERO; 64],
            chr: [ChrPage::ZERO; 8],
            nt_page: [0; 4],
            nt_ram: [0; 2048],
            mirror: cart.mirroring,
            mirror_code: code_from_mirroring(cart.mirroring),
        }
    }

    /// Programs `size` bytes of PRG ROM at `at` (`setprg2/4/8/16/32`).
    pub(crate) fn set_prg(&mut self, at: u16, bank: i32, size: usize) {
        let start = usize::from(at >> 10);
        if size <= self.prg_size {
            let count = (self.prg_size / size).max(1) as u32;
            let base = (bank as u32 & (count - 1)) as usize * size;
            for offset in 0..size / 1024 {
                self.prg[start + offset] = PrgPage {
                    src: PrgSrc::Rom,
                    base: base + offset * 1024,
                };
            }
        } else {
            let mask2 = (self.prg_size / 2048).max(1) as u32 - 1;
            let shift = (size / 2048).trailing_zeros();
            for page in 0..size / 2048 {
                let index = ((bank as u32) << shift).wrapping_add(page as u32) & mask2;
                let base = index as usize * 2048;
                let slot = start + page * 2;
                self.prg[slot] = PrgPage {
                    src: PrgSrc::Rom,
                    base,
                };
                self.prg[slot + 1] = PrgPage {
                    src: PrgSrc::Rom,
                    base: base + 1024,
                };
            }
        }
    }

    /// `setprg2(0, A, V)`.
    pub(crate) fn set_prg2(&mut self, at: u16, bank: i32) {
        self.set_prg(at, bank, 2048);
    }

    /// `setprg4(0, A, V)`.
    pub(crate) fn set_prg4(&mut self, at: u16, bank: i32) {
        self.set_prg(at, bank, 4096);
    }

    /// `setprg8(0, A, V)`.
    pub(crate) fn set_prg8(&mut self, at: u16, bank: i32) {
        self.set_prg(at, bank, 8192);
    }

    /// `setprg16(0, A, V)`.
    pub(crate) fn set_prg16(&mut self, at: u16, bank: i32) {
        self.set_prg(at, bank, 16384);
    }

    /// `setprg32(0, A, V)`.
    pub(crate) fn set_prg32(&mut self, at: u16, bank: i32) {
        self.set_prg(at, bank, 32768);
    }

    /// `setprg*r(0x10, A, V)`: maps a window into the `$10` work-RAM chip.
    pub(crate) fn set_prg_ram(&mut self, at: u16, bank: i32, size: usize) {
        let start = usize::from(at >> 10);
        let count = (self.wram_size / size).max(1) as u32;
        let base = (bank as u32 & (count - 1)) as usize * size;
        for offset in 0..size / 1024 {
            self.prg[start + offset] = PrgPage {
                src: PrgSrc::Wram,
                base: base + offset * 1024,
            };
        }
    }

    /// Programs `size` bytes of CHR at `at` (`setchr1/2/4/8`).
    pub(crate) fn set_chr(&mut self, at: u16, bank: i32, size: usize) {
        self.set_chr_with_writable(at, bank, size, self.chr_chip_ram);
    }

    /// Programs `size` bytes of CHR at `at` with an explicit per-page writability bit.
    pub(crate) fn set_chr_with_writable(
        &mut self,
        at: u16,
        bank: i32,
        size: usize,
        writable: bool,
    ) {
        let start = usize::from((at >> 10) & 7);
        let count = (self.chr_size / size).max(1) as u32;
        let base = (bank as u32 & (count - 1)) as usize * size;
        for offset in 0..size / 1024 {
            self.chr[(start + offset) & 7] = ChrPage {
                src: ChrSrc::Cart,
                base: base + offset * 1024,
                writable,
            };
        }
    }

    /// `setchr1(0, A, V)`.
    pub(crate) fn set_chr1(&mut self, at: u16, bank: i32) {
        self.set_chr(at, bank, 1024);
    }

    /// `setchr2(0, A, V)`.
    pub(crate) fn set_chr2(&mut self, at: u16, bank: i32) {
        self.set_chr(at, bank, 2048);
    }

    /// `setchr4(0, A, V)`.
    pub(crate) fn set_chr4(&mut self, at: u16, bank: i32) {
        self.set_chr(at, bank, 4096);
    }

    /// `setchr8(0, V)`.
    pub(crate) fn set_chr8(&mut self, bank: i32) {
        self.set_chr(0, bank, 8192);
    }

    /// Sets two-screen / single-screen mirroring mode `t`.
    pub(crate) fn set_mirror_code(&mut self, code: u8) {
        self.mirror_code = code & 3;
        self.mirror = mirror_from_code(self.mirror_code);
    }

    /// Sets independent nametable page indices `(a, b, c, d)`.
    pub(crate) fn set_mirror_pages(&mut self, pages: [u8; 4]) {
        self.nt_page = pages.map(|page| page & 1);
        self.mirror = match self.nt_page {
            [0, 0, 1, 1] => Mirroring::Horizontal,
            [0, 1, 0, 1] => Mirroring::Vertical,
            [0, 0, 0, 0] => Mirroring::SingleLow,
            [1, 1, 1, 1] => Mirroring::SingleHigh,
            _ => Mirroring::FourScreen,
        };
    }

    /// Applies the board's mirroring to `cart`.
    pub(crate) fn apply_mirror(&self, cart: &mut CartData) {
        cart.mirroring = self.mirror;
    }

    /// Reads one byte through the PRG page table.
    pub(crate) fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let page = self.prg[usize::from(addr >> 10) & 0x3F];
        let offset = usize::from(addr & 0x3FF);
        match page.src {
            PrgSrc::Rom => cart.prg.get(page.base + offset).copied().unwrap_or(0xFF),
            PrgSrc::Wram => {
                if cart.wram.is_empty() {
                    0
                } else {
                    let mask = self.wram_size.saturating_sub(1);
                    cart.wram
                        .get((page.base + offset) & mask)
                        .copied()
                        .unwrap_or(0)
                }
            }
            PrgSrc::Zero => 0,
        }
    }

    /// Writes one byte through the PRG page table (only writes to `PrgSrc::Wram` pages).
    pub(crate) fn write_prg_wram(&self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.prg[usize::from(addr >> 10) & 0x3F];
        if page.src == PrgSrc::Wram && !cart.wram.is_empty() {
            let offset = usize::from(addr & 0x3FF);
            let mask = self.wram_size.saturating_sub(1);
            let index = (page.base + offset) & mask;
            if let Some(cell) = cart.wram.get_mut(index) {
                *cell = value;
            }
        }
    }

    /// Reads one byte through the CHR page table.
    pub(crate) fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let page = self.chr[usize::from((addr >> 10) & 7)];
        match page.src {
            ChrSrc::Cart => {
                let index = page.base + usize::from(addr & 0x3FF);
                if self.chr_chip_ram {
                    cart.chr.get(index % cart.chr.len().max(1)).copied().unwrap_or(0)
                } else {
                    cart.chr.get(index).copied().unwrap_or(0xFF)
                }
            }
            ChrSrc::Zero => 0,
        }
    }

    /// Writes one byte through the CHR page table when the target page is writable.
    pub(crate) fn write_chr(&self, cart: &mut CartData, addr: u16, value: u8) {
        // A board may assert /WE in a RAM mode even with a ROM image
        // installed. A pattern ROM has no write input.
        if !cart.chr_is_ram || !self.chr_writable {
            return;
        }
        let page = self.chr[usize::from((addr >> 10) & 7)];
        if page.src == ChrSrc::Cart && page.writable && !cart.chr.is_empty() {
            let index = (page.base + usize::from(addr & 0x3FF)) % cart.chr.len();
            cart.chr[index] = value;
        }
    }

    /// Nametable read through `nt_page`/`nt_ram`.
    pub(crate) fn read_nt(&self, addr: u16) -> u8 {
        let quad = usize::from((addr >> 10) & 3);
        let page = usize::from(self.nt_page[quad] & 1);
        self.nt_ram[(page << 10) | usize::from(addr & 0x3FF)]
    }

    /// Nametable write through `nt_page`/`nt_ram`.
    pub(crate) fn write_nt(&mut self, addr: u16, value: u8) {
        let quad = usize::from((addr >> 10) & 3);
        let page = usize::from(self.nt_page[quad] & 1);
        self.nt_ram[(page << 10) | usize::from(addr & 0x3FF)] = value;
    }

    /// Serializes page-table state (pages, writability, mirroring, and optional nametable RAM).
    pub(crate) fn save(&self, w: &mut StateWriter, include_nt: bool) {
        w.write_bool(self.chr_writable);
        w.write_u8(self.mirror_code);
        for page in self.prg {
            let tag = match page.src {
                PrgSrc::Rom => 0u8,
                PrgSrc::Wram => 1,
                PrgSrc::Zero => 2,
            };
            w.write_u8(tag);
            w.write_u32(page.base as u32);
        }
        for page in self.chr {
            let tag = match page.src {
                ChrSrc::Cart => 0u8,
                ChrSrc::Zero => 1,
            };
            w.write_u8(tag);
            w.write_u32(page.base as u32);
            w.write_bool(page.writable);
        }
        if include_nt {
            w.write_bytes(&self.nt_page);
            w.write_bytes(&self.nt_ram);
        }
    }

    /// Restores state written by [`PageTable::save`].
    pub(crate) fn load(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        include_nt: bool,
    ) -> EmuResult<()> {
        self.chr_writable = r.read_bool()?;
        self.mirror_code = r.read_u8()?;
        self.mirror = mirror_from_code(self.mirror_code);
        for page in &mut self.prg {
            let tag = r.read_u8()?;
            let base = r.read_u32()? as usize;
            page.src = match tag {
                0 => PrgSrc::Rom,
                1 => PrgSrc::Wram,
                _ => PrgSrc::Zero,
            };
            page.base = base;
        }
        for page in &mut self.chr {
            let tag = r.read_u8()?;
            let base = r.read_u32()? as usize;
            let writable = r.read_bool()?;
            page.src = if tag == 0 { ChrSrc::Cart } else { ChrSrc::Zero };
            page.base = base;
            page.writable = writable;
        }
        if include_nt {
            r.read_into(&mut self.nt_page)?;
            r.read_into(&mut self.nt_ram)?;
            let pages = self.nt_page;
            self.set_mirror_pages(pages);
        }
        self.apply_mirror(cart);
        Ok(())
    }
}
