//! `SSS-NROM-256`: the
//! FamicomBox service board.
//!
//! `$8000-$BFFF` is the first 16 KiB PRG bank and `$C000-$FFFF` the last one.
//! The board owns its own 16 KiB WRAM chip: three 2 KiB windows at
//! `$0800/$1000/$1800` (via the `handles_cpu_ram_window_2k` hook) plus the
//! second 8 KiB bank at `$6000`. `$5000-$5007` exposes the box status bits,
//! including the `$5000` read that latches register 0 to `$FF`.

use super::{chr_byte, prg_byte};
use crate::mappers::common::mmc3::bank_mask;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::EmuError;

/// `SSS-NROM-256` (FamicomBox service board).
#[derive(Clone, Debug)]
pub struct SssNrom256 {
    regs: [u8; 8],
    /// 16 KiB of board WRAM: three 2 KiB windows at `$0800/$1000/$1800` plus an
    /// 8 KiB bank at `$6000` (`setprg8r(0x10, $6000, 1)`).
    wram: Vec<u8>,
}

impl Default for SssNrom256 {
    fn default() -> Self {
        SssNrom256::new()
    }
}

impl SssNrom256 {
    /// Creates the board.
    pub fn new() -> SssNrom256 {
        SssNrom256 {
            regs: [0; 8],
            wram: vec![0u8; 16384],
        }
    }

    fn ram_index(addr: usize) -> usize {
        let window = addr & 0x1FFF;
        // `$0800/$1000/$1800` are three 2 KiB banks 0/1/2 of the WRAM chip.
        if window < 0x0800 {
            window
        } else {
            ((window - 0x0800) / 0x0800) * 0x0800 + (window & 0x07FF)
        }
    }

    fn read_ram(&self, addr: usize) -> u8 {
        self.wram.get(Self::ram_index(addr)).copied().unwrap_or(0)
    }

    /// `setprg16(0x8000, 0)` / `setprg16(0xC000, ~0)`.
    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        if addr < 0xC000 {
            prg_byte(cart, usize::from(addr) - 0x8000)
        } else {
            let banks = i32::max(1, cart.prg.len() as i32 / 16384);
            let bank = bank_mask(banks) as usize;
            prg_byte(cart, bank * 16384 + (usize::from(addr) - 0xC000))
        }
    }
}

impl Mapper for SssNrom256 {
    crate::mappers::private_ram!(wram);

    fn handles_cpu_ram_window_2k(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, _cart: &mut CartData) {
        self.regs = [0; 8];
        self.regs[7] = 0xFF;
    }

    fn reset(&mut self, _cart: &mut CartData) {
        // `SSSNROMReset`: only the exception registers are cleared.
        for reg in &mut self.regs[1..=6] {
            *reg = 0;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            let index = usize::from(addr & 0x1FFF);
            if (0x0800..=0x1FFF).contains(&addr) {
                return self.read_ram(index);
            }
            return cart.wram.get(index).copied().unwrap_or(0);
        }
        self.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        // `SSSNROMWrite` is empty.
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // `setprg8r(0x10, 0x6000, 1)`: the second 8 KiB WRAM bank.
        self.wram
            .get(0x2000 + usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let index = 0x2000 + usize::from(addr & 0x1FFF);
        if index < self.wram.len() {
            self.wram[index] = value;
        }
    }

    fn cpu_read_ram_window(&mut self, _cart: &CartData, addr: u16) -> u8 {
        self.read_ram(usize::from(addr & 0x1FFF))
    }

    fn cpu_write_ram_window(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        let index = Self::ram_index(usize::from(addr & 0x1FFF));
        if index < self.wram.len() {
            self.wram[index] = value;
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        match addr & 7 {
            0 => 0xFF,
            2 => 0xC0,
            7 => 0x22,
            _ => 0,
        }
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr & 7 == 0 {
            self.regs[0] = 0xFF;
        }
        self.peek_cpu_exp(cart, addr, ctx)
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_byte(cart, usize::from(addr & 0x1FFF))
    }

    fn ppu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &PpuBusCtx) {}

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        w.write_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> Result<(), EmuError> {
        r.read_into(&mut self.regs)?;
        r.read_into(&mut self.wram)?;
        Ok(())
    }
}
