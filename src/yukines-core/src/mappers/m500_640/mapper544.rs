//! Mapper 544 — Wai Xing FS306 VRC4 derivative with CHR-RAM comparator.

use crate::error::EmuResult;
use crate::mappers::common::jy_core::mirroring_from_pages;
use crate::mappers::common::nes2_vrc24::{ChrSlot, Nes2Vrc24Core};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper544 {
    core: Nes2Vrc24Core,
    ext_prg: u8,
    nt: [u8; 4],
    cmp_mask: u8,
    cmp_value: u8,
    wram_size: usize,
    chr_ram: Vec<u8>,
    nt_ram: Vec<u8>,
    nt_pages: [u8; 4],
}

impl Mapper544 {
    pub fn new(cart: &mut CartData) -> Mapper544 {
        let wram_size = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            8192
        };
        let chr_ram = vec![0; if cart.nes2 { cart.chr_ram_size } else { 2048 }];
        let mut mapper = Mapper544 {
            core: Nes2Vrc24Core::new(true, true, 0x400, 0x800),
            ext_prg: 0xFE,
            nt: [0xE0, 0xE0, 0xE1, 0xE1],
            cmp_mask: 0xFC,
            cmp_value: 0x28,
            wram_size,
            chr_ram,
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

        for slot in 0..8u8 {
            let bank = self.core.vrc_chr_bank(slot);
            let matched = (bank & i32::from(self.cmp_mask)) == i32::from(self.cmp_value);
            // An unpopulated RAM chip leaves the previous page on the bus.
            if matched && self.chr_ram.len() < 1024 {
                continue;
            }
            self.core.chr_slot[usize::from(slot)] = if matched {
                ChrSlot::Ram(bank)
            } else {
                ChrSlot::Chip(bank)
            };
        }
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

    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        let gated = self.core.misc & 1 != 0 || self.wram_size >= 8192;
        if !gated || self.wram_size == 0 {
            return (addr >> 8) as u8;
        }
        let index = usize::from(addr.wrapping_sub(0x6000)) & (self.wram_size - 1);
        cart.wram.get(index).copied().unwrap_or(0)
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let gated = self.core.misc & 1 != 0 || self.wram_size >= 8192;
        if gated && self.wram_size != 0 {
            let index = usize::from(addr.wrapping_sub(0x6000)) & (self.wram_size - 1);
            if let Some(cell) = cart.wram.get_mut(index) {
                *cell = value;
            }
        }
    }

    fn intercept_ppu_write(&mut self, cart: &mut CartData, addr: u16) {
        if addr & 0x2000 != 0 {
            return;
        }
        let bank = self.core.vrc_chr_bank(((addr >> 10) & 7) as u8);
        if bank & 0x80 == 0 {
            return;
        }
        const COMPARES: [u8; 8] = [0x28, 0x00, 0x4C, 0x64, 0x46, 0x7C, 0x04, 0xFF];
        if bank & 0x10 != 0 {
            self.cmp_mask = 0x00;
            self.cmp_value = 0xFF;
        } else {
            let mut index = 0usize;
            if bank & 0x02 != 0 {
                index |= 1;
            }
            if bank & 0x08 != 0 {
                index |= 2;
            }
            if bank & 0x40 != 0 {
                index |= 4;
            }
            self.cmp_mask = if bank & 0x40 != 0 { 0xFE } else { 0xFC };
            self.cmp_value = COMPARES[index];
        }
        self.sync(cart);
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

impl Mapper for Mapper544 {
    crate::mappers::private_ram!(aux_chr_ram);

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
        self.ext_prg = 0xFE;
        self.nt = [0xE0, 0xE0, 0xE1, 0xE1];
        self.cmp_mask = 0xFC;
        self.cmp_value = 0x28;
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
            self.write_low(cart, addr, value);
        } else {
            self.write_reg(cart, addr, value);
        }
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.core.tick_vrc4_irq();
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &self.chr_ram, &self.nt_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.intercept_ppu_write(cart, addr);
        self.core
            .write_chr(cart, &mut self.chr_ram, &mut self.nt_ram, addr, value);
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
        w.write_u8(self.cmp_mask);
        w.write_u8(self.cmp_value);
        w.write_bytes(&self.nt_pages);
        w.write_sized_bytes(&self.nt_ram);
        w.write_sized_bytes(&self.chr_ram);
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
        self.cmp_mask = r.read_u8()?;
        self.cmp_value = r.read_u8()?;
        r.read_into(&mut self.nt_pages)?;
        self.nt_ram = r.read_sized_bytes()?.to_vec();
        self.chr_ram = r.read_sized_bytes()?.to_vec();
        cart.mirroring = mirroring_from_pages(self.nt_pages);
        Ok(())
    }
}
