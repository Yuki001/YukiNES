//! Sachen S8259A/B/C/D — mappers 135/141 (A), 138 (B), 139 (C) and 137 (D).
//!
//!
//! The `setmirrorw(0,1,1,1)` mode is not representable by the standard
//! [`Mirroring`] enum, so the family manages its own 2 KiB nametable RAM
//! through [`Mapper::handles_nametables`].

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn nt_mirroring(page: [i32; 4], cart: &mut CartData) {
    cart.mirroring = if page == [0, 0, 1, 1] {
        Mirroring::Horizontal
    } else if page == [0, 1, 0, 1] {
        Mirroring::Vertical
    } else if page == [0, 0, 0, 0] {
        Mirroring::SingleLow
    } else {
        Mirroring::SingleHigh
    };
}

/// Which S8259 wiring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum S8259Kind {
    /// TC-021A, with the full mirrored index/data port decode.
    Tc021A,
    /// Mapper 141 (type 0).
    A,
    /// Mapper 138 (type 1).
    B,
    /// Mapper 139 (type 2).
    C,
    /// Mapper 137 (type 3).
    D,
}

/// Mappers 135/137/138/139/141.
pub struct MapperS8259 {
    kind: S8259Kind,
    cmd: u8,
    latch: [u8; 8],
    nt_ram: Vec<u8>,
    nt_page: [i32; 4],
    prg_bank32: i32,
    chr2: [i32; 4],
    chr1: [i32; 4],
}

impl MapperS8259 {
    /// Creates the board.
    pub fn new(kind: S8259Kind, cart: &mut CartData) -> MapperS8259 {
        let mut board = MapperS8259 {
            kind,
            cmd: 0,
            latch: [0; 8],
            nt_ram: vec![0u8; 2048],
            nt_page: [0; 4],
            prg_bank32: 0,
            chr2: [0; 4],
            chr1: [0; 4],
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let mask = if self.kind == S8259Kind::Tc021A {
            0xFF
        } else {
            7
        };
        self.prg_bank32 = i32::from(self.latch[5] & mask);

        // iNES always has no UNIF CHR RAM quirk: UNIFchrrama == 0
        let type_index = match self.kind {
            S8259Kind::Tc021A | S8259Kind::A => 0,
            S8259Kind::B => 1,
            S8259Kind::C => 2,
            S8259Kind::D => 3,
        };
        for x in 0..4 {
            let index = if self.latch[7] & 1 != 0 { 0 } else { x };
            let mut bank =
                i32::from(self.latch[index] & 7) | (i32::from(self.latch[4] & mask) << 3);
            match type_index {
                0 => {
                    bank = (bank << 1) | (x as i32 & 1);
                    self.chr2[x] = bank;
                }
                1 => self.chr2[x] = bank,
                2 => {
                    bank = (bank << 2) | (x as i32 & 3);
                    self.chr2[x] = bank;
                }
                _ => {
                    bank = i32::from(self.latch[x] & 7);
                    match x & 3 {
                        1 => bank |= i32::from(self.latch[4] & 1) << 4,
                        2 => bank |= i32::from(self.latch[4] & 2) << 3,
                        3 => {
                            bank |= (i32::from(self.latch[4] & 4) << 2)
                                | (i32::from(self.latch[6] & 1) << 3)
                        }
                        _ => {}
                    }
                    self.chr1[x] = bank;
                }
            }
        }

        let page = if (self.latch[7] & 1) != 0 {
            // MI_V
            [0, 1, 0, 1]
        } else {
            match (self.latch[7] >> 1) & 3 {
                0 => {
                    if self.kind == S8259Kind::D {
                        [0, 0, 1, 1] // H for 137
                    } else {
                        [0, 1, 0, 1] // V otherwise
                    }
                }
                1 => {
                    if self.kind == S8259Kind::D {
                        [0, 1, 0, 1] // V for 137
                    } else {
                        [0, 0, 1, 1] // H otherwise
                    }
                }
                2 => [0, 1, 1, 1], // setmirrorw(0, 1, 1, 1)
                _ if self.kind == S8259Kind::Tc021A => [1; 4],
                _ => [0, 0, 0, 0], // MI_0
            }
        };
        self.nt_page = page;
        nt_mirroring(page, cart);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.kind == S8259Kind::Tc021A && addr & 0x4100 != 0x4100 {
            return;
        }
        let a = addr & 0x4101;
        if a == 0x4100 {
            self.cmd = value & 7;
        } else {
            self.latch[usize::from(self.cmd & 7)] = value;
            self.sync(cart);
        }
    }

    fn nt_index(&self, addr: u16) -> usize {
        (self.nt_page[usize::from((addr >> 10) & 3)] as usize) << 10 | usize::from(addr & 0x3FF)
    }
}

impl Mapper for MapperS8259 {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.kind, cart);
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    // no WRAM on these boards
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 32768);
        cart.prg
            .get((self.prg_bank32.rem_euclid(banks) * 32768) as usize | usize::from(addr & 0x7FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 32768);
        cart.prg
            .get((self.prg_bank32.rem_euclid(banks) * 32768) as usize | usize::from(addr & 0x7FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.kind == S8259Kind::Tc021A {
            self.write_reg(cart, addr, value);
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_reg(cart, addr, value);
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_reg(cart, addr, value);
    }

    fn peek_cpu_exp(&self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.kind == S8259Kind::Tc021A {
            ctx.open_bus
        } else {
            0xFF
        }
    }

    fn peek_cpu_wram(&self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.kind == S8259Kind::Tc021A {
            ctx.open_bus
        } else {
            0xFF
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        if self.kind == S8259Kind::Tc021A && cart.chr_is_ram {
            return cart.chr.get(usize::from(addr)).copied().unwrap_or(0);
        }
        if self.kind == S8259Kind::D {
            if addr < 0x1000 {
                let banks = i32::max(1, cart.chr.len() as i32 / 1024);
                let b1 = self.chr1[usize::from(addr >> 10)].rem_euclid(banks);
                return cart
                    .chr
                    .get((b1 * 1024) as usize | usize::from(addr & 0x3FF))
                    .copied()
                    .unwrap_or(0);
            }
            // setchr4(0x1000, ~0): last 4 KiB bank
            let b4 = i32::max(1, cart.chr.len() as i32 / 4096) - 1;
            return cart
                .chr
                .get((b4 * 4096) as usize | usize::from(addr & 0xFFF))
                .copied()
                .unwrap_or(0);
        }
        let banks = i32::max(1, cart.chr.len() as i32 / 2048);
        let b2 = self.chr2[usize::from(addr >> 11)].rem_euclid(banks);
        cart.chr
            .get((b2 * 2048) as usize | usize::from(addr & 0x7FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let index = usize::from(addr & 0x1FFF);
        if cart.chr_is_ram && index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_ram[self.nt_index(addr)]
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_ram[self.nt_index(addr)]
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        let index = self.nt_index(addr);
        self.nt_ram[index] = value;
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.cmd);
        w.write_bytes(&self.latch);
        w.write_bytes(&self.nt_ram);
        for p in self.nt_page {
            w.write_i32(p);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.cmd = r.read_u8()?;
        r.read_into(&mut self.latch)?;
        r.read_into(&mut self.nt_ram)?;
        for p in &mut self.nt_page {
            *p = r.read_i32()?;
        }
        // latch[] has 8 entries; clamp savestate value
        self.cmd &= 7;
        self.sync(cart);
        Ok(())
    }
}
