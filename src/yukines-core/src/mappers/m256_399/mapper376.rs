//! Mapper 376 — YY841155C (`boards/376.c`).
//!
//! Legacy `GenMMC3_*` board whose outer registers live at `$6000`/`$6001`
//! (`EXPREGS[0]`/`[1]`), and whose `$6000-$7FFF` reads always return the last
//! byte written to `$6003` (`EXPREGS[2]`, which doubles as the DIP value the
//! reset button increments). `EXPREGS[0]` bit 7 swaps the MMC3 PRG windows for
//! fixed 16/32 KiB banks built from `EXPREGS[0..1]`.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 376.
pub struct Mapper376 {
    mmc3: Nes2Mmc3Core,
    /// `EXPREGS[0]` (`$6000`): PRG/CHR outer bank bits and the mode flags.
    exp0: u8,
    /// `EXPREGS[1]` (`$6001`): the upper CHR/PRG bank bit.
    exp1: u8,
    /// `EXPREGS[2]`: `$6000-$7FFF` readback and the reset-incremented DIP.
    exp2: u8,
    /// The 1 KiB WRAM chip `GenMMC3_Init` installs; the `$6000-$7FFF` window
    /// is taken over by `EXPREGS[2]`, so no access ever reaches it.
    wram: Vec<u8>,
}

impl Mapper376 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper376 {
        let mut board = Mapper376 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            exp0: 0,
            exp1: 0,
            exp2: 0,
            wram: vec![0u8; 1024],
        };
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        self.exp1 = 0;
        self.exp2 = 0;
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

    /// `376.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp0 = self.exp0;
        let exp1 = self.exp1;
        let chr_base =
            if (exp0 & 0x40) != 0 { 0x080 } else { 0 } | if (exp1 & 0x01) != 0 { 0x100 } else { 0 };
        for slot in 0..8u8 {
            let bank = self.mmc3.chr_bank(slot) & 0x7F;
            self.mmc3.chr1k[usize::from(slot)] = ChrSrc::Chip(chr_base | bank);
        }
        let base = i32::from(exp0 & 0x07)
            | if (exp0 & 0x40) != 0 { 0x08 } else { 0 }
            | if (exp1 & 0x01) != 0 { 0x10 } else { 0 };
        if (exp0 & 0x80) != 0 {
            if (exp0 & 0x20) != 0 {
                self.mmc3.set_prg32(base >> 1);
            } else {
                self.mmc3.set_prg16(0x8000, base);
                self.mmc3.set_prg16(0xC000, base);
            }
        } else {
            for slot in 0..4u8 {
                let bank = (self.mmc3.prg_bank(slot) & 0x0F) | (base << 1);
                self.mmc3.prg8[usize::from(slot)] = bank;
            }
        }
        self.mmc3.sync_mirror(cart);
    }

    fn read_low(&self, _addr: u16) -> u8 {
        self.exp2
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (addr & 1) == 0 {
            self.exp0 = value;
        } else {
            self.exp1 = value;
        }
        self.sync(cart);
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

impl Mapper for Mapper376 {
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
        self.exp0 = 0;
        self.exp1 = 0;
        self.exp2 = self.exp2.wrapping_add(1);
        self.reset_regs();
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
            return self.read_low(addr);
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(addr);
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
        self.read_low(addr)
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
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        Ok(())
    }
}
