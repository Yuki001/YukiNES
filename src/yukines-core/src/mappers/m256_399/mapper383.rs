//! Mapper 383 — YY840708C (`boards/383.c`).
//!
//! Legacy `GenMMC3_*` board whose outer register is hidden in the PRG address
//! bus: any `$8000-$FFFF` write with `A8`/`A9` set latches `EXPREGS[0]` (A15)
//! and `EXPREGS[2]` (`A4`/`A5`) from the address. In mode 0 the PRG A16 line
//! comes from a *read hook* that re-samples MMC3 registers 6/7 bit 3 on every
//! `$8000-$BFFF` fetch, which is why `read_rom` re-runs the window fix-up.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, LowMap, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 383.
pub struct Mapper383 {
    mmc3: Nes2Mmc3Core,
    /// `EXPREGS[0]`: PRG A15 taken from the write address.
    exp0: u8,
    /// `EXPREGS[1]`: PRG A16, re-sampled from MMC3 register 6/7 bit 3 on reads.
    exp1: u8,
    /// `EXPREGS[2]`: `A4`/`A5` of the last write (`0x00` or `0x30`).
    exp2: u8,
    /// Board WRAM chip (`$6000-$7FFF`, 8 KiB).
    wram: Vec<u8>,
}

impl Mapper383 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper383 {
        let mut board = Mapper383 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            exp0: 0,
            exp1: 0,
            exp2: 0,
            wram: vec![0u8; 8192],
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

    /// `383.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        self.sync_windows();
        self.mmc3.sync_mirror(cart);
    }

    /// `FixMMC3PRG`/`FixMMC3CHR` of `383.c` (the read hook re-runs only these).
    fn sync_windows(&mut self) {
        let a15 = i32::from(self.exp0);
        let a16 = i32::from(self.exp1);
        let a17a18 = i32::from(self.exp2);
        self.mmc3.low = LowMap::Nothing;
        match self.exp2 {
            0x00 => {
                for slot in 0..4u8 {
                    let value = self.mmc3.prg_bank(slot);
                    let mask = if a16 != 0 { 0x07 } else { 0x03 };
                    let bank = (value & mask) | if a16 != 0 { 0 } else { a15 } | a16 | a17a18;
                    self.mmc3.prg8[usize::from(slot)] = bank;
                }
            }
            0x30 => {
                for slot in 0..4u8 {
                    let addr = 0x8000u16 | (u16::from(slot) << 13);
                    let value = self.mmc3.prg_bank(slot);
                    self.mmc3.set_prg8(addr ^ 0x4000, (value & 0x0F) | a17a18);
                    if addr == 0xE000 {
                        self.mmc3.set_prg8(addr ^ 0x8000, (value & 0x0B) | a17a18);
                    }
                }
            }
            _ => {
                for slot in 0..4u8 {
                    let value = self.mmc3.prg_bank(slot);
                    self.mmc3.prg8[usize::from(slot)] = (value & 0x0F) | a17a18;
                }
            }
        }
        for slot in 0..8u8 {
            let bank = (self.mmc3.chr_bank(slot) & 0x7F) | (a17a18 << 3);
            self.mmc3.chr1k[usize::from(slot)] = ChrSrc::Chip(bank);
        }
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

    /// `$6000-$7FFF` read: mode `0x30` maps PRG ROM there, otherwise the WRAM
    /// chip answers.
    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        match self.mmc3.low {
            LowMap::Prg(bank) => cart.read_prg_bank(bank, 8192, usize::from(addr & 0x1FFF)),
            _ => self.wram_read(addr),
        }
    }

    /// `$8000-$BFFF` read hook: mode 0 re-samples PRG A16 from register 6/7.
    fn read_rom(&mut self, cart: &CartData, addr: u16) -> u8 {
        if addr < 0xC000 && self.exp2 == 0 {
            let index = usize::from(6 | ((addr >> 13) & 1));
            self.exp1 = self.mmc3.regs[index] & 0x08;
            self.sync_windows();
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn write_low(&mut self, addr: u16, value: u8) {
        self.wram_write(addr, value);
    }

    /// `$8000-$FFFF` write: A8/A9 latches the outer register, A14 selects the
    /// IRQ register file.
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (addr & 0x0100) != 0 {
            self.exp0 = ((addr >> 11) & 0x04) as u8;
            self.exp2 = (addr & 0x30) as u8;
            self.sync(cart);
        }
        if (addr & 0x4000) != 0 {
            self.mmc3.write_irq(addr, value);
        } else {
            self.mmc3.write_cmd(addr, value);
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper383 {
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
        self.exp0 = 0;
        self.exp1 = 0;
        self.exp2 = 0;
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
            return self.read_low(cart, addr);
        }
        self.read_rom(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        // The reference hook updates PRG A16 on a real read; `peek` must not,
        // so it returns the byte the current mapping produces.
        self.mmc3.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.write_low(addr, value);
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(addr, value);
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
