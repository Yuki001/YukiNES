//! Mapper 440 — Dongda Sonic REC-9388 (`440.c`).
//!
//! A `PEC-586` derivative: the eight-register `$5000-$5FFF` file drives a
//! 32 KiB PRG window, fixed 8 KiB CHR and `$6000-$7FFF` WRAM. Register 0 bit 0
//! enables the board's address/data scrambler (bit 12 of the CPU address is
//! dropped, the low 12 address bits are reversed, and the fetched byte is
//! bit-reversed), bit 7 drives `PEC586Hack`, and reads of the register window
//! answer with a protection LUT (`reg[4]` bits 4-7) or the toggled `extra`
//! latch value instead of open bus.

use crate::error::EmuResult;
use crate::mappers::unif::pec586::PEC_BR_TBL;
use crate::mappers::unif::{chr_byte, prg_byte};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// `addr_order_lut`: source bit feeding each decoded address bit.
const ADDR_ORDER_LUT: [u8; 15] = [11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 12, 13, 14];

/// Mapper 440.
pub struct Mapper440 {
    /// `REG[0..8]`: `$5000-$5FFF` register file.
    reg: [u8; 8],
    /// `extra`: latch toggled by reads of `$5300`.
    extra: u8,
}

impl Mapper440 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper440 {
        // `Mapper440_Init`: `WRAMSIZE = 8192` regardless of the header.
        if cart.wram.len() < 8192 {
            cart.wram.resize(8192, 0);
        }
        let mut board = Mapper440 {
            reg: [0; 8],
            extra: 0,
        };
        board.reg[0] = 0x0E;
        board.sync(cart);
        board
    }

    /// `Sync`: 32 KiB PRG, fixed CHR, `reg[1]` bit 1 mirroring.
    fn sync(&self, cart: &mut CartData) {
        cart.mirroring = if (self.reg[1] & 0x02) != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }

    /// Current 32 KiB PRG bank (`(reg[0] >> 5) & 0x03`).
    fn prg_bank(&self) -> usize {
        usize::from((self.reg[0] >> 5) & 0x03)
    }

    /// `ReadPRG`: the unscrambled path is the plain 32 KiB window, the
    /// scrambled path reverses the low 12 address bits and the fetched byte.
    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let bank = self.prg_bank() * 32768;
        if (self.reg[0] & 0x01) == 0 {
            return prg_byte(cart, bank + usize::from(addr & 0x7FFF));
        }
        let enc_addr = addr & 0x7FFF;
        let mut dec_addr = 0u16;
        for (bit, source) in ADDR_ORDER_LUT.iter().enumerate() {
            dec_addr |= ((enc_addr >> *source) & 1) << bit;
        }
        prg_byte(cart, bank + usize::from(dec_addr)).reverse_bits()
    }

    /// `Read5000`: protection LUT at `$5500`, toggled latch at `$5300`.
    fn read_5000(&mut self, addr: u16, open_bus: u8) -> u8 {
        match addr & 0x0700 {
            0x0300 => {
                self.extra ^= 4;
                self.extra
            }
            0x0500 => (open_bus & 0xD8) | PEC_BR_TBL[usize::from(self.reg[4] >> 4)],
            _ => open_bus,
        }
    }

    /// Side-effect-free view of [`Mapper440::read_5000`] for snapshots.
    fn peek_5000(&self, addr: u16, open_bus: u8) -> u8 {
        match addr & 0x0700 {
            0x0300 => self.extra ^ 4,
            0x0500 => (open_bus & 0xD8) | PEC_BR_TBL[usize::from(self.reg[4] >> 4)],
            _ => open_bus,
        }
    }

    /// `Write5000`: register file plus mirroring.
    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        self.reg[usize::from((addr & 0x0700) >> 8)] = value;
        self.sync(cart);
    }
}

impl Mapper for Mapper440 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn pec586_bg_fetch(&self) -> bool {
        (self.reg[0] & 0x80) != 0
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x5000..0x6000).contains(&addr) {
            return self.read_5000(addr, ctx.open_bus);
        }
        if addr < 0x8000 {
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        self.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x5000..0x6000).contains(&addr) {
            return self.peek_5000(addr, ctx.open_bus);
        }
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
            self.write_reg(cart, addr, value);
            return;
        }
        if addr < 0x8000 {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x5000..0x6000).contains(&addr) {
            self.peek_5000(addr, ctx.open_bus)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x5000..0x6000).contains(&addr) {
            self.read_5000(addr, ctx.open_bus)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x5000..0x6000).contains(&addr) {
            self.write_reg(cart, addr, value);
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
        w.write_u8(self.extra);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.extra = r.read_u8()?;
        self.sync(cart);
        Ok(())
    }
}
