//! NES 2.0 mapper 621: unmarked Predator bootleg with parallel MMC1 writes.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper621 {
    core: Nes2Mmc1Core,
}

impl Mapper621 {
    pub fn new(cart: &mut CartData) -> Mapper621 {
        let mut board = Mapper621 {
            core: Nes2Mmc1Core::new(true, true),
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.chr_writable = true;
        self.core.sync_mirror(cart);
        self.core.sync_prg(cart, 0x0F, 0);
        self.core.sync_chr(cart, 0x1F, 0);
    }

    fn write_mmc1(&mut self, cart: &mut CartData, cycle: i64, addr: u16, value: u8) {
        if self.core.write(cycle, addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper621 {
    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.filter = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_mmc1(cart, ctx.cpu_cycle, addr, value);
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.core.cpu_tick();
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if value & 0x80 != 0 {
            self.write_mmc1(cart, 0, 0x8000, value);
            return;
        }
        let target = 0x8000 | ((u32::from(addr) << 13) & 0x6000) as u16;
        for bit in 0..5u8 {
            self.write_mmc1(cart, 0, target, (value >> bit) & 1);
            if bit < 4 {
                self.core.filter = self.core.filter.saturating_sub(2);
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
