//! iNES mapper 34: NINA-001 (submapper 1, three CHR latches) and BNROM
//! (submapper 2, 32 KiB PRG latch).
//!
//! Split out of `mappers/basic.rs`; behaviour and save-state layout are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::{CartData, RomQuirk};
use crate::savestate::{StateReader, StateWriter};

#[inline]
fn prg_at(cart: &CartData, index: usize) -> u8 {
    if cart.prg.is_empty() {
        0
    } else {
        cart.prg[index % cart.prg.len()]
    }
}

#[inline]
fn chr_at(cart: &CartData, index: usize) -> u8 {
    if cart.chr.is_empty() {
        0
    } else {
        cart.chr[index % cart.chr.len()]
    }
}

#[inline]
fn chr_set(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && !cart.chr.is_empty() {
        let len = cart.chr.len();
        cart.chr[index % len] = value;
    }
}

/// Mapper 34: NINA-001 (submapper 1) / BNROM (submapper 2).
pub struct Mapper034 {
    regs: [i32; 3],
    nina: bool,
    nesticle: bool,
}

impl Mapper034 {
    pub fn new(cart: &CartData) -> Self {
        let nina = cart.submapper == 1 || (cart.submapper != 2 && !cart.chr_is_ram);
        Mapper034 {
            regs: [0, 0, 1],
            nina,
            // Old Nesticle-format dumps carry the bootstrap as a trainer but use
            // both NINA's $7FFD-$7FFF CHR registers and BNROM's $8000 PRG latch.
            nesticle: cart.trainer,
        }
    }
}

impl Mapper for Mapper034 {
    fn reset(&mut self, cart: &mut CartData) {
        // The two-game educational menu installs its RAM trampoline from
        // bank zero. The other banks' reset vectors assume it is installed.
        if cart.quirk == RomQuirk::ResetToFirstPrg {
            self.regs[0] = 0;
        }
    }

    fn wram_enabled(&self) -> bool {
        false
    }
    fn power_on(&mut self, _cart: &mut CartData) {
        self.regs[0] = 0;
        self.regs[1] = 0;
        self.regs[2] = 1;
    }
    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = (cart.prg.len() / 32768).max(1) as i32;
        let bank = self.regs[0].rem_euclid(banks);
        prg_at(cart, (addr & 0x7FFF) as usize + bank as usize * 32768)
    }
    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = (cart.prg.len() / 32768).max(1) as i32;
        let bank = self.regs[0].rem_euclid(banks);
        prg_at(cart, (addr & 0x7FFF) as usize + bank as usize * 32768)
    }
    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, mut value: u8, ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            let len = cart.wram.len();
            if len > 0 {
                cart.wram[(addr & 0x1FFF) as usize % len] = value;
            }
            return;
        }
        if self.nina {
            if self.nesticle {
                self.regs[0] = value as i32;
            }
            return;
        }
        value &= self.cpu_read(cart, addr, ctx); // BNROM bus conflict
        self.regs[0] = value as i32;
    }
    // no read handler for $7FFD-$7FFF in NINA mode -> open bus
    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if !self.nina {
            return 0xFF;
        }
        if addr < 0x7FFD {
            let len = cart.wram.len();
            return if len > 0 {
                cart.wram[(addr & 0x1FFF) as usize % len]
            } else {
                0
            };
        }
        ctx.open_bus
    }
    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !self.nina {
            return;
        }
        if addr < 0x7FFD {
            let len = cart.wram.len();
            if len > 0 {
                cart.wram[(addr & 0x1FFF) as usize % len] = value;
            }
        } else {
            self.regs[(addr - 0x7FFD) as usize] = value as i32;
        }
    }
    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if !self.nina {
            return chr_at(cart, (addr & 0x1FFF) as usize);
        }
        let banks = (cart.chr.len() / 4096).max(1) as i32;
        let bank = self.regs[1 + (addr >> 12) as usize].rem_euclid(banks);
        chr_at(cart, (bank as usize * 4096) | (addr & 0x0FFF) as usize)
    }
    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        if !self.nina {
            chr_set(cart, (addr & 0x1FFF) as usize, val);
            return;
        }
        let banks = (cart.chr.len() / 4096).max(1) as i32;
        let bank = self.regs[1 + (addr >> 12) as usize].rem_euclid(banks);
        chr_set(
            cart,
            (bank as usize * 4096) | (addr & 0x0FFF) as usize,
            val,
        );
    }
    fn save_state(&self, w: &mut StateWriter) {
        for value in self.regs {
            w.write_i32(value);
        }
    }
    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        for i in 0..3 {
            self.regs[i] = r.read_i32()?;
        }
        Ok(())
    }
}
