//! Mapper 411 — A88S-1 (`boards/411.c`).
//!
//! Legacy `GenMMC3_*` board with three outer registers: two of them are
//! written through `$5000-$5FFF` (`EXPREGS[0]`/`[1]`, `A0` selects, `A11` must
//! be set unless submapper 2 widens the decode) and the third (`EXPREGS[2]`) is
//! the DIP value read back from the same window. The reset button only bumps
//! that DIP value; the MMC3 register file and the window map survive.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 411.
pub struct Mapper411 {
    mmc3: Nes2Mmc3Core,
    /// Cartridge submapper (1 = 128 KiB CHR layout, 2 = wide `$5000` decode).
    submapper: u8,
    /// `EXPREGS[0]`: PRG mode bits and the CHR bank bit 8.
    exp0: u8,
    /// `EXPREGS[1]`: CHR/PRG bank masks and OR bits.
    exp1: u8,
    /// `EXPREGS[2]`: DIP value read back from `$5000-$5FFF`.
    exp2: u8,
}

impl Mapper411 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper411 {
        let mut board = Mapper411 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            submapper: cart.submapper,
            exp0: 0,
            exp1: 3,
            exp2: 0,
        };
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        self.exp1 = 3;
        self.exp2 = 0;
        self.mmc3.reset_regs();
        self.sync(cart);
    }

    /// `411.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp0 = self.exp0;
        let exp1 = self.exp1;
        let chr_and = if (exp1 & 0x02) != 0 { 0xFF } else { 0x7F };
        let chr_or = if self.submapper == 1 {
            (i32::from(exp1) << 5) & 0x080 | (i32::from(exp1) << 2) & 0x100
        } else {
            (i32::from(exp1) << 5) & 0x080
                | (i32::from(exp0) << 4) & 0x100
                | (i32::from(exp1) << 2) & 0x200
        };
        for slot in 0..8u8 {
            let bank = (self.mmc3.chr_bank(slot) & chr_and) | (chr_or & !chr_and);
            self.mmc3.chr1k[usize::from(slot)] = ChrSrc::Chip(bank);
        }
        let prg_or = (i32::from(exp1) << 1) & 0x10 | (i32::from(exp1) >> 1) & 0x60;
        let prg_and = if self.submapper == 2 {
            if (exp1 & 0x01) != 0 {
                0x1F
            } else {
                0x0F
            }
        } else if (exp1 & 0x02) != 0 {
            0x1F
        } else {
            0x0F
        };
        if (exp0 & 0x40) != 0 {
            let bank = i32::from(exp0 & 5) | (i32::from(exp0) >> 2) & 2 | (prg_or >> 1);
            if (exp0 & 0x02) != 0 {
                self.mmc3.set_prg32(bank >> 1);
            } else {
                self.mmc3.set_prg16(0x8000, bank);
                self.mmc3.set_prg16(0xC000, bank);
            }
        } else {
            for slot in 0..4u8 {
                let bank = (self.mmc3.prg_bank(slot) & prg_and) | (prg_or & !prg_and);
                self.mmc3.prg8[usize::from(slot)] = bank;
            }
        }
        self.mmc3.sync_mirror(cart);
    }

    /// `$4020-$5FFF` read: the DIP value answers inside `$5000-$5FFF`.
    fn read_exp(&self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x5000..0x6000).contains(&addr) {
            self.exp2
        } else {
            ctx.open_bus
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

    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (0x5000..0x6000).contains(&addr) && (self.submapper == 2 || (addr & 0x800) != 0) {
            if (addr & 1) == 0 {
                self.exp0 = value;
            } else {
                self.exp1 = value;
            }
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper411 {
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

    fn reset(&mut self, _cart: &mut CartData) {
        // `Mapper411_Reset` only bumps the DIP value.
        self.mmc3.irq_asserted = false;
        self.exp2 = self.exp2.wrapping_add(1);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.exp2 = value;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx);
        }
        if addr < 0x8000 {
            return 0;
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx);
        }
        if addr < 0x8000 {
            return 0;
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.write_exp(cart, addr, value);
            return;
        }
        if addr < 0x8000 {
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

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
        w.write_u8(self.exp2);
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
        self.exp2 = r.read_u8()?;
        Ok(())
    }
}
