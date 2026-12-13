//! Mapper 596 — FC-49 MMC3 multicart with board WRAM (`596.c`).

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{LowMap, Nes2Mmc3Core, MMC3_TYPE_AX5202P};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper596 {
    reg: u8,
    wram: Vec<u8>,
    core: Nes2Mmc3Core,
    kick_master: bool,
}

impl Mapper596 {
    pub fn new(cart: &mut CartData) -> Mapper596 {
        let wram_bytes = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            8192
        };
        let mut board = Mapper596 {
            reg: 0,
            wram: vec![0; wram_bytes],
            core: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync_prg(&mut self, cart: &CartData, and: i32, or: i32) {
        self.core.sync_prg(and, or);
        self.update_kick_master(cart);
    }

    fn update_kick_master(&mut self, cart: &CartData) {
        self.kick_master = self.core.read_prg(cart, 0xF885) == 0xA2
            && self.core.read_prg(cart, 0xF886) == 0x08
            && self.core.read_prg(cart, 0xF887) == 0xCA
            && self.core.read_prg(cart, 0xF888) == 0xD0
            && self.core.read_prg(cart, 0xF894) == 0x20
            && self.core.read_prg(cart, 0xF895) == 0xA7
            && self.core.read_prg(cart, 0xF896) == 0xFA
            && self.core.read_prg(cart, 0xF897) == 0xAD;
    }

    fn sync(&mut self, cart: &mut CartData) {
        let reg = i32::from(self.reg);
        let prg_and = if self.reg & 0x04 != 0 { 0x1F } else { 0x0F };
        let prg_or = reg << 4;
        let chr_or = reg << 7;
        if !self.wram.is_empty() {
            self.core.low = LowMap::Wram(0);
        }
        self.sync_prg(cart, prg_and, prg_or & !prg_and);
        self.core.sync_chr(0x7F, chr_or & !0x7F);
        self.core.sync_mirror(cart);
    }

    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        if !self.core.asic_wram_readable() {
            return (addr >> 8) as u8;
        }
        match self.core.low {
            LowMap::Prg(bank) => cart.read_prg_bank(bank, 8192, usize::from(addr & 0x1FFF)),
            LowMap::Wram(page) => {
                let banks = (self.wram.len() / 8192).max(1) as i32;
                let index = (page & (banks - 1)) as usize * 8192 + usize::from(addr & 0x1FFF);
                self.wram.get(index).copied().unwrap_or(0)
            }
            LowMap::Nothing => 0,
        }
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if !self.core.asic_wram_writable() {
            return;
        }
        if let LowMap::Wram(page) = self.core.low {
            let banks = (self.wram.len() / 8192).max(1) as i32;
            let index = (page & (banks - 1)) as usize * 8192 + usize::from(addr & 0x1FFF);
            if let Some(cell) = self.wram.get_mut(index) {
                *cell = value;
            }
        }
        if self.reg & 0x08 == 0 {
            self.reg = value;
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper596 {
    crate::mappers::private_ram!(wram);

    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.core.reset_regs();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.core.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            ctx.open_bus
        } else if addr < 0x8000 {
            self.read_low(cart, addr)
        } else {
            self.core.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.write_low(cart, addr, value);
        } else if self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            if self.kick_master && ctx.scanline == 238 {
                self.core.clock_irq_counter();
            }
            self.core.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.reg);
        w.write_bool(self.kick_master);
        w.write_sized_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.reg = r.read_u8()?;
        self.kick_master = r.read_bool()?;
        self.wram = r.read_sized_bytes()?.to_vec();
        Ok(())
    }
}
