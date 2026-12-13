//! Mapper 401 — BMC Super 19-in-1 (`boards/401.c`).
//!
//! Legacy `GenMMC3_*` multicart board. `$6000-$7FFF` writes land in a rotating
//! four-entry outer register file (`EXPREGS[0..4]`, `EXPREGS[4]` being the
//! index) unless `EXPREGS[3]` bit 6 turns the window into plain WRAM. Bits 1-2
//! of the DIP field (`pad2`) select whether the PRG bank bits come from
//! `EXPREGS[1]` or `EXPREGS[2]`, and when DIP bit 0 is set together with
//! `EXPREGS[1]` bit 7 the PRG window floats.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 401.
pub struct Mapper401 {
    mmc3: Nes2Mmc3Core,
    /// `EXPREGS[0]`: CHR bank bits 0-7.
    exp0: u8,
    /// `EXPREGS[1]`: PRG bank bits 0-6 (or the floating-window flag in bit 7).
    exp1: u8,
    /// `EXPREGS[2]`: CHR bank bits 8-11 and the DIP-selected PRG bits.
    exp2: u8,
    /// `EXPREGS[3]`: PRG bank mask, plus the `$6000` WRAM-enable bit 6.
    exp3: u8,
    /// `EXPREGS[4]`: rotating `$6000-$7FFF` register index.
    exp4: u8,
    /// `pad2`: the DIP value (`0..=7`), incremented by the reset button.
    pad2: u8,
    /// Board WRAM chip (8 KiB).
    wram: Vec<u8>,
}

impl Mapper401 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper401 {
        let mut board = Mapper401 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            exp0: 0,
            exp1: 0,
            exp2: 0x0F,
            exp3: 0,
            exp4: 0,
            pad2: 7,
            wram: vec![0u8; 8192],
        };
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        self.exp1 = 0;
        self.exp2 = 0x0F;
        self.exp3 = 0;
        self.exp4 = 0;
        self.pad2 = 7;
        self.mmc3.reset_regs();
        self.sync(cart);
    }

    /// `MMC3RegReset` plus the `X6502_Reset` IRQ-latch clear. `$A000`/`$A001`
    /// survive a reset.
    fn reset_regs(&mut self) {
        let a000b = self.mmc3.a000b;
        let a001b = self.mmc3.a001b;
        self.mmc3.reset_regs();
        self.mmc3.a000b = a000b;
        self.mmc3.a001b = a001b;
    }

    /// `401.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp0 = self.exp0;
        let exp1 = self.exp1;
        let exp2 = self.exp2;
        let exp3 = self.exp3;
        let chr_mask = 0xFFusize >> ((!exp2) & 0x0F);
        let chr_bank = i32::from(exp0) | ((i32::from(exp2) << 4) & 0xF00);
        for slot in 0..8u8 {
            let bank = (self.mmc3.chr_bank(slot) & chr_mask as i32) | chr_bank;
            self.mmc3.chr1k[usize::from(slot)] = ChrSrc::Chip(bank);
        }
        if (self.pad2 & 1) != 0 && (exp1 & 0x80) != 0 {
            // The board holds its previous PRG windows (reads float).
        } else {
            let mask = i32::from(!exp3) & 0x1F;
            let dip = self.pad2;
            let bank = i32::from(exp1 & 0x1F)
                | i32::from(exp2 & 0x80)
                | if (dip & 2) != 0 {
                    i32::from(exp2 & 0x20)
                } else {
                    i32::from(exp1 >> 1) & 0x20
                }
                | if (dip & 4) != 0 {
                    i32::from(exp2 & 0x40)
                } else {
                    (i32::from(exp1) << 1) & 0x40
                };
            for slot in 0..4u8 {
                let value = (self.mmc3.prg_bank(slot) & mask) | bank;
                self.mmc3.prg8[usize::from(slot)] = value;
            }
        }
        self.mmc3.sync_mirror(cart);
    }

    fn wram_read(&self, addr: u16) -> u8 {
        if self.wram.is_empty() {
            return 0;
        }
        let index = usize::from(addr & 0x1FFF) % self.wram.len();
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn wram_write(&mut self, addr: u16, value: u8) {
        if self.wram.is_empty() {
            return;
        }
        let index = usize::from(addr & 0x1FFF) % self.wram.len();
        if let Some(cell) = self.wram.get_mut(index) {
            *cell = value;
        }
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (self.exp3 & 0x40) == 0 {
            match self.exp4 & 3 {
                0 => self.exp0 = value,
                1 => self.exp1 = value,
                2 => self.exp2 = value,
                _ => self.exp3 = value,
            }
            self.exp4 = (self.exp4 + 1) & 3;
            self.sync(cart);
        }
        self.wram_write(addr, value);
    }

    /// The PRG window floats when DIP bit 0 and `EXPREGS[1]` bit 7 are set.
    fn prg_floats(&self) -> bool {
        (self.pad2 & 1) != 0 && (self.exp1 & 0x80) != 0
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

impl Mapper for Mapper401 {
    crate::mappers::private_ram!(wram);

    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.mmc3.irq_asserted = false;
        self.pad2 = (self.pad2 + 1) & 7;
        self.exp0 = 0;
        self.exp1 = 0;
        self.exp2 = 0x0F;
        self.exp3 = 0;
        self.exp4 = 0;
        self.reset_regs();
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad2 = value & 7;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.wram_read(addr);
        }
        if self.prg_floats() {
            return ctx.open_bus;
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.wram_read(addr);
        }
        if self.prg_floats() {
            return ctx.open_bus;
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.write_low(cart, addr, value);
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.wram_read(addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.mmc3.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.mmc3.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if !ctx.rendered_hblank() {
            return;
        }
        self.mmc3.clock_irq_counter();
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save(w);
        w.write_u8(self.exp0);
        w.write_u8(self.exp1);
        w.write_u8(self.exp2);
        w.write_u8(self.exp3);
        w.write_u8(self.exp4);
        w.write_u8(self.pad2);
        w.write_sized_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        self.exp0 = r.read_u8()?;
        self.exp1 = r.read_u8()?;
        self.exp2 = r.read_u8()?;
        self.exp3 = r.read_u8()?;
        self.exp4 = r.read_u8()?;
        self.pad2 = r.read_u8()?;
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        Ok(())
    }
}
