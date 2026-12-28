//! Mapper 542 — JYV610/830626C VRC4 derivative with CIRAM CHR overlay.

use crate::error::EmuResult;
use crate::mappers::common::jy_core::mirroring_from_pages;
use crate::mappers::common::nes2_vrc24::{ChrSlot, Nes2Vrc24Core};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper542 {
    core: Nes2Vrc24Core,
    reg: u8,
    nt_ram: Vec<u8>,
    nt_pages: [u8; 4],
}

impl Mapper542 {
    pub fn new(cart: &mut CartData) -> Mapper542 {
        let mut mapper = Mapper542 {
            core: Nes2Vrc24Core::new(true, true, 0x01, 0x02),
            reg: 0,
            nt_ram: vec![0; 2048],
            nt_pages: [0; 4],
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.sync_prg(0x1F, 0);
        self.core.sync_chr(0x1FF, 0);
        self.core.low_prg = Some(0x0F);
        if self.reg & 1 != 0 {
            self.core.chr_slot[3] = ChrSlot::Ciram(1);
        }
        self.core.sync_mirror(cart);
        self.nt_pages = match cart.mirroring {
            Mirroring::Horizontal => [0, 0, 1, 1],
            Mirroring::Vertical | Mirroring::FourScreen => [0, 1, 0, 1],
            Mirroring::SingleLow => [0; 4],
            Mirroring::SingleHigh => [1; 4],
        };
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

    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        match self.core.low_prg {
            Some(bank) => cart.read_prg_bank(bank, 8192, usize::from(addr & 0x1FFF)),
            None => (addr >> 8) as u8,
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

impl Mapper for Mapper542 {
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
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.nt_ram.fill(0);
        self.reg = 0;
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
            self.read_low(cart, addr)
        } else {
            self.core.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        if (0xD000..0xF000).contains(&addr) && addr & 0x800 != 0 {
            self.reg = (addr >> 12) as u8;
            self.sync(cart);
        } else {
            self.write_reg(cart, addr, value);
        }
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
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
        w.write_u8(self.reg);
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
        self.reg = r.read_u8()?;
        r.read_into(&mut self.nt_pages)?;
        self.nt_ram = r.read_sized_bytes()?.to_vec();
        cart.mirroring = mirroring_from_pages(self.nt_pages);
        Ok(())
    }
}
