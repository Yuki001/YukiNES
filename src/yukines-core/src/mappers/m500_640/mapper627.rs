//! Mapper 627 — 821134 discrete latch multicart with header-sized WRAM.
//!
//! A6 selects
//! 32 KiB PRG (`A>>3`), A7 drives the mirroring and the address also builds the
//! CHR bank. The `$6000-$7FFF` window is PRG RAM whose size comes from the
//! NES 2.0 header (`prg_ram_size + prg_ram_save_size`, 4x mirroring the 2 KiB of
//! an iNES image).

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 627 (821134).
pub struct Mapper627 {
    /// `Latch_address`.
    addr: u16,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
    /// 8 KiB CHR bank.
    chr8: i32,
    /// Header-sized `$6000-$7FFF` WRAM (0 = no chip).
    wram_size: usize,
}

impl Mapper627 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper627 {
        let wram_size = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            2048
        };
        let mut board = Mapper627 {
            addr: 0,
            prg: PrgMap::EMPTY,
            chr8: 0,
            wram_size,
        };
        board.sync(cart);
        board
    }

    /// Applies the latched address.
    fn sync(&mut self, cart: &mut CartData) {
        let addr = self.addr;
        if addr & 0x40 != 0 {
            self.prg.set32(cart, i32::from(addr >> 3));
        } else {
            let bank = i32::from(addr >> 2);
            self.prg.set16(cart, 0x8000, bank);
            self.prg.set16(cart, 0xC000, bank);
        }
        self.chr8 = i32::from(addr >> 1 & 0x1C) | i32::from(addr & 0x03);
        cart.mirroring = horizontal_when(addr & 0x80 != 0);
    }
}

impl Mapper for Mapper627 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.addr = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.addr = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.addr = addr;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if self.wram_size == 0 {
            return self.prg.read(cart, addr).unwrap_or(0);
        }
        let index = usize::from(addr & 0x1FFF) % self.wram_size;
        cart.wram.get(index).copied().unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.wram_size == 0 {
            return;
        }
        let index = usize::from(addr & 0x1FFF) % self.wram_size;
        if let Some(slot) = cart.wram.get_mut(index) {
            *slot = value;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, self.chr8, addr & 0x1FFF)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, self.chr8, true, addr & 0x1FFF, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.addr);
        self.prg.save(w);
        w.write_i32(self.chr8);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.addr = r.read_u16()?;
        self.prg.load(r)?;
        self.chr8 = r.read_i32()?;
        self.sync(cart);
        Ok(())
    }
}
