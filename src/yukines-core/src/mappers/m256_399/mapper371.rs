//! Mapper 371 — PEC-286 study card (`371.c`), the Spanish sibling of the
//! `PEC-586` board.
//!
//! The controller exposes the same eight-register `$5000-$5FFF` file:
//! register 0 bits 0-3 hold the 16 KiB PRG bank, register 1 bit 0 extends the
//! bank to five bits and bit 1 selects the mirroring, while register 0 bit 7
//! drives the shared `PEC586Hack` background fetch. Register 0 bits 4-6 equal
//! to `0x50` swap in the 32 KiB window above `4 + bank`. CHR is one fixed
//! 8 KiB bank and the board wires 8 KiB of WRAM at `$6000-$7FFF`.

use crate::error::EmuResult;
use crate::mappers::unif::{chr_byte, prg_byte};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 371.
pub struct Mapper371 {
    /// `REGS[0..8]`: `$5000-$5FFF` register file, zeroed at power-on.
    reg: [u8; 8],
}

impl Mapper371 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper371 {
        // `Mapper371_Init`: `WRAMSIZE = 8192` regardless of the header.
        if cart.wram.len() < 8192 {
            cart.wram.resize(8192, 0);
        }
        let board = Mapper371 { reg: [0; 8] };
        board.sync(cart);
        board
    }

    /// `SyncMirror`: `setmirror((reg[1] >> 1) & 1)` with `MI_V = 1`.
    fn sync(&self, cart: &mut CartData) {
        cart.mirroring = if (self.reg[1] & 0x02) != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }

    /// `((reg[1] << 4) & 0x10) | (reg[0] & 0x0F)`.
    fn bank(&self) -> usize {
        usize::from(((self.reg[1] & 0x01) << 4) | (self.reg[0] & 0x0F))
    }

    /// `SyncPRG` + `CartBR`: the 16 KiB window is derived on every read.
    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let bank = if addr < 0xC000 {
            if (self.reg[0] & 0x70) == 0x50 {
                4 + self.bank()
            } else {
                self.bank() & 0x03
            }
        } else {
            3
        };
        prg_byte(cart, bank * 16384 + usize::from(addr & 0x3FFF))
    }

    /// `WriteReg`: register file plus mirroring, ignoring the write value path.
    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        self.reg[usize::from((addr & 0x0700) >> 8)] = value;
        self.sync(cart);
    }
}

impl Mapper for Mapper371 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn pec586_bg_fetch(&self) -> bool {
        (self.reg[0] & 0x80) != 0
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
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.sync(cart);
        Ok(())
    }
}
