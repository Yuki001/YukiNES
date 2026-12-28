//! Mapper 372 — SFC-12 Rockman multicart (`boards/372.c`).
//!
//! Legacy `GenMMC3_*` board with six outer registers: `reg[0..3]` supply the
//! CHR/PRG OR masks, `reg[4]` is the rotating `$6000-$7FFF` write index and
//! `reg[5]` counts resets (it narrows the `$5000-$5FFF` read window). `reg[3]`
//! bit 6 moves the `$6000-$7FFF` write window onto a separate write-only 8 KiB
//! board RAM; `reg[2]` bit 5 replaces the CHR windows with board CHR RAM.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 372.
pub struct Mapper372 {
    mmc3: Nes2Mmc3Core,
    /// `EXPREGS[0..6]`.
    exp: [u8; 6],
    /// Board-private 8 KiB CHR RAM (`setchr1r(0x10, ...)`).
    chr_ram: Vec<u8>,
    /// Page mask for `chr_ram` (`(len / 1024) - 1`).
    chr_ram_mask: i32,
    /// Write-only board RAM behind `$6000-$7FFF`.
    board_ram: Vec<u8>,
    /// The 8 KiB WRAM chip `GenMMC3_Init` installs. No window ever writes it,
    /// so `$6000-$7FFF` reads through it always return 0.
    wram: Vec<u8>,
}

impl Mapper372 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper372 {
        let chr_ram = vec![0u8; 8192];
        let chr_ram_mask = (chr_ram.len() / 1024) as i32 - 1;
        let mut board = Mapper372 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            exp: [0; 6],
            chr_ram,
            chr_ram_mask,
            board_ram: vec![0u8; 0x2000],
            wram: vec![0u8; 8192],
        };
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.exp = [0; 6];
        self.mmc3.reset_regs();
        self.sync(cart);
    }

    /// `MMC3RegReset` plus the `X6502_Reset` IRQ-latch clear. The `$A000` /
    /// `$A001` bytes survive a reset, exactly like the legacy core.
    fn reset_regs(&mut self) {
        let a000b = self.mmc3.a000b;
        let a001b = self.mmc3.a001b;
        self.mmc3.reset_regs();
        self.mmc3.a000b = a000b;
        self.mmc3.a001b = a001b;
    }

    /// `FixMMC3CHR` with the stock `GENCWRAP` (`stock_chr`).
    fn stock_chr(&mut self) {
        let base = if (self.mmc3.cmd & 0x80) != 0 {
            4usize
        } else {
            0
        };
        let reg = self.mmc3.regs;
        self.mmc3.chr1k[base] = ChrSrc::Chip(i32::from(reg[0] & !1));
        self.mmc3.chr1k[base ^ 1] = ChrSrc::Chip(i32::from(reg[0] | 1));
        self.mmc3.chr1k[base ^ 2] = ChrSrc::Chip(i32::from(reg[1] & !1));
        self.mmc3.chr1k[base ^ 3] = ChrSrc::Chip(i32::from(reg[1] | 1));
        self.mmc3.chr1k[base ^ 4] = ChrSrc::Chip(i32::from(reg[2]));
        self.mmc3.chr1k[base ^ 5] = ChrSrc::Chip(i32::from(reg[3]));
        self.mmc3.chr1k[base ^ 6] = ChrSrc::Chip(i32::from(reg[4]));
        self.mmc3.chr1k[base ^ 7] = ChrSrc::Chip(i32::from(reg[5]));
    }

    /// `372.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp0 = i32::from(self.exp[0]);
        let exp1 = i32::from(self.exp[1]);
        let exp2 = self.exp[2];
        let exp3 = self.exp[3];
        if self.mmc3.chr_writable {
            self.stock_chr();
        } else {
            for slot in 0..8u8 {
                let bank = self.mmc3.chr_bank(slot);
                let mut nv = bank;
                if (exp2 & 8) != 0 {
                    nv &= (1 << ((exp2 & 7) + 1)) - 1;
                } else if exp2 != 0 {
                    nv = 0;
                }
                nv |= exp0 | ((i32::from(exp2) & 0xF0) << 4);
                let index = usize::from(slot);
                if (exp2 & 0x20) != 0 {
                    self.mmc3.chr1k[index] = ChrSrc::Ram(bank & self.chr_ram_mask);
                } else {
                    self.mmc3.chr1k[index] = ChrSrc::Chip(nv);
                }
            }
        }
        let prg_and = i32::from(exp3 & 0x3F) ^ 0x3F;
        let chr_ram_bonus = if self.mmc3.chr_writable {
            (i32::from(exp2) & 0x40) << 2
        } else {
            0
        };
        for slot in 0..4u8 {
            let index = usize::from(slot);
            let mut mv = self.mmc3.prg_bank(slot) & prg_and;
            mv |= exp1 | chr_ram_bonus;
            self.mmc3.prg8[index] = mv;
        }
        self.mmc3.sync_mirror(cart);
    }

    /// `$4020-$5FFF` read: `EXPREGS[5]` narrows the window that floats.
    fn read_exp(&self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x5000..0x6000).contains(&addr) {
            let base = 1u32 << (u32::from(self.exp[5]) + 4);
            let mask = base | (base - 1);
            if u32::from(addr) & mask != 0 {
                ctx.open_bus | 1
            } else {
                ctx.open_bus
            }
        } else {
            ctx.open_bus
        }
    }

    fn wram_read(&self, addr: u16) -> u8 {
        if self.wram.is_empty() {
            return 0;
        }
        let index = usize::from(addr & 0x1FFF) % self.wram.len();
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn read_low(&self, _cart: &CartData, addr: u16) -> u8 {
        // `low_prg` is never programmed on this board, so `$6000-$7FFF` always
        // reads the (all-zero) WRAM chip.
        self.wram_read(addr)
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (self.exp[3] & 0x40) != 0 {
            let index = usize::from(addr.wrapping_sub(0x6000) & 0x1FFF);
            if let Some(cell) = self.board_ram.get_mut(index) {
                *cell = value;
            }
            return;
        }
        let index = usize::from(self.exp[4] & 3);
        self.exp[index] = value;
        self.exp[4] = (self.exp[4] + 1) & 3;
        self.sync(cart);
    }

    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr >= 0x5000 {
            self.write_low(cart, addr, value);
        }
    }

    /// `$8000-$FFFF` write (`MMC3_writeReg` of `boards/mmc3.c`).
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr < 0xC000 {
            self.mmc3.write_cmd(addr, value);
            self.sync(cart);
        } else {
            self.mmc3.write_irq(addr, value);
        }
    }
}

impl Mapper for Mapper372 {
    crate::mappers::private_ram!(aux_chr_ram);

    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.mmc3.irq_asserted = false;
        self.exp[..5].fill(0);
        self.exp[5] = (self.exp[5] + 1) & 7;
        self.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx);
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx);
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.write_exp(cart, addr, value);
            return;
        }
        if addr < 0x8000 {
            self.write_low(cart, addr, value);
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, value);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.mmc3.read_chr(cart, &self.chr_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.mmc3.write_chr(cart, &mut self.chr_ram, addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if !ctx.rendered_hblank() {
            return;
        }
        self.mmc3.clock_irq_counter();
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save(w);
        w.write_bytes(&self.exp);
        w.write_sized_bytes(&self.chr_ram);
        w.write_i32(self.chr_ram_mask);
        w.write_sized_bytes(&self.board_ram);
        w.write_sized_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        r.read_into(&mut self.exp)?;
        let chr_ram = r.read_sized_bytes()?.to_vec();
        if !self.chr_ram.is_empty() {
            self.chr_ram = chr_ram;
        }
        self.chr_ram_mask = r.read_i32()?;
        let board_ram = r.read_sized_bytes()?.to_vec();
        if !self.board_ram.is_empty() {
            self.board_ram = board_ram;
        }
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        Ok(())
    }
}
