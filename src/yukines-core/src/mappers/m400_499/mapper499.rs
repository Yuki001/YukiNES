//! FC-41 multicarts with MMC1A (499) or MMC1B (766).

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper499 {
    core: Nes2Mmc1Core,
    reg_addr: u8,
}

impl Mapper499 {
    pub fn new(cart: &mut CartData) -> Mapper499 {
        let mut board = Mapper499 {
            core: Nes2Mmc1Core::new(true, cart.mapper_number != 766),
            reg_addr: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.chr_writable = true;
        self.core.sync_mirror(cart);
        let prg_or = i32::from(self.reg_addr) << 3;
        self.core.sync_prg(cart, 0x07, prg_or & !0x07);
        let chr_or = i32::from(self.reg_addr) << 5;
        self.core.sync_chr(cart, 0x1F, chr_or & !0x1F);
    }

    fn write_mmc1(&mut self, cart: &mut CartData, cycle: i64, addr: u16, value: u8) {
        if self.core.write(cycle, addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper499 {
    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.reg_addr = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.reg_addr = 0;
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

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.core.is_mmc1a {
            0
        } else if self.core.wram_enabled() {
            cart.wram[usize::from(addr & 0x1FFF)]
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        // Writes clock the outer latch even if the MMC1B disables RAM reads.
        // The latch replaces the RAM write strobe and A3 locks it until reset.
        if self.reg_addr & 0x08 == 0 {
            self.reg_addr = (addr & 0xFF) as u8;
            self.sync(cart);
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
        w.write_u8(self.reg_addr);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.reg_addr = r.read_u8()?;
        self.sync(cart);
        Ok(())
    }
}
