//! Mapper 418 — the N118 index/register ASIC.
//!
//! A single index register at `$8000-$9FFF` (even addresses) points into an
//! eight-byte register file (odd addresses): registers 0-5 are CHR banks,
//! 6-7 are the two switchable PRG banks, and register 7's CHR value doubles as
//! the mirroring selector — with the N118 pull-up, bit 0 selects horizontal
//! (set) or vertical (clear) mirroring.
//!
//! There is no PRG RAM: `$6000-$7FFF` reads return the page table's power-on
//! zero page, i.e. 0.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 418 — N118 index/register ASIC.
pub struct Mapper418 {
    index: u8,
    reg: [u8; 8],
    prg8: [u32; 4],
    chr8: u32,
    mirroring: Mirroring,
}

impl Mapper418 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper418 {
        let mut board = Mapper418 {
            index: 0,
            reg: [0; 8],
            prg8: [0; 4],
            chr8: 0,
            mirroring: cart.mirroring,
        };
        board.sync(cart);
        board
    }

    fn get_prg_bank(&self, bank: u8) -> i32 {
        if bank & 2 != 0 {
            i32::from(0xFE | (bank & 1))
        } else {
            i32::from(self.reg[usize::from(6 | (bank & 1))])
        }
    }

    fn get_chr_bank(&self, bank: u8) -> i32 {
        if bank & 4 != 0 {
            i32::from(self.reg[usize::from(bank - 2)])
        } else {
            i32::from((self.reg[usize::from(bank >> 1)] & !1) | (bank & 1))
        }
    }

    fn sync(&mut self, cart: &mut CartData) {
        let banks = i32::max(1, cart.prg_bank_count(8192) as i32);
        for slot in 0..4u8 {
            self.prg8[usize::from(slot)] =
                (self.get_prg_bank(slot) & 0x0F).rem_euclid(banks) as u32;
        }
        self.chr8 = self
            .get_chr_bank(7)
            .rem_euclid(i32::max(1, cart.chr_bank_count(8192) as i32)) as u32;
        let selector = self.get_chr_bank(7);
        self.mirroring = if selector & 0x01 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
        cart.mirroring = self.mirroring;
    }

    fn prg_read(&self, cart: &CartData, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        let page = self.prg8[usize::from((addr >> 13) - 4)] as usize;
        cart.prg
            .get(page * 8192 + usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }
}

impl Mapper for Mapper418 {
    fn wram_enabled(&self) -> bool {
        // The N118 has no WRAM window; reads fall through to the zero page.
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = [0, 2, 4, 5, 6, 7, 0, 1];
        self.index = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        // `info->Reset = N118_cbSync`: registers are retained.
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg_read(cart, addr)
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // `CartBR` over the untouched page table: the shared zero page.
        0
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !(0x8000..=0x9FFF).contains(&addr) {
            return;
        }
        if addr & 1 != 0 {
            let index = usize::from(self.index & 7);
            self.reg[index] = value;
            self.sync(cart);
        } else {
            self.index = value;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if cart.chr.is_empty() {
            return 0;
        }
        let addr = addr & 0x1FFF;
        let page = self.chr8 as usize * 8 + usize::from(addr >> 10);
        cart.chr
            .get(page * 1024 + usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram || cart.chr.is_empty() {
            return;
        }
        let addr = addr & 0x1FFF;
        let index = self.chr8 as usize * 8192 + usize::from(addr);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.index);
        w.write_bytes(&self.reg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.index = r.read_u8()?;
        r.read_into(&mut self.reg)?;
        self.sync(cart);
        Ok(())
    }
}
