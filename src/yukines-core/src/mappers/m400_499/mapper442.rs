//! Mapper 442 — Golden Key (`442.c`), the keyboard variant of the Dongda
//! `PEC-586` family.
//!
//! The eight-register `$5000-$7FFF` file selects a 32 KiB PRG bank from
//! `reg[0]` (`((reg[0] >> 1) & 0x20) | (reg[0] & 0x1F)`) and nothing else: CHR
//! is one fixed 8 KiB bank, the mirroring is whatever the container header
//! asked for, and `reg[0]` bit 7 drives the shared `PEC586Hack` background
//! fetch. Both power-on and the reset button clear the register file. Keyboard
//! Input is not modelled.

use crate::error::EmuResult;
use crate::mappers::unif::{chr_byte, prg_byte};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 442.
pub struct Mapper442 {
    /// `REGS[0..8]`: `$5000-$7FFF` register file, zeroed at power-on/reset.
    reg: [u8; 8],
}

impl Mapper442 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper442 {
        // `Mapper442_Init`: `WRAMSIZE = 8192` regardless of the header.
        if cart.wram.len() < 8192 {
            cart.wram.resize(8192, 0);
        }
        Mapper442 { reg: [0; 8] }
    }

    /// `((reg[0] >> 1) & 0x20) | (reg[0] & 0x1F)`.
    fn prg_bank(&self) -> usize {
        usize::from(((self.reg[0] >> 1) & 0x20) | (self.reg[0] & 0x1F))
    }

    /// `CartBR` over the 32 KiB window.
    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        prg_byte(cart, self.prg_bank() * 32768 + usize::from(addr & 0x7FFF))
    }

    /// `WriteReg`.
    fn write_reg(&mut self, addr: u16, value: u8) {
        self.reg[usize::from((addr >> 8) & 0x07)] = value;
    }
}

impl Mapper for Mapper442 {
    fn pec586_bg_fetch(&self) -> bool {
        (self.reg[0] & 0x80) != 0
    }

    fn power_on(&mut self, _cart: &mut CartData) {
        self.reg = [0; 8];
    }

    fn reset(&mut self, _cart: &mut CartData) {
        self.reg = [0; 8];
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        self.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        self.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x5000..0x6000).contains(&addr) {
            self.write_reg(addr, value);
            return;
        }
        if addr < 0x8000 {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
        }
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x5000..0x6000).contains(&addr) {
            self.write_reg(addr, value);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_byte(cart, usize::from(addr & 0x1FFF))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram || cart.chr.is_empty() {
            return;
        }
        let index = usize::from(addr & 0x1FFF) % cart.chr.len();
        cart.chr[index] = value;
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        Ok(())
    }
}
