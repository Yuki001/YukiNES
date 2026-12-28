//! Mapper 460 — FC-29-40/K-3101 (`460.c`).

use crate::error::EmuResult;
use crate::mappers::common::asic::AsicMmC3;
use crate::mappers::common::nes2_mmc3::{
    mirror_from_a000, ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper460 {
    core: Nes2Mmc3Core,
    mmc3: AsicMmC3,
    submapper: u8,
    exp0: u8,
    pad: u8,
    chr_ram: Vec<u8>,
}

impl Mapper460 {
    pub fn new(cart: &mut CartData) -> Mapper460 {
        let chr_ram_bytes = if cart.chr_rom_size == 0 {
            0
        } else if cart.nes2 {
            cart.chr_ram_size
        } else {
            8192
        };
        let mut board = Mapper460 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            mmc3: AsicMmC3::new(),
            submapper: cart.submapper,
            exp0: 0,
            pad: 0,
            chr_ram: vec![0; chr_ram_bytes],
        };
        board.core.chr_writable = cart.chr_is_ram;
        board.power_on(cart);
        board
    }

    fn prg_bank(&self, slot: u8) -> i32 {
        if (self.exp0 & 0x08) != 0 {
            let mask = if (self.exp0 & 0x10) != 0 { 3 } else { 1 };
            (self.mmc3.prg_bank(slot & 1) & !mask) | i32::from(slot & mask as u8)
        } else {
            self.mmc3.prg_bank(slot)
        }
    }

    fn chr_bank(&self, slot: u8) -> i32 {
        if (self.exp0 & 0x04) != 0 {
            (self.mmc3.chr_bank((slot & 6) | ((slot >> 1) & 1)) << 1) | i32::from(slot & 1)
        } else {
            self.mmc3.chr_bank(slot)
        }
    }

    fn sync(&mut self, cart: &mut CartData) {
        let reg = self.exp0;
        for slot in 0..4u8 {
            self.core.prg8[usize::from(slot)] =
                (self.prg_bank(slot) & 0x0F) | ((i32::from(reg) << 4) & !0x0F);
        }
        if (reg & 0x04) != 0 {
            for slot in 0..8u8 {
                self.core.chr1k[usize::from(slot)] = ChrSrc::Chip(self.chr_bank(slot) & 0x1FF);
            }
        } else if !self.chr_ram.is_empty() {
            let mask = (self.chr_ram.len() / 1024) as i32 - 1;
            for (offset, slot) in self.core.chr1k.iter_mut().enumerate() {
                *slot = ChrSrc::Ram(offset as i32 & mask);
            }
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

    fn read_rom(&self, cart: &CartData, addr: u16) -> u8 {
        let gate = if self.submapper == 1 {
            (self.exp0 & 0x20) != 0
        } else {
            (self.exp0 & 0x80) != 0
        };
        if gate {
            self.core
                .read_prg(cart, (addr & !1) | u16::from(self.pad & 1))
        } else {
            self.core.read_prg(cart, addr)
        }
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16) {
        if (self.mmc3.wram & 0x80) != 0 && (self.mmc3.wram & 0x40) == 0 {
            self.exp0 = (addr & 0xFF) as u8;
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper460 {
    crate::mappers::private_ram!(aux_chr_ram);

    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        self.pad = 0;
        self.core.chr1k.fill(ChrSrc::Chip(0));
        self.mmc3.clear();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.mmc3.irq_asserted = false;
        self.pad = self.pad.wrapping_add(1);
        self.exp0 = 0;
        self.mmc3.clear();
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x5FFF => ctx.open_bus,
            0x6000..=0x7FFF => 0,
            _ => self.read_rom(cart, addr),
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x5FFF => ctx.open_bus,
            0x6000..=0x7FFF => 0,
            _ => self.read_rom(cart, addr),
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x6000..=0x7FFF => self.write_low(cart, addr),
            0x8000..=0xFFFF => self.write_reg(cart, addr, value),
            _ => {}
        }
    }

    fn peek_cpu_wram(&self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, _val: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &self.chr_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut self.chr_ram, addr, value);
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
        w.write_u8(self.exp0);
        w.write_u8(self.pad);
        w.write_sized_bytes(&self.chr_ram);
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
        self.exp0 = r.read_u8()?;
        self.pad = r.read_u8()?;
        let chr_ram = r.read_sized_bytes()?.to_vec();
        if !self.chr_ram.is_empty() {
            self.chr_ram = chr_ram;
        }
        Ok(())
    }
}
