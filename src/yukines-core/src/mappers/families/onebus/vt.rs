//! Native OneBus banking and IRQ timing, based on h_OneBus.cpp.

use super::{ChrSrc, MapperOneBus, Mode296, OneBusKind, MIDX};
use crate::mappers::PpuBusCtx;
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::vt::{
    ppu_ext::{BK16EN, BKEXTEN, SP16EN, SPEXTEN},
    VtChrAccess, VtRegFile,
};

impl MapperOneBus {
    pub(super) fn reset_native(&mut self, cart: &mut CartData, regs: &mut VtRegFile, hard: bool) {
        regs.reg2000.fill(0);
        if hard {
            regs.reg4100.fill(0);
        }
        regs.reg2000[0x12..=0x17].copy_from_slice(&[4, 5, 6, 7, 0, 2]);
        regs.reg4100[0] = 0;
        regs.reg4100[1] = 0;
        regs.reg4100[5] = 0;
        regs.reg4100[7..=0x0B].copy_from_slice(&[0, 1, 0xFE, 0, 0]);
        regs.reg4100[0x0F] = 0xFF;
        regs.reg4100[0x60..=0x61].fill(0);
        if cart.console_kind == crate::rom::ConsoleKind::Vt369 {
            regs.reg4100[0x62] = 0;
        }
        match self.kind {
            OneBusKind::M408 if self.uses_408_gpio_pair() => regs.reg4100[0x38..=0x39].fill(0),
            OneBusKind::M496 => regs.reg4100[0x42] = 0,
            OneBusKind::M270 => regs.reg4100[0x2C] = 0,
            OneBusKind::M296 => {
                regs.reg4100[0x1D] = 0;
                regs.reg4100[0x2C] = 0;
                regs.reg4100[0x2E] = 0;
            }
            OneBusKind::M425 => regs.reg4100[0xE6] = 0,
            OneBusKind::M423 => regs.reg4100[0x50] = 0,
            OneBusKind::M424 => regs.reg4100[0x1E] = 0,
            _ => {}
        }
        regs.update_relative8k();
        self.pa12_filter = 0;
        self.sync_native(cart, regs);
    }

    pub(super) fn sync_native(&mut self, cart: &mut CartData, regs: &mut VtRegFile) {
        if let Some(board) = self.mapper296.as_deref_mut() {
            board.sync_registers(regs);
        }
        let cpu = &regs.reg4100;
        let ppu = &regs.reg2000;
        let (prg_mask, prg_outer, chr_mask, chr_outer) = match self.kind {
            OneBusKind::M408 if self.uses_408_gpio_pair() => {
                let outer = Self::outer_408_gpio_pair(cpu[0x39]);
                (0x07FF, outer << 11, 0x3FFF, outer << 14)
            }
            OneBusKind::M256
            | OneBusKind::M407
            | OneBusKind::M408
            | OneBusKind::M419
            | OneBusKind::M426
            | OneBusKind::M427 => (0x0FFF, 0, 0x7FFF, 0),
            OneBusKind::M496 => {
                let outer = u32::from(cpu[0x42]);
                (0x07ff, outer << 11, 0x3fff, outer << 14)
            }
            OneBusKind::M270 => {
                let pins = cpu[0x2C];
                let outer = match self.submapper {
                    1 => u32::from(pins & 2 != 0),
                    2 => u32::from(pins & 2 != 0) | (u32::from(pins & 1 != 0) << 1),
                    3 => u32::from(pins & 4 != 0),
                    _ => u32::from(pins & 6 != 0) | (u32::from(pins & 1 != 0) << 1),
                };
                (0x07FF, outer << 11, 0x3FFF, outer << 14)
            }
            OneBusKind::M296 => {
                let prg = (u32::from(cpu[0x2C] & 1) << 12)
                    | (u32::from(cpu[0x2C] & 4) << 11)
                    | (u32::from(cpu[0x2E] & 1) << 14);
                let chr = (u32::from(cpu[0x2C] & 2) << 14)
                    | (u32::from(cpu[0x2C] & 8) << 13)
                    | (u32::from(cpu[0x2E] & 1) << 17);
                (0x0FFF, prg, 0x7FFF, chr)
            }
            OneBusKind::M423 | OneBusKind::M424 | OneBusKind::M425 => {
                let index = match self.kind {
                    OneBusKind::M423 => 0x50,
                    OneBusKind::M424 => 0x1E,
                    _ => 0xE6,
                };
                let outer = u32::from(cpu[index]);
                (0x0FFF, outer << 12, 0x7FFF, outer << 15)
            }
            OneBusKind::M436 if self.submapper == 1 => {
                let outer = u32::from(cpu[0x1C] & 5 == 1);
                (0xF7FF, outer << 11, 0xBFFF, outer << 14)
            }
            OneBusKind::M436 => {
                let prg = (u32::from(cpu[0x0F] & 0x20 != 0) << 10)
                    | (u32::from(cpu[0] & 0x40 != 0) << 11);
                let chr =
                    (u32::from(cpu[0x0F] & 0x20 != 0) << 13) | (u32::from(cpu[0] & 4 != 0) << 14);
                (0xF3FF, prg, 0x9FFF, chr)
            }
        };

        self.native_chr_mask = chr_mask;
        self.native_chr_outer = chr_outer;
        let relative = self.native_relative8k(regs);
        let mask = match cpu[0x0B] & 7 {
            7 => 0xFF,
            mode => 0x3F >> mode,
        };
        let block = (u32::from(cpu[0] & 0xF0) << 4) | u32::from(cpu[0x0A] & !mask);
        let banks =
            if let Some([lo, hi]) = self.mapper296.as_deref().and_then(|board| board.prg16()) {
                [lo << 1, (lo << 1) | 1, hi << 1, (hi << 1) | 1]
            } else {
                let pq2 = if cpu[0x0B] & 0x40 != 0 { cpu[9] } else { 0xFE };
                let mut banks = [cpu[7], cpu[8], pq2, 0xFF];
                if cpu[5] & 0x40 != 0 {
                    banks.swap(0, 2);
                }
                banks.map(u32::from)
            };
        let prg_chip_mask = (self.prg_size.next_power_of_two() >> 13).max(1) as u32 - 1;
        let window = (block | (u32::from(cpu[0x12]) & u32::from(mask))) + relative;
        self.native_window_bank = ((window & prg_mask) | prg_outer) & prg_chip_mask;
        for (slot, bank) in banks.into_iter().enumerate() {
            let bank = (block | (bank & u32::from(mask))) + relative;
            self.prg_bank[slot] = ((bank & prg_mask) | prg_outer) & prg_chip_mask;
        }

        if (self.kind == OneBusKind::M270 && self.reg4242 & 1 != 0)
            || (self.kind == OneBusKind::M408 && cpu[0] == 0x6A)
            || (self.kind == OneBusKind::M296 && cpu[0x1D] & 4 != 0)
        {
            self.select_chr_ram();
        } else {
            let size = if self.separate_chr_rom {
                self.chr_src = ChrSrc::Rom;
                self.chr_rom_len
            } else {
                self.chr_src = ChrSrc::Prg;
                self.prg_size
            };
            self.chr_writable = false;
            let chr_chip_mask = (size.next_power_of_two() >> 10).max(1) as u32 - 1;
            let mask = 0xFF >> MIDX[usize::from(ppu[0x1A] & 7)];
            let block = (u32::from(cpu[0] & 0x0F) << 11)
                | (u32::from(ppu[0x18] & 0x70) << 4)
                | u32::from(ppu[0x1A] & !mask);
            let flip = usize::from(cpu[5] & 0x80 != 0) * 4;
            let banks = [
                ppu[0x16] & !1,
                ppu[0x16] | 1,
                ppu[0x17] & !1,
                ppu[0x17] | 1,
                ppu[0x12],
                ppu[0x13],
                ppu[0x14],
                ppu[0x15],
            ];
            for (slot, bank) in banks.into_iter().enumerate() {
                let bank = ((block | u32::from(bank & mask)) & chr_mask) | chr_outer;
                self.chr_page[slot ^ flip] = (bank + (relative << 3)) & chr_chip_mask;
            }
        }
        // Bit 1 selects a single screen at background fetch time in the PPU.
        cart.mirroring = if cpu[6] & 1 == 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
        if let Some(board) = self
            .mapper296
            .as_deref()
            .filter(|board| board.mode == Mode296::Mmc1)
        {
            board.mmc1.sync_mirror(cart);
        }
    }

    fn native_relative8k(&self, regs: &VtRegFile) -> u32 {
        if self.kind == OneBusKind::M296 {
            // h_OneBus only clocks this base on VT369. Mapper 296 is VT32.
            0
        } else {
            u32::from(regs.relative8k)
        }
    }

    pub(super) fn write_native(
        &mut self,
        cart: &mut CartData,
        addr: u16,
        mut value: u8,
        regs: &mut VtRegFile,
    ) {
        let addr = if addr >= 0x8000 {
            if let Some(board) = self.mapper296.as_deref_mut() {
                match board.mode {
                    Mode296::Mmc1 => {
                        if board.mmc1.write(0, addr, value) {
                            self.sync_native(cart, regs);
                        }
                        return;
                    }
                    Mode296::Unrom | Mode296::Cnrom => {
                        board.latch = value;
                        self.sync_native(cart, regs);
                        return;
                    }
                    Mode296::Mmc3 => {}
                }
            }
            if regs.reg4100[0x0B] & 8 != 0 {
                return;
            }
            match addr & 0xE001 {
                0x8000 => {
                    value = (value & 0xD8) | self.mmc3_mangle[usize::from(value & 7)];
                    0x4105
                }
                0x8001 => match regs.reg4100[5] & 7 {
                    pointer @ 0..=1 => 0x2016 + u16::from(pointer),
                    pointer @ 2..=5 => 0x2010 + u16::from(pointer),
                    pointer => 0x4101 + u16::from(pointer),
                },
                0xA000 => {
                    value &= 1;
                    0x4106
                }
                0xC000 => 0x4101,
                0xC001 => 0x4102,
                0xE000 => 0x4103,
                0xE001 => 0x4104,
                _ => return,
            }
        } else {
            match addr {
                0x2012..=0x2017 => 0x2012 + u16::from(self.ppu_mangle[usize::from(addr - 0x2012)]),
                0x4107..=0x410A => 0x4107 + u16::from(self.cpu_mangle[usize::from(addr - 0x4107)]),
                _ => addr,
            }
        };
        match addr {
            0x2008..=0x200F if self.kind == OneBusKind::M296 => {
                regs.reg2000[usize::from(addr & 0xFF)] = value;
            }
            0x2010..=0x20FF => regs.reg2000[usize::from(addr & 0xFF)] = value,
            0x4100..=0x41FF => {
                regs.reg4100[usize::from(addr & 0xFF)] = value;
                match addr {
                    0x4102 => self.irq_count = 0,
                    0x4103 => {
                        self.irq = false;
                        self.irq_a = false;
                    }
                    0x4104 => self.irq_a = true,
                    0x4160 | 0x4161 => regs.update_relative8k(),
                    _ => {}
                }
            }
            0x4242 if self.kind == OneBusKind::M270 => self.reg4242 = value,
            _ => return,
        }
        self.sync_native(cart, regs);
    }

    pub(super) fn read_extended_chr(
        &self,
        cart: &CartData,
        addr: u16,
        ctx: &PpuBusCtx,
        regs: &VtRegFile,
    ) -> u8 {
        let ppu = &regs.reg2000;
        let mode = ppu[0x10];
        let (planes, extended) = match ctx.vt_access {
            VtChrAccess::Cpu2007 => (BK16EN | SP16EN, BKEXTEN | SPEXTEN),
            VtChrAccess::Bg => (BK16EN, BKEXTEN),
            VtChrAccess::Sprite => (SP16EN, SPEXTEN),
        };
        let split = u32::from(mode & planes != 0);
        let flip = usize::from(regs.reg4100[5] & 0x80 != 0) * 4;
        let slot = usize::from((addr >> 10) & 7) ^ flip;
        let banks = [
            ppu[0x16] & !1,
            ppu[0x16] | 1,
            ppu[0x17] & !1,
            ppu[0x17] | 1,
            ppu[0x12],
            ppu[0x13],
            ppu[0x14],
            ppu[0x15],
        ];
        let mask = 0xFF >> MIDX[usize::from(ppu[0x1A] & 7)];
        let bank = u32::from((banks[slot] & mask) | (ppu[0x1A] & !mask));
        let inner = if mode & extended != 0 {
            (bank << 3) | u32::from(ctx.vt_eva & 7)
        } else {
            bank | (u32::from(ppu[0x18] & 0x70) << 4)
        };
        let bank = inner | (u32::from(regs.reg4100[0] & 15) << 11);
        let page = (bank & (self.native_chr_mask >> split)) | (self.native_chr_outer >> split);
        let relative = self.native_relative8k(regs) << (3 - split);
        let offset = (((page + relative) << 10) | u32::from(addr & 0x3FF)) as usize;
        // Reverse the chrLow/High or chrLow16/High16 deinterleave on demand.
        // All views of the writable Mapper 407 chip see the same byte immediately.
        let raw = if split == 0 {
            offset
        } else if ctx.vt_v16b_en {
            (offset << 1) | usize::from(ctx.vt_plane_hi)
        } else {
            ((offset & !15) << 1) | (usize::from(ctx.vt_plane_hi) << 4) | (offset & 15)
        };
        let data = self.chr_data(cart);
        data.get(raw & (data.len().next_power_of_two() - 1))
            .copied()
            .unwrap_or(0xFF)
    }

    pub(super) fn clock_native(
        &mut self,
        cart: &CartData,
        addr: u16,
        ctx: &PpuBusCtx,
        regs: &VtRegFile,
    ) {
        let scanline = if ctx.is_pre_render_line {
            -1
        } else {
            ctx.scanline
        };
        let vt369 = cart.console_kind == crate::rom::ConsoleKind::Vt369;
        if vt369
            && ((regs.reg4100[0x1C] & 0x80 != 0 && scanline <= 0)
                || (regs.reg4100[0x1C] & 0x20 != 0 && scanline == 0))
        {
            return;
        }
        let target_dot = if vt369 { 240 } else { 256 };
        let clock = if regs.reg4100[0x0B] & 0x80 != 0 || regs.reg2000[0x10] & BK16EN != 0 {
            scanline < 242 && ctx.dot == target_dot
        } else if addr & 0x1000 != 0 {
            let rising = self.pa12_filter == 0;
            self.pa12_filter = 3;
            rising
        } else {
            false
        };
        if clock {
            self.irq_count = if self.irq_count == 0 {
                regs.reg4100[1]
            } else {
                self.irq_count - 1
            };
            self.irq |= self.irq_count == 0 && self.irq_a && ctx.render_enabled && (scanline < 240);
        }
    }
}
