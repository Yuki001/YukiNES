//! NES 2.0 mapper 546: 03-101 MMC1 multicart with CHR-RAM write protection.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper546 {
    core: Nes2Mmc1Core,
    reg_addr: u8,
}

impl Mapper546 {
    pub fn new(cart: &mut CartData) -> Mapper546 {
        let mut board = Mapper546 {
            core: Nes2Mmc1Core::new(true, false),
            reg_addr: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.chr_writable = true;
        self.core.sync_mirror(cart);
        if self.reg_addr & 0x10 != 0 {
            self.core.sync_prg(cart, 0x0F, 0x10);
        } else if self.reg_addr & 0x20 != 0 {
            self.core.set_prg32(cart, i32::from(self.reg_addr >> 1));
        } else {
            let bank = i32::from(self.reg_addr);
            self.core.set_prg16(cart, false, bank);
            self.core.set_prg16(cart, true, bank);
        }
        self.core.set_chr8(cart, 0);
        self.core.chr_writable = self.reg_addr & 0x80 == 0;
    }

    fn write_mmc1(&mut self, cart: &mut CartData, cycle: i64, addr: u16, value: u8) {
        if self.core.write(cycle, addr, value) {
            self.sync(cart);
        }
    }

    fn wram_bytes(cart: &CartData) -> usize {
        let size = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            8192
        };
        size.min(cart.wram.len().max(1))
    }
}

impl Mapper for Mapper546 {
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
        if addr < 0x8000 {
            return;
        }
        if addr < 0xA000 && addr & 0x0F00 == 0 {
            self.reg_addr = (addr & 0xFF) as u8;
            self.sync(cart);
        }
        self.write_mmc1(cart, ctx.cpu_cycle, addr, value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.core.cpu_tick();
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let size = Self::wram_bytes(cart);
        if size == 0 {
            return 0;
        }
        if !self.core.wram_enabled() {
            return (addr >> 8) as u8;
        }
        let index = usize::from(addr & 0x1FFF) % size;
        cart.wram.get(index).copied().unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let size = Self::wram_bytes(cart);
        if size == 0 || !self.core.wram_enabled() {
            return;
        }
        let index = usize::from(addr & 0x1FFF) % size;
        if let Some(slot) = cart.wram.get_mut(index) {
            *slot = value;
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
