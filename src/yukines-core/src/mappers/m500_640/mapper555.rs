//! Mapper 555 — MMC3 timer board (`mmc3.c`), split out of `nes2_w5a.rs`.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{
    mirror_from_a000, ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper555 {
    mmc3: Nes2Mmc3Core,
    regs: [u8; 2],
    count32: u32,
    count_expired: bool,
    wram: Vec<u8>,
    chr_ram: Vec<u8>,
}

impl Mapper555 {
    pub fn new(cart: &mut CartData) -> Mapper555 {
        let mut board = Mapper555 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            regs: [0; 2],
            count32: 0,
            count_expired: false,
            wram: vec![0; 16 * 1024],
            chr_ram: vec![0; 8192],
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let reg0 = self.regs[0];
        let base = (i32::from(reg0) << 5) & 0x80;
        for slot in 0..8u8 {
            let value = self.mmc3.chr_bank(slot);
            let index = usize::from(slot);
            if (reg0 & 0x06) == 0x02 {
                if (value & 0x40) != 0 {
                    self.mmc3.chr1k[index] = ChrSrc::Ram(base | (value & 0x07));
                } else {
                    self.mmc3.chr1k[index] = ChrSrc::Chip(base | (value & 0xFF));
                }
            } else {
                self.mmc3.chr1k[index] = ChrSrc::Chip(base | (value & 0x7F));
            }
        }
        let mask = ((i32::from(reg0) << 3) & 0x18) | 0x07;
        let base = (i32::from(reg0) << 3) & 0x20;
        self.mmc3.sync_prg(mask, base);
        self.mmc3.set_mirror(cart, mirror_from_a000(self.mmc3.a000b));
    }

    fn read_exp(&self, addr: u16) -> u8 {
        if (addr & 0x800) != 0 {
            0x5C | if self.count_expired { 0x80 } else { 0 }
        } else {
            self.wram
                .get(0x2000 | usize::from(addr & 0xFFF))
                .copied()
                .unwrap_or(0)
        }
    }

    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (addr & 0x800) != 0 {
            self.regs[usize::from((addr >> 10) & 1)] = value;
            self.sync(cart);
        } else if let Some(cell) = self.wram.get_mut(0x2000 | usize::from(addr & 0xFFF)) {
            *cell = value;
        }
    }

    fn read_low(&self, addr: u16) -> u8 {
        if self.wram.is_empty() {
            return 0;
        }
        let index = usize::from(addr & 0x1FFF) & (self.wram.len() - 1).min(0x1FFF);
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.mmc3.write_reg(addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper555 {
    crate::mappers::private_ram!(wram);
    crate::mappers::private_ram!(chr_ram);

    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.mmc3.reset_regs();
        self.mmc3.a000b = 0;
        self.mmc3.a001b = 0;
        self.regs = [0; 2];
        self.count_expired = false;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.regs = [0; 2];
        self.count32 = 0;
        self.mmc3.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4020..=0x5FFF => self.read_exp(addr),
            0x6000..=0x7FFF => self.read_low(addr),
            0x8000..=0xFFFF => self.mmc3.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x4020..=0x5FFF => self.write_exp(cart, addr, value),
            0x8000..=0xFFFF => self.write_rom(cart, addr, value),
            _ => {}
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !self.wram.is_empty() {
            let index = usize::from(addr & 0x1FFF) & (self.wram.len() - 1).min(0x1FFF);
            if let Some(cell) = self.wram.get_mut(index) {
                *cell = value;
            }
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if (self.regs[0] & 0x08) == 0 {
            self.count32 = 0;
            self.count_expired = false;
        } else {
            self.count32 = self.count32.wrapping_add(1);
            if self.count32 == 0x2000_0000 {
                self.count_expired = true;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.mmc3.read_chr(cart, &self.chr_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.mmc3
            .write_chr(cart, &mut self.chr_ram, addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            self.mmc3.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save(w);
        w.write_bytes(&self.regs);
        w.write_u32(self.count32);
        w.write_bool(self.count_expired);
        w.write_sized_bytes(&self.wram);
        w.write_sized_bytes(&self.chr_ram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        r.read_into(&mut self.regs)?;
        self.count32 = r.read_u32()?;
        self.count_expired = r.read_bool()?;
        self.wram = r.read_sized_bytes()?.to_vec();
        self.chr_ram = r.read_sized_bytes()?.to_vec();
        self.sync(cart);
        Ok(())
    }
}
