//! Mapper 366 — GN-45 (`366.c`), split out of `nes2_w5a.rs`.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, Nes2Mmc3Core, MMC3_TYPE_AX5202P};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper366 {
    mmc3: Nes2Mmc3Core,
    outer: u8,
    wram: Vec<u8>,
}

impl Mapper366 {
    pub fn new(cart: &mut CartData) -> Mapper366 {
        let mut board = Mapper366 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
            outer: 0,
            wram: vec![0; 8192],
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let outer = i32::from(self.outer);
        self.mmc3.sync_prg(0x0F, outer & !0x0F);
        self.mmc3.sync_chr(0x7F, (outer << 3) & !0x7F);
        self.mmc3.set_mirror(cart, mirror_from_a000(self.mmc3.a000b));
    }

    fn read_low(&self, addr: u16) -> u8 {
        if !self.mmc3.asic_wram_readable() {
            return (addr >> 8) as u8;
        }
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

impl Mapper for Mapper366 {
    crate::mappers::private_ram!(wram);

    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.mmc3.reset_regs();
        self.mmc3.a000b = 0;
        self.mmc3.a001b = 0;
        self.outer = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.outer = 0;
        self.mmc3.a000b = 0;
        self.mmc3.a001b = 0;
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
            0x6000..=0x7FFF => self.read_low(addr),
            0x8000..=0xFFFF => self.mmc3.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_rom(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (self.mmc3.a001b & 0x40) != 0 {
            return;
        }
        if !self.wram.is_empty() {
            let index = usize::from(addr & 0x1FFF) & (self.wram.len() - 1).min(0x1FFF);
            if let Some(cell) = self.wram.get_mut(index) {
                *cell = value;
            }
        }
        if (self.outer & 0x80) == 0 {
            self.outer = (addr & 0xFF) as u8;
            self.sync(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.mmc3.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.mmc3.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            self.mmc3.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save(w);
        w.write_u8(self.outer);
        w.write_sized_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        self.outer = r.read_u8()?;
        self.wram = r.read_sized_bytes()?.to_vec();
        self.sync(cart);
        Ok(())
    }
}
