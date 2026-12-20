//! Legacy multicarts with a Sharp MMC3, and the four-screen TR1ROM.
//! The outer latch uses the MMC3 RAM write strobe, including its enable
//! and protect bits. Only the JY-014 starts with that strobe enabled.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct LegacyMmc3 {
    core: Nes2Mmc3Core,
    outer: u8,
    dip: u8,
    a12_filter: u8,
    extra: Vec<u8>,
}

impl LegacyMmc3 {
    pub fn new(cart: &mut CartData) -> Self {
        if cart.mapper_number == 745 && !cart.chr_is_ram {
            cart.chr = vec![0; 8192];
            cart.chr_rom_size = 0;
            cart.chr_ram_size = 8192;
            cart.chr_is_ram = true;
        }
        let mut board = Self {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            outer: 0,
            dip: cart.dip_switch,
            a12_filter: 0,
            extra: Vec::new(),
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let reg = i32::from(self.outer);
        let core = &mut self.core;
        match cart.mapper_number {
            745 => {
                let bank = (reg & 15) | ((reg >> 2) & 16);
                if reg & 0x80 != 0 {
                    core.sync_prg(0x1F, (reg >> 1) & 0x20);
                } else if reg & 0x20 != 0 {
                    core.set_prg32(bank >> 1);
                } else {
                    core.set_prg16(0x8000, bank);
                    core.set_prg16(0xC000, bank);
                }
                core.set_chr8(0);
            }
            747 => {
                let wide = reg & 0x10 != 0;
                let prg_mask = if wide { 0x1F } else { 0x0F };
                let chr_mask = if wide { 0xFF } else { 0x7F };
                if reg & 0x20 == 0 {
                    let pair = i32::from(reg & 6 != 0);
                    let page = reg & 0x1F;
                    core.set_prg16(0x8000, page & !pair);
                    core.set_prg16(0xC000, page | pair);
                } else {
                    core.sync_prg(prg_mask, (reg << 1) & 0x3E & !prg_mask);
                }
                core.sync_chr(chr_mask, (reg << 4) & 0x180 & !chr_mask);
            }
            750 => {
                let prg = ((reg << 2) & 0x20) | ((reg >> 2) & 0x10);
                let chr = (reg << 6) & 0x180;
                let prg_mask = if reg & 0x20 != 0 { 0xF } else { 0x1F };
                let chr_mask = if reg & 1 != 0 { 0xFF } else { 0x7F };
                core.sync_prg(prg_mask, prg & !prg_mask);
                core.sync_chr(chr_mask, chr & !chr_mask);
            }
            753 => {
                let prg = (reg << 4) & 0x30;
                if reg & 4 == 0 {
                    core.sync_prg(0x0F, prg);
                } else {
                    let mask = if reg & 2 != 0 { 1 } else { 3 };
                    let base = prg | (core.prg_bank(0) & 15 & !mask);
                    core.prg8 = std::array::from_fn(|i| base | (i as i32 & mask));
                }
                core.sync_chr(0xFF, (reg << 7) & 0x300);
            }
            755 => {
                let prg_mask = if reg & 4 != 0 { 15 } else { 31 };
                let chr_mask = if reg & 2 != 0 { 0x7F } else { 0xFF };
                let prg = ((reg << 4) & 0x10) | ((reg << 2) & 0x20) | ((reg << 1) & 0xC0);
                let chr = ((reg << 7) & 0x80) | ((reg << 4) & 0x700);
                core.sync_prg(prg_mask, prg & !prg_mask);
                core.sync_chr(chr_mask, chr & !chr_mask);
            }
            757 => {
                if reg == 8 {
                    // The even and odd windows retain independent R6/R7 values.
                    let lo = (core.prg_bank(0) & 0x0D) | 0x80;
                    let hi = (core.prg_bank(1) & 0x0D) | 0x80;
                    core.prg8 = [lo, hi, lo | 2, hi | 2];
                } else {
                    core.sync_prg(0x0F, reg << 4);
                }
                if reg == 0x0F {
                    Self::chr_pairs(core, [0, 1, 4, 7], 0x200);
                } else {
                    core.sync_chr(0x7F, (reg << 7) & 0x380);
                }
            }
            758 => {
                let base = (reg << 1) & 0x70;
                if reg & 2 != 0 {
                    Self::gnrom(core, base, (reg & 1) << 1);
                } else {
                    core.sync_prg(if reg & 0x20 != 0 { 31 } else { 15 }, base);
                }
                core.sync_chr(0xFF, (reg << 4) & 0x380);
            }
            760 => {
                core.sync_prg(0x3F, 0);
                core.sync_chr(0xFF, 0);
                core.set_mirror(cart, Mirroring::FourScreen);
                return;
            }
            765 => {
                if reg & 8 != 0 {
                    Self::gnrom(core, reg << 4, 2);
                } else {
                    core.sync_prg(0x0F, reg << 4);
                }
                if reg & 4 != 0 {
                    Self::chr_pairs(core, [0, 3, 4, 7], 0x300);
                } else {
                    core.sync_chr(if reg & 2 != 0 { 0xFF } else { 0x7F }, reg << 7);
                }
            }
            _ => unreachable!(),
        }
        core.sync_mirror(cart);
    }

    fn chr_pairs(core: &mut Nes2Mmc3Core, slots: [u8; 4], outer: i32) {
        for (pair, slot) in slots.into_iter().enumerate() {
            core.set_chr2((pair << 11) as u16, outer | core.chr_bank(slot));
        }
    }

    fn gnrom(core: &mut Nes2Mmc3Core, outer: i32, a14: i32) {
        // The C000 window retains R6 bit 0 even when the 8000 window grounds it.
        let page = outer | (core.prg_bank(0) & 15);
        let lo = page & !a14;
        let hi = page | a14;
        core.prg8 = [lo & !1, lo | 1, hi, hi | 1];
    }
}

impl Mapper for LegacyMmc3 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.core.reset_regs();
        self.dip = cart.dip_switch;
        self.a12_filter = 0;
        if cart.mapper_number == 760 {
            self.extra = cart.misc_rom[..cart.misc_rom.len().min(4096)].to_vec();
        }
        self.reset(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.outer = 0;
        self.core.irq_asserted = false;
        match cart.mapper_number {
            745 => {
                self.outer = 15;
                self.core.a001b |= 0x80;
            }
            747 | 753 | 755 => {
                self.core.reset_regs();
                self.a12_filter = 0;
            }
            _ => {}
        }
        self.sync(cart);
    }

    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn cpu_tick(&mut self, _: &mut CartData, _: &CpuBusCtx) {
        self.a12_filter = self.a12_filter.saturating_sub(1);
    }

    fn ppu_clock(&mut self, _: &mut CartData, addr: u16, _: &PpuBusCtx) {
        if addr & 0x1000 != 0 {
            if self.a12_filter == 0 {
                self.core.clock_irq_counter();
            }
            self.a12_filter = 3;
        }
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        if matches!(cart.mapper_number, 753 | 758) {
            self.dip = value;
            true
        } else {
            false
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.peek_cpu_exp(cart, addr, ctx);
        }
        if addr < 0x8000 {
            return self.peek_cpu_wram(cart, addr, ctx);
        }
        match cart.mapper_number {
            753 if self.outer & 6 == 2 => self.dip,
            758 if self.outer & 0x40 != 0 => self
                .core
                .read_prg(cart, (addr & !15) | u16::from(self.dip & 15)),
            _ => self.core.read_prg(cart, addr),
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        if addr >= 0x8000 && self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }

    fn has_exp_reads(&self) -> bool {
        !self.extra.is_empty()
    }

    fn peek_cpu_exp(&self, _: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.extra
            .get(usize::from(addr.wrapping_sub(0x5000)))
            .copied()
            .unwrap_or(ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, _: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        if let Some(byte) = self.extra.get_mut(usize::from(addr.wrapping_sub(0x5000))) {
            *byte = value;
        }
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if matches!(cart.mapper_number, 747 | 750 | 760) && self.core.asic_wram_readable() {
            cart.wram[usize::from(addr & 0x1FFF)]
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        if !self.core.asic_wram_writable() {
            return;
        }
        if matches!(cart.mapper_number, 747 | 750 | 760) {
            cart.wram[usize::from(addr & 0x1FFF)] = value;
        }
        self.outer = match cart.mapper_number {
            745 => value,
            747 if self.outer & 0x20 != 0 => return,
            750 if self.outer & 0x80 != 0 => return,
            750 => value | 0x80,
            760 => return,
            _ => addr as u8,
        };
        self.sync(cart);
    }

    fn ciram_index(&self, cart: &CartData, addr: u16) -> Option<usize> {
        if cart.mapper_number == 755 && self.outer & 0x80 != 0 {
            // TxSROM mode connects CHR A17 directly to CIRAM A10.
            let page = (self.core.chr_bank(((addr >> 10) & 3) as u8) >> 7) as usize;
            Some((page << 10) | usize::from(addr & 0x3FF))
        } else {
            Some(cart.mirroring.ciram_index(addr))
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.outer);
        w.write_u8(self.dip);
        w.write_u8(self.a12_filter);
        w.write_bytes(&self.extra);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.outer = r.read_u8()?;
        self.dip = r.read_u8()?;
        self.a12_filter = r.read_u8()?;
        r.read_into(&mut self.extra)?;
        self.sync(cart);
        Ok(())
    }
}
