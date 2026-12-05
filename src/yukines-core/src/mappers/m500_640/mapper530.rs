//! Mapper 530 — AX5705 VRC4 derivative with address and bank scrambling.

use crate::error::EmuResult;
use crate::mappers::common::nes2_vrc24::{ChrSlot, Nes2Vrc24Core};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper530 {
    core: Nes2Vrc24Core,
}

impl Mapper530 {
    pub fn new(cart: &mut CartData) -> Mapper530 {
        let mut mapper = Mapper530 {
            core: Nes2Vrc24Core::new(true, true, 0x01, 0x02),
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        for slot in 0..4u8 {
            let bank = self.core.vrc_prg_bank(slot);
            let bank = ((bank << 2) & 0x8) | ((bank >> 2) & 0x2) | (bank & !0xA);
            self.core.prg8[usize::from(slot)] = bank & 0x1F;
        }
        for slot in 0..8u8 {
            let bank = self.core.vrc_chr_bank(slot);
            let bank = ((bank << 1) & 0x40) | ((bank >> 1) & 0x20) | (bank & !0x60);
            self.core.chr_slot[usize::from(slot)] = ChrSlot::Chip(bank & 0x1FF);
        }
        self.core.sync_mirror(cart);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let decoded = self.core.decode_reg(addr);
        if decoded & 0xF000 == 0x9000 && decoded & 1 != 0 {
            return;
        }
        if self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper530 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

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

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            (addr >> 8) as u8
        } else {
            self.core.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            let addr = (addr & !0x1000) | ((addr << 9) & 0x1000);
            self.write_reg(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        (addr >> 8) as u8
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.core.tick_vrc4_irq();
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], &mut [], addr, value);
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
        self.core.sync_mirror(cart);
        Ok(())
    }
}
