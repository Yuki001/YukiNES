//! NES 2.0 J.Y. ASIC boards — iNES mappers 281, 282, 295, 358, 386, 387, 388,
//! 397 and 421.
//!
//! The board is a
//! dispatcher: [`JyCore`] holds the four registers, the MMC4 CHR latch, the
//! ALU/DIP window and the four IRQ clock sources, while [`MapperW2Jy`] maps the
//! `Mapper` hooks onto it. Per-board behaviour comes from [`JyKind`]'s PRG/CHR
//! AND/OR masks and the `allowExtendedMirroring` flag (mapper 388 is the only
//! board that clears mode bits `$20`/`$08`).
//!
//! The four IRQ clock sources are:
//!
//! | `irqControl & 3` | source |
//! |---|---|
//! | 0 | M2 CPU cycles (`Mapper::cpu_tick`) |
//! | 1 | PPU A12 rising edges |
//! | 2 | PPU /RD pulses on pattern and nametable reads |
//! | 3 | CPU writes, clocked before the write is dispatched |
//!
//! Audio: none. Expansion DPCM is not synthesized by these boards.

use crate::error::EmuResult;
use crate::mappers::common::jy_core::{JyCore, JyKind};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 281/282/295/358/386/387/388/397/421 — a J.Y. ASIC cartridge.
pub struct MapperW2Jy {
    core: JyCore,
}

impl MapperW2Jy {
    /// Creates the board.
    pub fn new(kind: JyKind, cart: &mut CartData) -> MapperW2Jy {
        MapperW2Jy {
            core: JyCore::new(kind, cart),
        }
    }

    fn nt_read_impl(&self, cart: &CartData, addr: u16) -> u8 {
        let page = usize::from((addr >> 10) & 3);
        let offset = usize::from(addr & 0x3FF);
        if self.core.nt_rom[page] {
            let bank = self.core.nt_rom_bank[page] as usize;
            return cart.chr.get(bank * 1024 + offset).copied().unwrap_or(0);
        }
        let index = self.core.nt_page(page) * 0x400 + offset;
        self.core.nt_ram.get(index).copied().unwrap_or(0)
    }
}

impl Mapper for MapperW2Jy {
    fn irq_line(&self) -> bool {
        self.core.asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        self.core.irq_control & 0x03 == 0x00
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn clear_irq_line(&mut self) {
        self.core.asserted = false;
    }

    fn set_dip_switch(&mut self, _cart: &mut CartData, value: u8) -> bool {
        self.core.dip = value;
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.nt_ram.fill(0);
        self.core.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.reset();
        // JY-088 runs its menu from RAM with the last 8 KiB window
        // pointing at an empty page. Expose the menu's $FF00 vector again.
        if cart.mapper_number == 281 && cart.rom_crc32 == 0xE7D7_FA3C {
            self.core.mode[0] = 0;
            self.core.mode[3] = 0;
        }
        self.core.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x8000..=0x87FF => {
                self.core.prg[usize::from(addr & 3)] = value;
                self.core.sync(cart);
            }
            0x9000..=0x97FF => {
                let index = usize::from(addr & 7);
                self.core.chr[index] = (self.core.chr[index] & 0xFF00) | u16::from(value);
                self.core.sync(cart);
            }
            0xA000..=0xA7FF => {
                let index = usize::from(addr & 7);
                self.core.chr[index] =
                    (self.core.chr[index] & 0x00FF) | (u16::from(value) << 8);
                self.core.sync(cart);
            }
            0xB000..=0xB7FF => {
                let index = usize::from(addr & 3);
                if addr & 4 == 0 {
                    self.core.nt[index] = (self.core.nt[index] & 0xFF00) | u16::from(value);
                } else {
                    self.core.nt[index] =
                        (self.core.nt[index] & 0x00FF) | (u16::from(value) << 8);
                }
                self.core.sync(cart);
            }
            0xC000..=0xCFFF => self.core.write_irq(addr, value),
            0xD000..=0xD7FF => {
                let index = usize::from(addr & 3);
                self.core.mode[index] = value;
                if !self.core.kind.allow_extended_mirroring() {
                    if index == 0 {
                        self.core.mode[0] &= !0x20;
                    } else if index == 1 {
                        self.core.mode[1] &= !0x08;
                    }
                }
                self.core.sync(cart);
            }
            _ => {}
        }
    }

    fn cpu_write_clock(&mut self) {
        if self.core.irq_control & 0x03 == 0x03 {
            self.core.clock_irq();
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.core.clock_irq();
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.core.read_alu_dip(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.core.write_alu(addr, value);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.core.read_low(cart, addr, ctx.open_bus)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.core.write_low(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        if !ctx.display_only {
            self.core.ppu_read_clock();
        }
        self.core.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !self.core.chr_writable || !cart.chr_is_ram || cart.chr.is_empty() {
            return;
        }
        let addr = addr & 0x1FFF;
        let page = self.core.chr1k[usize::from(addr >> 10)] as usize;
        let index = page * 1024 + usize::from(addr & 0x3FF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn ppu_clock(&mut self, cart: &mut CartData, addr_bus: u16, ctx: &PpuBusCtx) {
        self.core.ppu_clock(cart, addr_bus, ctx);
    }

    fn read_nt(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.ppu_read_clock();
        self.nt_read_impl(cart, addr)
    }

    fn peek_nt(&self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_read_impl(cart, addr)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        let page = usize::from((addr >> 10) & 3);
        if self.core.nt_rom[page] {
            return;
        }
        let index = self.core.nt_page(page) * 0x400 + usize::from(addr & 0x3FF);
        if let Some(slot) = self.core.nt_ram.get_mut(index) {
            *slot = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_sized_bytes(&self.core.nt_ram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.core.nt_ram = r.read_sized_bytes()?.to_vec();
        self.core.sync(cart);
        Ok(())
    }
}
