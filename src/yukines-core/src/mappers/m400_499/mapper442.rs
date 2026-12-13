//! Mapper 442 — Golden Key, a keyboard variant of the Dongda PEC-586.
//! Register 0 selects a 32 KiB PRG page and enables 1 bpp background
//! fetches. CHR RAM is fixed, and the header selects mirroring.

use crate::error::EmuResult;
use crate::mappers::unif::pec586::PEC_BR_TBL;
use crate::mappers::unif::{chr_byte, prg_byte};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 442.
pub struct Mapper442 {
    /// Register file at `$5000-$5FFF`, cleared on both types of reset.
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

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        // The 512 KiB board does not connect PRG A19/A20. Its boot
        // trampoline writes $7C before jumping to $FF00 in page 12.
        let bank = self.prg_bank() % (cart.prg.len() / 32768).max(1);
        prg_byte(cart, bank * 32768 + usize::from(addr & 0x7FFF))
    }

    /// `WriteReg`.
    fn write_reg(&mut self, addr: u16, value: u8) {
        self.reg[usize::from((addr >> 8) & 0x07)] = value;
    }
}

impl Mapper for Mapper442 {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn set_dip_switch(&mut self, _cart: &mut CartData, _value: u8) -> bool {
        true
    }

    fn peek_low(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> Option<u8> {
        match addr & 0xF700 {
            0x5300 => Some((ctx.open_bus & !4) | (u8::from(ctx.tape_in) << 2)),
            // The menu checks D6 here to select the keyboard input line.
            0x5500 => Some(PEC_BR_TBL[usize::from(self.reg[4] >> 4)] | cart.dip_switch),
            _ => None,
        }
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_low(cart, addr, ctx).unwrap_or(ctx.open_bus)
    }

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
