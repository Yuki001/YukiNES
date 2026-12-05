//! Mapper 344 — BMC GN-26 (`gn26.c`), split out of `nes2_w5a.rs`.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper344 {
    mmc3: Nes2Mmc3Core,
    outer: u8,
    pad: u8,
    pad_read: bool,
    wram: Vec<u8>,
}

impl Mapper344 {
    pub fn new(cart: &mut CartData) -> Mapper344 {
        let mut board = Mapper344 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            outer: 0,
            pad: 0,
            pad_read: false,
            wram: vec![0; 1024],
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let outer = self.outer;
        let chr_and = if (outer & 0x04) != 0 { 0xFF } else { 0x7F };
        let chr_or = i32::from(outer) << 7;
        self.mmc3.sync_chr(chr_and, chr_or & !chr_and);
        if (outer & 4) != 0 {
            let slot = if (self.mmc3.cmd & 0x40) != 0 { 2 } else { 0 };
            self.mmc3.set_prg32(
                (i32::from(outer) << 2) | (self.mmc3.prg_bank(slot) >> 2),
            );
        } else {
            self.mmc3.sync_prg(0x0F, i32::from(outer) << 4);
        }
        self.mmc3.set_mirror(cart, mirror_from_a000(self.mmc3.a000b));
    }

    fn read_low(&self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (self.pad & 1) != 0 {
            ctx.open_bus
        } else {
            self.wram
                .get(usize::from(addr & 0x1FFF) & (self.wram.len() - 1).min(0x1FFF))
                .copied()
                .unwrap_or(0)
        }
    }

    fn read_prg(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.pad_read && (self.pad & 1) != 0 {
            ctx.open_bus
        } else {
            self.mmc3.read_prg(cart, addr)
        }
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.mmc3.write_reg(addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper344 {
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
        self.pad = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.outer = 0;
        self.pad = self.pad.wrapping_add(1);
        let (a000b, a001b) = (self.mmc3.a000b, self.mmc3.a001b);
        self.mmc3.reset_regs();
        self.mmc3.a000b = a000b;
        self.mmc3.a001b = a001b;
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value & 1;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.read_low(addr, ctx),
            0x8000..=0xFFFF => self.read_prg(cart, addr, ctx),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_rom(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_low(addr, ctx)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if (self.mmc3.a001b & 0x80) != 0 && (self.mmc3.a001b & 0x40) == 0 {
            self.outer = (addr & 0xFF) as u8;
            self.pad_read = (self.outer & 0x08) != 0;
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
        w.write_u8(self.pad);
        w.write_bool(self.pad_read);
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
        self.pad = r.read_u8()?;
        self.pad_read = r.read_bool()?;
        self.wram = r.read_sized_bytes()?.to_vec();
        self.sync(cart);
        Ok(())
    }
}
