//! Data-latch discrete-logic mappers — iNES 13/29/38/70/78/86/87/89/93/97/
//! 101/107/113/140/144/152/180/184/203/240/241.
//!
//! Cartridge mapper family implementation.
//! Copyright (C) 2002 Xodnizel). All of these are "one latch" boards: a single
//! byte register written in a certain address range drives PRG/CHR banking and
//! (sometimes) mirroring.
//!
//! Data-latch cartridge boards sharing common latch state and bus-conflict logic.
//! Rust composes instead: [`DataLatchCore`] holds the hardware `Latch_Init`
//! parameters and bank state, and [`MapperDataLatch`] selects the per-board
//! `sync`/write-window behaviour with [`LatchKind`].

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Which datalatch board this instance emulates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LatchKind {
    /// CPROM: 16 KiB CHR RAM, upper 4 KiB bank from the latch.
    M13,
    /// Glider homebrew.
    M29,
    M38,
    M39,
    M70,
    M78,
    M86,
    M87,
    M89,
    M93,
    M97,
    M101,
    M107,
    M113,
    M140,
    M144,
    M152,
    M179,
    M180,
    M184,
    M203,
    M240,
    M241,
}

impl LatchKind {
    /// `Latch_Init(info, sync, init, adr0, adr1, wram, busc)`.
    fn params(self) -> (u8, u16, u16, bool) {
        match self {
            LatchKind::M13 | LatchKind::M39 => (0, 0x8000, 0xFFFF, false),
            LatchKind::M29 => (0, 0x6000, 0xFFFF, false),
            LatchKind::M38 => (0, 0x7000, 0x7FFF, false),
            LatchKind::M70 => (0, 0x8000, 0xFFFF, true),
            LatchKind::M78 => (0, 0x8000, 0xFFFF, false),
            LatchKind::M86 => (0xFF, 0x6000, 0x6FFF, false),
            LatchKind::M87 => (0xFF, 0x6000, 0xFFFF, false),
            LatchKind::M89 => (0, 0x8000, 0xFFFF, false),
            LatchKind::M93 => (0, 0x8000, 0xFFFF, true),
            LatchKind::M97 => (0xFF, 0x8000, 0xFFFF, false),
            LatchKind::M101 => (0xFF, 0x6000, 0x7FFF, false),
            LatchKind::M107 => (0xFF, 0x8000, 0xFFFF, false),
            LatchKind::M113 => (0, 0x4100, 0x5FFF, false),
            LatchKind::M140 => (0, 0x6000, 0x7FFF, false),
            LatchKind::M144 => (0, 0x8001, 0xFFFF, false),
            LatchKind::M152 => (0, 0x8000, 0xFFFF, false),
            LatchKind::M179 => (0, 0x5000, 0x5FFF, false),
            LatchKind::M180 => (0, 0x8000, 0xFFFF, false),
            LatchKind::M184 => (0, 0x6000, 0x7FFF, false),
            LatchKind::M203 => (0, 0x8000, 0xFFFF, false),
            LatchKind::M240 => (0, 0x4020, 0x5FFF, false),
            LatchKind::M241 => (0, 0x8000, 0xFFFF, false),
        }
    }

    fn has_chr4(self) -> bool {
        matches!(self, LatchKind::M13 | LatchKind::M184)
    }

    /// True for boards whose `sync()` drives nametable mirroring
    /// assign `Cart.Mirroring` directly). The rest keep the header mirroring.
    fn owns_mirroring(self) -> bool {
        matches!(
            self,
            LatchKind::M78 | LatchKind::M89 | LatchKind::M97 | LatchKind::M113
                | LatchKind::M152 | LatchKind::M179
        )
    }

    /// The work RAM window is independent of the latch.
    fn wram_flag(self) -> bool {
        matches!(self, LatchKind::M39 | LatchKind::M179 | LatchKind::M240 | LatchKind::M241)
    }
}

/// Shared latch state and bank helpers.
#[derive(Clone, Debug)]
pub struct DataLatchCore {
    pub latche: u8,
    pub latche_init: u8,
    pub adr0: u16,
    pub adr1: u16,
    pub bus_conflict: bool,
    pub prg16_lo: i32,
    pub prg16_hi: i32,
    pub prg32: i32,
    pub chr8: i32,
    pub chr4_lo: i32,
    pub chr4_hi: i32,
    pub mirroring: Mirroring,
}

impl DataLatchCore {
    fn new(kind: LatchKind, mirroring: Mirroring) -> DataLatchCore {
        let (init, adr0, adr1, busc) = kind.params();
        DataLatchCore {
            latche: init,
            latche_init: init,
            adr0,
            adr1,
            bus_conflict: busc,
            prg16_lo: 0,
            prg16_hi: 0,
            prg32: -1,
            chr8: 0,
            chr4_lo: 0,
            chr4_hi: 0,
            // Boards that do not drive mirroring keep the header value so the
            // save state stays byte-compatible with the reference (it stores
            // `Cart.Mirroring`).
            mirroring,
        }
    }

    fn set_prg16(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = bank.rem_euclid(banks);
        if addr == 0x8000 {
            self.prg16_lo = bank;
        } else {
            self.prg16_hi = bank;
        }
    }

    fn set_prg32(&mut self, cart: &CartData, _addr: u16, bank: i32) {
        let banks = i32::max(1, cart.prg.len() as i32 / 32768);
        self.prg32 = bank.rem_euclid(banks);
    }

    fn set_chr8(&mut self, cart: &CartData, bank: i32) {
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        self.chr8 = bank.rem_euclid(banks);
    }

    fn set_chr4(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let banks = i32::max(1, cart.chr.len() as i32 / 4096);
        let bank = bank.rem_euclid(banks);
        if addr == 0 {
            self.chr4_lo = bank;
        } else {
            self.chr4_hi = bank;
        }
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let offset = if self.prg32 >= 0 {
            (self.prg32 * 32768) as usize | usize::from(addr & 0x7FFF)
        } else if addr < 0xC000 {
            (self.prg16_lo * 16384) as usize | usize::from(addr & 0x3FFF)
        } else {
            (self.prg16_hi * 16384) as usize | usize::from(addr & 0x3FFF)
        };
        if cart.prg.is_empty() {
            return 0;
        }
        // Mirrors the reference: a 32 KiB-latched board on a 16 KiB dump wraps
        // inside the actual PRG size (identity for well-formed sizes).
        cart.prg[offset % cart.prg.len()]
    }

    fn read_chr(&self, cart: &CartData, addr: u16, has_chr4: bool) -> u8 {
        let addr = addr & 0x1FFF;
        let offset = if self.chr4_lo > 0 || self.chr4_hi > 0 || has_chr4 {
            if addr < 0x1000 {
                (self.chr4_lo * 4096) as usize | usize::from(addr & 0x0FFF)
            } else {
                (self.chr4_hi * 4096) as usize | usize::from(addr & 0x0FFF)
            }
        } else {
            (self.chr8 * 8192) as usize | usize::from(addr)
        };
        cart.chr.get(offset).copied().unwrap_or(0)
    }

    fn write_chr(&self, cart: &mut CartData, addr: u16, value: u8, has_chr4: bool) {
        if !cart.chr_is_ram {
            return;
        }
        let addr = addr & 0x1FFF;
        let offset = if self.chr4_lo > 0 || self.chr4_hi > 0 || has_chr4 {
            let bank = if addr < 0x1000 {
                self.chr4_lo
            } else {
                self.chr4_hi
            };
            (bank * 4096) as usize | usize::from(addr & 0x0FFF)
        } else {
            (self.chr8 * 8192) as usize | usize::from(addr)
        };
        if offset < cart.chr.len() {
            cart.chr[offset] = value;
        }
    }
}

/// A datalatch board (mapper 13/29/38/70/78/86/87/89/93/97/101/107/113/140/
/// 144/152/180/184/203/240/241).
pub struct MapperDataLatch {
    core: DataLatchCore,
    kind: LatchKind,
    submapper: u8,
}

impl MapperDataLatch {
    /// Creates the board for one of the datalatch iNES ids.
    pub fn new(kind: LatchKind, cart: &mut CartData) -> MapperDataLatch {
        if kind == LatchKind::M13 {
            // CPROM has four volatile 4 KiB pages even if the header
            // describes a dummy CHR ROM or a single 8 KiB RAM chip.
            if !cart.chr_is_ram {
                cart.chr.fill(0);
            }
            cart.chr.resize(cart.chr.len().max(16384), 0);
            cart.chr_is_ram = true;
            cart.chr_ram_size = cart.chr.len();
            cart.chr_rom_size = 0;
        }
        let mut board = MapperDataLatch {
            core: DataLatchCore::new(kind, cart.mirroring),
            kind,
            submapper: cart.submapper,
        };
        board.sync(cart);
        board
    }

    /// Applies the current latch value to PRG/CHR/mirroring.
    fn sync(&mut self, cart: &mut CartData) {
        let latche = self.core.latche;
        let core = &mut self.core;
        match self.kind {
            LatchKind::M13 => {
                core.set_chr4(cart, 0x0000, 0);
                core.set_chr4(cart, 0x1000, i32::from(latche & 3));
                core.set_prg32(cart, 0x8000, 0);
            }
            LatchKind::M29 => {
                core.set_prg16(cart, 0x8000, i32::from((latche >> 2) & 7));
                core.set_prg16(cart, 0xC000, -1);
                core.set_chr8(cart, i32::from(latche & 3));
            }
            LatchKind::M38 => {
                core.set_prg32(cart, 0x8000, i32::from(latche & 3));
                core.set_chr8(cart, i32::from(latche >> 2));
            }
            LatchKind::M39 => core.set_prg32(cart, 0x8000, i32::from(latche)),
            LatchKind::M179 => core.set_prg32(cart, 0x8000, i32::from(latche >> 1)),
            LatchKind::M70 => {
                core.set_prg16(cart, 0x8000, i32::from(latche >> 4));
                core.set_prg16(cart, 0xC000, -1);
                core.set_chr8(cart, i32::from(latche & 0xF));
            }
            LatchKind::M78 => {
                core.set_prg16(cart, 0x8000, i32::from(latche & 7));
                core.set_prg16(cart, 0xC000, -1);
                core.set_chr8(cart, i32::from(latche >> 4));
                core.mirroring = if self.submapper == 3 {
                    if (latche & 8) != 0 {
                        Mirroring::Vertical
                    } else {
                        Mirroring::Horizontal
                    }
                } else if (latche & 8) != 0 {
                    Mirroring::SingleHigh
                } else {
                    Mirroring::SingleLow
                };
            }
            LatchKind::M86 => {
                core.set_prg32(cart, 0x8000, i32::from((latche >> 4) & 3));
                core.set_chr8(
                    cart,
                    i32::from((latche & 3) | ((latche >> 4) & 4)),
                );
            }
            LatchKind::M87 => {
                core.set_prg32(cart, 0x8000, 0);
                core.set_chr8(cart, i32::from(((latche >> 1) & 1) | ((latche << 1) & 2)));
            }
            LatchKind::M89 => {
                core.set_prg16(cart, 0x8000, i32::from((latche >> 4) & 7));
                core.set_prg16(cart, 0xC000, -1);
                core.set_chr8(cart, i32::from((latche & 7) | ((latche >> 4) & 8)));
                core.mirroring = if (latche & 8) != 0 {
                    Mirroring::SingleHigh
                } else {
                    Mirroring::SingleLow
                };
            }
            LatchKind::M93 => {
                core.set_prg16(cart, 0x8000, i32::from((latche >> 4) & 7));
                core.set_prg16(cart, 0xC000, -1);
                core.set_chr8(cart, 0);
            }
            LatchKind::M97 => {
                core.set_prg16(cart, 0x8000, -1);
                core.set_prg16(cart, 0xC000, i32::from(latche & 15));
                match latche >> 6 {
                    1 => core.mirroring = Mirroring::Horizontal,
                    2 => core.mirroring = Mirroring::Vertical,
                    _ => {}
                }
                core.set_chr8(cart, i32::from(((latche >> 1) & 1) | ((latche << 1) & 2)));
            }
            LatchKind::M101 => {
                core.set_prg32(cart, 0x8000, 0);
                core.set_chr8(cart, i32::from(latche));
            }
            LatchKind::M107 => {
                core.set_prg32(cart, 0x8000, i32::from((latche >> 1) & 3));
                core.set_chr8(cart, i32::from(latche & 7));
            }
            LatchKind::M113 => {
                core.set_prg32(cart, 0x8000, i32::from((latche >> 3) & 7));
                core.set_chr8(cart, i32::from(((latche >> 3) & 8) | (latche & 7)));
                core.mirroring = if latche & 0x80 != 0 {
                    Mirroring::Vertical
                } else {
                    Mirroring::Horizontal
                };
            }
            LatchKind::M140 => {
                core.set_prg32(cart, 0x8000, i32::from(latche >> 4));
                core.set_chr8(cart, i32::from(latche & 0xF));
            }
            LatchKind::M144 => {
                core.set_prg32(cart, 0x8000, i32::from(latche & 0xF));
                core.set_chr8(cart, i32::from(latche >> 4));
            }
            LatchKind::M152 => {
                core.set_prg16(cart, 0x8000, i32::from((latche >> 4) & 7));
                core.set_prg16(cart, 0xC000, -1);
                core.set_chr8(cart, i32::from(latche & 0xF));
                core.mirroring = if (latche & 0x80) != 0 {
                    Mirroring::SingleHigh
                } else {
                    Mirroring::SingleLow
                };
            }
            LatchKind::M180 => {
                core.set_prg16(cart, 0x8000, 0);
                core.set_prg16(cart, 0xC000, i32::from(latche));
                core.set_chr8(cart, 0);
            }
            LatchKind::M184 => {
                core.set_chr4(cart, 0x0000, i32::from(latche));
                core.set_chr4(cart, 0x1000, i32::from(latche >> 4));
                core.set_prg32(cart, 0x8000, 0);
            }
            LatchKind::M203 => {
                core.set_prg16(cart, 0x8000, i32::from((latche >> 2) & 3));
                core.set_prg16(cart, 0xC000, i32::from((latche >> 2) & 3));
                core.set_chr8(cart, i32::from(latche & 3));
            }
            LatchKind::M240 => {
                core.set_prg32(cart, 0x8000, i32::from(latche >> 4));
                core.set_chr8(cart, i32::from(latche & 0xF));
            }
            LatchKind::M241 => {
                let bank = if (latche & 0x80) != 0 {
                    i32::from(latche | 8)
                } else {
                    i32::from(latche)
                };
                core.set_prg32(cart, 0x8000, bank);
                core.set_chr8(cart, 0);
            }
        }
        if self.kind.owns_mirroring() {
            cart.mirroring = self.core.mirroring;
        }
    }

    /// Latch write; ANDs with ROM on bus conflicts.
    fn latch_write(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let value = if self.core.bus_conflict {
            value & self.core.read_prg(cart, addr)
        } else {
            value
        };
        self.core.latche = value;
        self.sync(cart);
    }

    /// True when the address hits this board's latch window.
    fn in_window(&self, addr: u16) -> bool {
        addr >= self.core.adr0 && addr <= self.core.adr1
    }
}

impl Mapper for MapperDataLatch {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn wram_enabled(&self) -> bool {
        self.kind.wram_flag()
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.mirroring = cart.mirroring;
        self.core.latche = self.core.latche_init;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        if self.kind != LatchKind::M179 {
            self.power_on(cart);
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let hit = match self.kind {
            LatchKind::M13 | LatchKind::M39 => addr >= 0x8000,
            LatchKind::M179 if addr >= 0x8000 => {
                self.core.mirroring = if value & 1 != 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
                cart.mirroring = self.core.mirroring;
                return;
            }
            LatchKind::M29 => addr >= 0x6000,
            LatchKind::M70 | LatchKind::M78 | LatchKind::M89 | LatchKind::M93
            | LatchKind::M97 | LatchKind::M107 | LatchKind::M152 | LatchKind::M180
            | LatchKind::M203 | LatchKind::M241 => addr >= 0x8000,
            LatchKind::M144 => self.in_window(addr),
            LatchKind::M87 => addr >= 0x8000,
            _ => false,
        };
        if hit {
            self.latch_write(cart, addr, value);
        }
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        match self.kind {
            LatchKind::M29 => 0,
            _ => self.core.read_prg(cart, addr),
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let hit = match self.kind {
            LatchKind::M29 | LatchKind::M87 => addr >= 0x6000,
            LatchKind::M38 | LatchKind::M86 | LatchKind::M101 | LatchKind::M140
            | LatchKind::M184 => self.in_window(addr),
            _ => false,
        };
        if hit {
            self.latch_write(cart, addr, value);
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let hit = match self.kind {
            LatchKind::M113 => self.in_window(addr) && addr & 0x0100 != 0,
            LatchKind::M179 | LatchKind::M240 => self.in_window(addr),
            _ => false,
        };
        if hit {
            self.latch_write(cart, addr, value);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if self.kind == LatchKind::M93 && cart.chr_is_ram && self.core.latche & 1 == 0 {
            // With CHR RAM deselected, the multiplexed bus retains A0-A7.
            return addr as u8;
        }
        if self.kind == LatchKind::M13 {
            // CPROM: writes route through the 4 KiB banks (fixed bank 0 low,
            // Latche & 3 high).
            let addr = addr & 0x1FFF;
            let bank = if addr < 0x1000 {
                0
            } else {
                i32::from(self.core.latche & 3)
            };
            let offset = (bank * 4096) as usize | usize::from(addr & 0xFFF);
            return cart.chr.get(offset).copied().unwrap_or(0);
        }
        self.core.read_chr(cart, addr, self.kind.has_chr4())
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if self.kind == LatchKind::M93 && self.core.latche & 1 == 0 {
            return;
        }
        if self.kind == LatchKind::M13 {
            let addr = addr & 0x1FFF;
            let bank = if addr < 0x1000 {
                0
            } else {
                i32::from(self.core.latche & 3)
            };
            let offset = (bank * 4096) as usize | usize::from(addr & 0xFFF);
            if offset < cart.chr.len() {
                cart.chr[offset] = value;
            }
            return;
        }
        self.core
            .write_chr(cart, addr, value, self.kind.has_chr4());
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.core.latche);
        w.write_i32(self.core.prg16_lo);
        w.write_i32(self.core.prg16_hi);
        w.write_i32(self.core.prg32);
        w.write_i32(self.core.chr8);
        w.write_i32(self.core.chr4_lo);
        w.write_i32(self.core.chr4_hi);
        w.write_u8(mirroring_code(self.core.mirroring));
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.latche = r.read_u8()?;
        self.core.prg16_lo = r.read_i32()?;
        self.core.prg16_hi = r.read_i32()?;
        self.core.prg32 = r.read_i32()?;
        self.core.chr8 = r.read_i32()?;
        self.core.chr4_lo = r.read_i32()?;
        self.core.chr4_hi = r.read_i32()?;
        self.core.mirroring = mirroring_from_code(r.read_u8()?);
        self.sync(cart);
        Ok(())
    }
}

fn mirroring_code(m: Mirroring) -> u8 {
    match m {
        Mirroring::Horizontal => 0,
        Mirroring::Vertical => 1,
        Mirroring::SingleLow => 2,
        Mirroring::SingleHigh => 3,
        Mirroring::FourScreen => 4,
    }
}

fn mirroring_from_code(code: u8) -> Mirroring {
    match code {
        1 => Mirroring::Vertical,
        2 => Mirroring::SingleLow,
        3 => Mirroring::SingleHigh,
        4 => Mirroring::FourScreen,
        _ => Mirroring::Horizontal,
    }
}
