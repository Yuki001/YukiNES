//! Mapper 345 — BMC L6IN1 (`bmcl6in1.c`), split out of `nes2_w5a.rs`.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper345 {
    mmc3: Nes2Mmc3Core,
    outer: u8,
    chr8_latch: i32,
    wram: Vec<u8>,
}

impl Mapper345 {
    pub fn new(cart: &mut CartData) -> Mapper345 {
        let mut board = Mapper345 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            outer: 0,
            chr8_latch: 0,
            wram: vec![0; 1024],
        };
        board.power_on(cart);
        board
    }

    fn reset_regs(&mut self) {
        let (a000b, a001b) = (self.mmc3.a000b, self.mmc3.a001b);
        self.mmc3.reset_regs();
        self.mmc3.a000b = a000b;
        self.mmc3.a001b = a001b;
        self.chr8_latch = i32::from(self.mmc3.regs[5]);
    }

    fn sync(&mut self, cart: &mut CartData) {
        let outer = self.outer;
        if (outer & 0x0C) != 0 {
            self.mmc3.sync_prg(0x0F, i32::from(outer & 0xC0) >> 2);
        } else {
            self.mmc3.set_prg32(
                i32::from(outer & 0xC0) >> 4 | i32::from(outer & 0x03),
            );
        }
        self.mmc3.set_chr8(self.chr8_latch);
        let mirror = if (outer & 0x20) != 0 {
            let selector = 2 + ((outer & 0x10) >> 1);
            if selector == 2 {
                Mirroring::SingleLow
            } else if selector == 3 {
                Mirroring::SingleHigh
            } else {
                cart.mirroring
            }
        } else {
            mirror_from_a000(self.mmc3.a000b)
        };
        self.mmc3.set_mirror(cart, mirror);
    }

    fn read_low(&self, addr: u16) -> u8 {
        self.wram
            .get(usize::from(addr & 0x1FFF) & (self.wram.len() - 1).min(0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr >= 0xC000 {
            self.mmc3.write_irq(addr, value);
            return;
        }
        let old = self.mmc3.cmd;
        self.mmc3.write_cmd(addr, value);
        match addr & 0xE001 {
            0x8000 => {
                if (value & 0x80) != (old & 0x80) {
                    self.chr8_latch = i32::from(self.mmc3.regs[5]);
                }
            }
            0x8001 => {
                let index = self.mmc3.cmd & 7;
                if index <= 1 {
                    self.chr8_latch = i32::from(value | 1);
                } else if index <= 5 {
                    self.chr8_latch = i32::from(value);
                }
            }
            _ => {}
        }
        self.sync(cart);
    }
}

impl Mapper for Mapper345 {
    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reset_regs();
        self.mmc3.a000b = 0;
        self.mmc3.a001b = 0;
        self.outer = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.outer = 0;
        self.reset_regs();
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

    fn cpu_write_wram(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.outer = value;
        self.chr8_latch = i32::from(self.mmc3.regs[5]);
        self.sync(cart);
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
        w.write_i32(self.chr8_latch);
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
        self.chr8_latch = r.read_i32()?;
        self.wram = r.read_sized_bytes()?.to_vec();
        self.sync(cart);
        Ok(())
    }
}
