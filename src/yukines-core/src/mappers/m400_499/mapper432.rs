//! Mapper 432 — Realtec 8090 (`boards/432.c`).
//!
//! `boards/asic_mmc3.c` board with two outer registers behind `$6000-$7FFF`
//! (selected by `A0`). `EXPREGS[1]` carries the PRG/CHR masks, the OR bits and
//! the window modes (bit 6 splits the four PRG windows into `reg[6]`/`reg[7]`
//! pairs, bit 5 the CHR windows); `EXPREGS[0]` bit 0 and `EXPREGS[1]` bit 7 gate
//! the DIP readback. Writes to `$6000-$7FFF` also stop working as soon as
//! `$A001` D6 is set, and submapper 3 additionally locks the window.
//!
//! The shared [`Nes2Mmc3Core`] in `MMC3_TYPE_SHARP` mode is the `asic_mmc3.c`
//! register file this board drives (Sharp IRQ revision, `$A000` mirroring byte,
//! `$A001` WRAM byte).

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 432.
pub struct Mapper432 {
    mmc3: Nes2Mmc3Core,
    /// Cartridge submapper; 1/3/4 select the alternate window layouts.
    submapper: u8,
    /// `EXPREGS[0]`: the DIP readback gate (bit 0).
    exp0: u8,
    /// `EXPREGS[1]`: PRG/CHR masks, OR bits and the window modes.
    exp1: u8,
    /// `pad`: DIP value returned on `$8000-$FFFF` reads.
    pad: u8,
}

impl Mapper432 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper432 {
        let mut board = Mapper432 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            submapper: cart.submapper,
            exp0: 0,
            exp1: 0,
            pad: 0,
        };
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        self.exp1 = 0;
        self.pad = 0;
        self.mmc3.reset_regs();
        self.sync(cart);
    }

    fn sync(&mut self, cart: &mut CartData) {
        let reg1 = self.exp1;
        let prg_and = if (reg1 & 0x02) != 0 { 0x0F } else { 0x1F };
        let chr_and = if (reg1 & 0x20) != 0 && self.submapper == 3 {
            0x1FF
        } else if (reg1 & 0x04) != 0 {
            0x7F
        } else {
            0xFF
        };
        let prg_or = ((i32::from(reg1) << 4) & 0x10) | ((i32::from(reg1) << 1) & 0x60);
        let chr_or = ((i32::from(reg1) << 7) & 0x80)
            | ((i32::from(reg1) << 5) & 0x100)
            | ((i32::from(reg1) << 4) & 0x200);
        for slot in 0..4u8 {
            let bank = (self.prg_bank_432(slot) & prg_and) | (prg_or & !prg_and);
            self.mmc3.prg8[usize::from(slot)] = bank;
        }
        for slot in 0..8u8 {
            let bank = (self.chr_bank_432(slot) & chr_and) | (chr_or & !chr_and);
            self.mmc3.chr1k[usize::from(slot)] = ChrSrc::Chip(bank);
        }
        self.mmc3.sync_mirror(cart);
    }

    /// Board PRG bank callback: `EXPREGS[1]` bit 6 mirrors the 8 KiB windows.
    fn prg_bank_432(&self, slot: u8) -> i32 {
        if (self.exp1 & 0x40) != 0 {
            let wide = if self.submapper == 2 { 0x20 } else { 0x80 };
            let mask = if (self.exp1 & wide) != 0 { 3 } else { 1 };
            (self.mmc3.prg_bank(slot & 1) & !mask) | i32::from(slot & mask as u8)
        } else {
            self.mmc3.prg_bank(slot)
        }
    }

    /// Board CHR bank callback: submapper 3 offers 2 KiB windows.
    fn chr_bank_432(&self, slot: u8) -> i32 {
        if (self.exp1 & 0x20) != 0 && self.submapper == 3 {
            (self.mmc3.chr_bank((slot & 6) | ((slot >> 1) & 1)) << 1) | i32::from(slot & 1)
        } else {
            self.mmc3.chr_bank(slot)
        }
    }

    /// `$6000-$7FFF` write: `$A001` D6 disables the register file, submapper 3
    /// bit 7 locks it.
    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.submapper == 3 && (self.exp1 & 0x80) != 0 {
            return;
        }
        if (self.mmc3.a001b & 0x40) == 0 {
            if (addr & 1) == 0 {
                self.exp0 = value;
            } else {
                self.exp1 = value;
            }
            self.sync(cart);
        }
    }

    fn read_rom(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match self.submapper {
            4 => {
                if (self.exp0 & 0x01) != 0 && (self.pad & 0x01) != 0 {
                    ctx.open_bus
                } else {
                    self.mmc3.read_prg(cart, addr)
                }
            }
            1 => {
                if (self.exp1 & 0x20) != 0 {
                    self.pad & 0x0F
                } else {
                    self.mmc3.read_prg(cart, addr)
                }
            }
            _ => {
                if (self.exp0 & 0x01) != 0 {
                    self.pad & 0x0F
                } else {
                    self.mmc3.read_prg(cart, addr)
                }
            }
        }
    }
}

impl Mapper for Mapper432 {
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
        self.pad = self.pad.wrapping_add(1);
        self.exp0 = 0;
        self.exp1 = 0;
        self.mmc3.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return 0;
        }
        self.read_rom(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return 0;
        }
        self.read_rom(cart, addr, ctx)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.write_low(cart, addr, value);
            return;
        }
        if self.mmc3.write_reg(addr, value) {
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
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
        w.write_u8(self.submapper);
        w.write_u8(self.exp0);
        w.write_u8(self.exp1);
        w.write_u8(self.pad);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        self.submapper = r.read_u8()?;
        self.exp0 = r.read_u8()?;
        self.exp1 = r.read_u8()?;
        self.pad = r.read_u8()?;
        Ok(())
    }
}
