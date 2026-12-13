//! Mapper 369 — N49C-300 (`369.c`), including its mapper-40 IRQ personality.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{
    mirror_from_a000, LowMap, Nes2Mmc3Core, MMC3_TYPE_SHARP,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper369 {
    mmc3: Nes2Mmc3Core,
    mode: u8,
    prg_outer: u8,
    timer_enabled: bool,
    timer_count: u16,
    wram: Vec<u8>,
}

impl Mapper369 {
    pub fn new(cart: &mut CartData) -> Mapper369 {
        let mut board = Mapper369 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            mode: 0,
            prg_outer: 0,
            timer_enabled: false,
            timer_count: 0,
            wram: vec![0; 8192],
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        match self.mode {
            0x00 | 0x01 => {
                self.mmc3.set_prg32(i32::from(self.mode & 1));
                self.mmc3.set_chr8(i32::from(self.mode & 3));
            }
            0x13 => {
                self.mmc3.low = LowMap::Prg(0x0E);
                self.mmc3.prg8 = [0x0C, 0x0D, i32::from(self.prg_outer | 0x08), 0x0F];
                self.mmc3.set_chr8(i32::from(self.mode & 3));
            }
            0x37 => {
                self.mmc3.low = LowMap::Nothing;
                self.mmc3.sync_prg(0x0F, 0x10);
                self.mmc3.sync_chr(0x7F, 0x80);
            }
            0xFF => {
                self.mmc3.low = LowMap::Nothing;
                self.mmc3.sync_prg(0x1F, 0x20);
                self.mmc3.sync_chr(0xFF, 0x100);
            }
            _ => {}
        }
        self.mmc3.set_mirror(cart, mirror_from_a000(self.mmc3.a000b));
    }

    fn read_low(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match self.mmc3.low {
            LowMap::Prg(bank) => cart.read_prg_bank(bank, 8192, usize::from(addr & 0x1FFF)),
            _ if self.wram.is_empty() => ctx.open_bus,
            _ => {
                let index = usize::from(addr & 0x1FFF) & (self.wram.len() - 1).min(0x1FFF);
                self.wram.get(index).copied().unwrap_or(0)
            }
        }
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.mode == 0x13 {
            match addr & 0xE000 {
                0x8000 => {
                    self.mmc3.irq_asserted = false;
                    self.timer_enabled = false;
                    self.timer_count = 0;
                }
                0xA000 => self.timer_enabled = true,
                0xE000 => {
                    self.prg_outer = value & 7;
                    self.sync(cart);
                }
                _ => {}
            }
        } else if self.mmc3.write_reg(addr, value) {
            self.sync(cart);
        }
    }

    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (addr & 0xC100) == 0x4100 {
            self.mode = value;
            self.sync(cart);
        }
    }

    fn clock_scanline(&mut self) {
        let previous = self.mmc3.irq_count;
        if previous == 0 || self.mmc3.irq_reload {
            self.mmc3.irq_count = self.mmc3.irq_latch;
            self.mmc3.irq_reload = false;
        } else {
            self.mmc3.irq_count = self.mmc3.irq_count.wrapping_sub(1);
        }
        if previous != 0 && self.mmc3.irq_count == 0 && self.mmc3.irq_enabled {
            self.mmc3.irq_asserted = true;
        }
    }
}

impl Mapper for Mapper369 {
    crate::mappers::private_ram!(wram);

    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.mmc3.reset_regs();
        self.mmc3.a000b = 0;
        self.mmc3.a001b = 0;
        self.mmc3.low = LowMap::Nothing;
        self.mode = 0;
        self.prg_outer = 0;
        self.timer_enabled = false;
        self.timer_count = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.mode = 0;
        self.prg_outer = 0;
        self.timer_enabled = false;
        self.timer_count = 0;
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
            0x6000..=0x7FFF => self.read_low(cart, addr, ctx),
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

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr, ctx)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if matches!(self.mmc3.low, LowMap::Nothing) && !self.wram.is_empty() {
            let index = usize::from(addr & 0x1FFF) & (self.wram.len() - 1).min(0x1FFF);
            if let Some(cell) = self.wram.get_mut(index) {
                *cell = value;
            }
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.mode != 0x13 || !self.timer_enabled {
            return;
        }
        if self.timer_count < 4096 {
            self.timer_count += 1;
        } else {
            self.timer_enabled = false;
            self.mmc3.irq_asserted = true;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.mmc3.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.mmc3.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() && self.mode != 0x13 {
            self.clock_scanline();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save(w);
        w.write_u8(self.mode);
        w.write_u8(self.prg_outer);
        w.write_bool(self.timer_enabled);
        w.write_u16(self.timer_count);
        w.write_sized_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        self.mode = r.read_u8()?;
        self.prg_outer = r.read_u8()?;
        self.timer_enabled = r.read_bool()?;
        self.timer_count = r.read_u16()?;
        self.wram = r.read_sized_bytes()?.to_vec();
        self.sync(cart);
        Ok(())
    }
}
