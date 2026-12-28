//! Mapper 559 — Subor Sango II VRC4 derivative with data scrambling.

use crate::error::EmuResult;
use crate::mappers::common::jy_core::mirroring_from_pages;
use crate::mappers::common::nes2_vrc24::Nes2Vrc24Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper559 {
    core: Nes2Vrc24Core,
    has_wram: bool,
    ext_prg: u8,
    nt: [u8; 4],
    nt_ram: Vec<u8>,
    nt_pages: [u8; 4],
}

impl Mapper559 {
    pub fn new(cart: &mut CartData) -> Mapper559 {
        let mut mapper = Mapper559 {
            core: Nes2Vrc24Core::new(true, true, 0x400, 0x800),
            has_wram: cart.battery || cart.prg_ram_size != 0 || cart.prg_ram_save_size != 0,
            ext_prg: 0xFE,
            nt: [0xE0, 0xE0, 0xE1, 0xE1],
            nt_ram: vec![0; 2048],
            nt_pages: [0; 4],
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        for slot in 0..4u8 {
            let bank = if slot == 2 {
                i32::from(self.ext_prg)
            } else {
                self.core.vrc_prg_bank(slot)
            };
            self.core.prg8[usize::from(slot)] = bank & 0x1F;
        }
        self.core.sync_chr(0x1FF, 0);
        for page in 0..4 {
            self.nt_pages[page] = self.nt[page] & 1;
        }
        cart.mirroring = mirroring_from_pages(self.nt_pages);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let decoded = self.core.decode_reg(addr);
        if decoded & 0xF003 == 0x9003 {
            if addr & 4 != 0 {
                self.nt[(addr & 3) as usize] = value;
            } else {
                self.ext_prg = value;
            }
            self.sync(cart);
            return;
        }
        if decoded & 0xF003 == 0x9001 {
            return;
        }
        if self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }

    fn nt_read(&self, addr: u16) -> u8 {
        let page = usize::from((addr >> 10) & 3);
        let index = usize::from(self.nt_pages[page]) * 0x400 + usize::from(addr & 0x3FF);
        self.nt_ram.get(index).copied().unwrap_or(0)
    }

    fn nt_write(&mut self, addr: u16, value: u8) {
        let page = usize::from((addr >> 10) & 3);
        let index = usize::from(self.nt_pages[page]) * 0x400 + usize::from(addr & 0x3FF);
        if let Some(cell) = self.nt_ram.get_mut(index) {
            *cell = value;
        }
    }
}

impl Mapper for Mapper559 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        self.has_wram
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.nt_ram.fill(0);
        self.ext_prg = 0xFE;
        self.nt = [0xE0, 0xE0, 0xE1, 0xE1];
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
            let value = if addr >= 0xB000 && addr & 0x400 != 0 {
                value >> 4
            } else {
                value
            };
            self.write_reg(cart, addr, value);
        }
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        (addr >> 8) as u8
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.core.tick_vrc4_irq();
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], &self.nt_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core
            .write_chr(cart, &mut [], &mut self.nt_ram, addr, value);
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_read(addr)
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_read(addr)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        self.nt_write(addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.ext_prg);
        w.write_bytes(&self.nt);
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
        self.ext_prg = r.read_u8()?;
        r.read_into(&mut self.nt)?;
        r.read_into(&mut self.nt_pages)?;
        self.nt_ram = r.read_sized_bytes()?.to_vec();
        cart.mirroring = mirroring_from_pages(self.nt_pages);
        Ok(())
    }
}
