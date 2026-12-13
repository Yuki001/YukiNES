//! Mapper 456 — K6C3001A (`456.c`).

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper456 {
    core: Nes2Mmc3Core,
    exp0: u8,
    wram: Vec<u8>,
}

impl Mapper456 {
    pub fn new(cart: &mut CartData) -> Mapper456 {
        let mut board = Mapper456 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            exp0: 0,
            wram: vec![0; 8192],
        };
        board.core.chr_writable = cart.chr_is_ram;
        board.power_on(cart);
        board
    }

    fn reset_regs(&mut self) {
        let a000b = self.core.a000b;
        let a001b = self.core.a001b;
        self.core.reset_regs();
        self.core.a000b = a000b;
        self.core.a001b = a001b;
    }

    fn sync(&mut self, cart: &mut CartData) {
        let base = i32::from(self.exp0);
        for slot in 0..4u8 {
            self.core.prg8[usize::from(slot)] =
                (self.core.prg_bank(slot) & 0x0F) | (base << 4);
        }
        for slot in 0..8u8 {
            let bank = (self.core.chr_bank(slot) & 0x7F) | (base << 7);
            self.core.set_chr1(u16::from(slot) << 10, bank);
        }
        self.core.set_mirror(cart, mirror_from_a000(self.core.a000b));
    }

    fn write_irq(&mut self, addr: u16, value: u8) {
        match addr & 0xE001 {
            0xC000 => self.core.irq_latch = value,
            0xC001 => self.core.irq_reload = true,
            0xE000 => {
                self.core.irq_asserted = false;
                self.core.irq_enabled = false;
            }
            0xE001 => self.core.irq_enabled = true,
            _ => {}
        }
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr < 0xC000 {
            self.core.write_cmd(addr, value);
            self.sync(cart);
        } else {
            self.write_irq(addr, value);
        }
    }

    fn wram_index(addr: u16) -> usize {
        usize::from(addr & 0x1FFF)
    }
}

impl Mapper for Mapper456 {
    crate::mappers::private_ram!(wram);

    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.reset_regs();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.irq_asserted = false;
        self.exp0 = 0;
        self.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x5FFF => ctx.open_bus,
            0x6000..=0x7FFF => self.wram[Self::wram_index(addr)],
            _ => self.core.read_prg(cart, addr),
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x5FFF => ctx.open_bus,
            0x6000..=0x7FFF => self.wram[Self::wram_index(addr)],
            _ => self.core.read_prg(cart, addr),
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x0000..=0x5FFF => {
                if (addr & 0x100) != 0 {
                    self.exp0 = value;
                    self.sync(cart);
                }
            }
            0x6000..=0x7FFF => {
                let index = Self::wram_index(addr);
                self.wram[index] = value;
            }
            _ => self.write_rom(cart, addr, value),
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (addr & 0x100) != 0 {
            self.exp0 = value;
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.wram[Self::wram_index(addr)]
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let index = Self::wram_index(addr);
        self.wram[index] = value;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            self.core.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.exp0);
        w.write_sized_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.exp0 = r.read_u8()?;
        self.wram = r.read_sized_bytes()?.to_vec();
        Ok(())
    }
}
