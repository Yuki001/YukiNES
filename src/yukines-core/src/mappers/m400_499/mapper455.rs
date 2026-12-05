//! Mapper 455 — N625836 (`455.c`).

use crate::error::EmuResult;
use crate::mappers::common::asic::AsicMmC3;
use crate::mappers::common::nes2_mmc3::{
    mirror_from_a000, ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper455 {
    core: Nes2Mmc3Core,
    mmc3: AsicMmC3,
    exp: [u8; 2],
}

impl Mapper455 {
    pub fn new(cart: &mut CartData) -> Mapper455 {
        let mut board = Mapper455 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            mmc3: AsicMmC3::new(),
            exp: [0; 2],
        };
        board.core.chr_writable = cart.chr_is_ram;
        board.power_on(cart);
        board
    }

    fn sync_prg(&mut self, and: i32, or: i32) {
        for slot in 0..4u8 {
            self.core.prg8[usize::from(slot)] = (self.mmc3.prg_bank(slot) & and) | or;
        }
    }

    fn sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            self.core.chr1k[usize::from(slot)] =
                ChrSrc::Chip((self.mmc3.chr_bank(slot) & and) | or);
        }
    }

    fn sync(&mut self, cart: &mut CartData) {
        if (self.exp[0] & 0x01) != 0 {
            if (self.exp[0] & 0x02) != 0 {
                self.core.set_prg32(i32::from(self.exp[0] >> 3));
            } else {
                let bank = i32::from(self.exp[0] >> 2);
                self.core.set_prg16(0x8000, bank);
                self.core.set_prg16(0xC000, bank);
            }
            self.sync_chr(0xFF, 0x00);
        } else {
            let prg_and = 0x1F;
            let chr_and = if (self.exp[1] & 0x02) != 0 { 0x7F } else { 0xFF };
            let prg_or = i32::from(self.exp[0] >> 1);
            let chr_or = i32::from(self.exp[1]) << 6;
            self.sync_prg(prg_and, prg_or & !prg_and);
            self.sync_chr(chr_and, chr_or & !chr_and);
        }
        self.core
            .set_mirror(cart, mirror_from_a000(self.mmc3.mirroring));
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 0xE001 {
            0x8000 => self.mmc3.index = value,
            0x8001 => self.mmc3.regs[usize::from(self.mmc3.index & 7)] = value,
            0xA000 => self.mmc3.mirroring = value,
            0xA001 => self.mmc3.wram = value,
            0xC000 => self.mmc3.reload_value = value,
            0xC001 => {
                self.mmc3.reload_request = true;
                self.mmc3.counter = 0;
            }
            0xE000 => {
                self.mmc3.irq_asserted = false;
                self.mmc3.irq_enable = false;
            }
            0xE001 => self.mmc3.irq_enable = true,
            _ => {}
        }
        if addr < 0xC000 {
            self.sync(cart);
        }
    }

    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (addr & 0x100) != 0 {
            self.exp[0] = value;
            self.exp[1] = (addr & 0xFF) as u8;
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper455 {
    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.exp = [0; 2];
        self.mmc3.clear();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.mmc3.irq_asserted = false;
        self.exp = [0; 2];
        self.mmc3.clear();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x7FFF => {
                if addr < 0x6000 {
                    ctx.open_bus
                } else {
                    0
                }
            }
            _ => self.core.read_prg(cart, addr),
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x7FFF => {
                if addr < 0x6000 {
                    ctx.open_bus
                } else {
                    0
                }
            }
            _ => self.core.read_prg(cart, addr),
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x0000..=0x5FFF => self.write_exp(cart, addr, value),
            0x8000..=0xFFFF => self.write_reg(cart, addr, value),
            _ => {}
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            self.mmc3.clock(true);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.mmc3.index);
        w.write_bytes(&self.mmc3.regs);
        w.write_u8(self.mmc3.mirroring);
        w.write_u8(self.mmc3.wram);
        w.write_u8(self.mmc3.reload_value);
        w.write_bool(self.mmc3.reload_request);
        w.write_bool(self.mmc3.irq_enable);
        w.write_u8(self.mmc3.counter);
        w.write_bool(self.mmc3.irq_asserted);
        w.write_bytes(&self.exp);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.mmc3.index = r.read_u8()?;
        r.read_into(&mut self.mmc3.regs)?;
        self.mmc3.mirroring = r.read_u8()?;
        self.mmc3.wram = r.read_u8()?;
        self.mmc3.reload_value = r.read_u8()?;
        self.mmc3.reload_request = r.read_bool()?;
        self.mmc3.irq_enable = r.read_bool()?;
        self.mmc3.counter = r.read_u8()?;
        self.mmc3.irq_asserted = r.read_bool()?;
        r.read_into(&mut self.exp)?;
        Ok(())
    }
}
