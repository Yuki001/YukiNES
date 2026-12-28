//! Mapper 527 — AX-40G VRC2 derivative with board-owned nametables.

use crate::error::EmuResult;
use crate::mappers::common::jy_core::mirroring_from_pages;
use crate::mappers::common::nes2_vrc24::Nes2Vrc24Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper527 {
    core: Nes2Vrc24Core,
    nt_ram: Vec<u8>,
    nt_pages: [u8; 4],
}

impl Mapper527 {
    pub fn new(cart: &mut CartData) -> Mapper527 {
        let mut mapper = Mapper527 {
            core: Nes2Vrc24Core::new(false, true, 0x01, 0x02),
            nt_ram: vec![0; 2048],
            nt_pages: [0; 4],
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.sync_prg(0x1F, 0);
        self.core.sync_chr(0x1FF, 0);
        let a = ((self.core.vrc_chr_bank(0) >> 7) & 1) as u8;
        let b = ((self.core.vrc_chr_bank(1) >> 7) & 1) as u8;
        self.nt_pages = [a, a, b, b];
        cart.mirroring = mirroring_from_pages(self.nt_pages);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let decoded = self.core.decode_reg(addr);
        if self.core.write_reg(addr, value) {
            if decoded & 0xF000 == 0x9000 {
                self.core.mirroring = value;
            }
            self.sync(cart);
        }
    }

    fn read_nt_byte(&self, addr: u16) -> u8 {
        let page = usize::from((addr >> 10) & 3);
        let index = usize::from(self.nt_pages[page]) * 0x400 + usize::from(addr & 0x3FF);
        self.nt_ram.get(index).copied().unwrap_or(0)
    }

    fn write_nt_byte(&mut self, addr: u16, value: u8) {
        let page = usize::from((addr >> 10) & 3);
        let index = usize::from(self.nt_pages[page]) * 0x400 + usize::from(addr & 0x3FF);
        if let Some(cell) = self.nt_ram.get_mut(index) {
            *cell = value;
        }
    }
}

impl Mapper for Mapper527 {
    fn handles_nametables(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.nt_ram.fill(0);
        self.core.clear();
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x8000 {
            self.core.read_prg(cart, addr)
        } else if addr < 0x7000 {
            self.core.pins
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x7000 {
            self.core.pins = value;
            self.sync(cart);
        } else if addr >= 0x8000 {
            self.write_reg(cart, addr, value);
        }
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x7000 {
            self.core.pins
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x7000 {
            self.core.pins = value;
            self.sync(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], &self.nt_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core
            .write_chr(cart, &mut [], &mut self.nt_ram, addr, value);
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_nt_byte(addr)
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_nt_byte(addr)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        self.write_nt_byte(addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_bytes(&self.nt_pages);
        w.write_sized_bytes(&self.nt_ram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        r.read_into(&mut self.nt_pages)?;
        self.nt_ram = r.read_sized_bytes()?.to_vec();
        cart.mirroring = mirroring_from_pages(self.nt_pages);
        Ok(())
    }
}
