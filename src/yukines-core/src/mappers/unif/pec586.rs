//! `PEC-586`: Subor study card.
//!
//! The 128 KiB card uses the `rs_tbl` 16 KiB lookup table. The 512 KiB card
//! and the PEC-9388 host select between an 8 KiB bank, a 32 KiB cartridge
//! bank and the sparse menu overlay through register 0. Registers live at
//! `$5000-$5FFF`, and register 4 bits 4-7 drive the protection-bit readback.

use super::{chr_byte, prg_byte};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::{CartData, RomQuirk};
use crate::savestate::{StateReader, StateWriter};
use crate::EmuError;

/// `rs_tbl`: PRG 16 KiB lookup table for the 128 KiB board.
const PEC_BS_TBL: [u8; 128] = [
    0x03, 0x13, 0x23, 0x33, 0x03, 0x13, 0x23, 0x33, 0x03, 0x13, 0x23, 0x33, 0x03, 0x13, 0x23, 0x33,
    0x45, 0x67, 0x45, 0x67, 0x45, 0x67, 0x45, 0x67, 0x45, 0x67, 0x45, 0x67, 0x45, 0x67, 0x45, 0x67,
    0x03, 0x13, 0x23, 0x33, 0x03, 0x13, 0x23, 0x33, 0x03, 0x13, 0x23, 0x33, 0x03, 0x13, 0x23, 0x33,
    0x47, 0x67, 0x47, 0x67, 0x47, 0x67, 0x47, 0x67, 0x47, 0x67, 0x47, 0x67, 0x47, 0x67, 0x47, 0x67,
    0x02, 0x12, 0x22, 0x32, 0x02, 0x12, 0x22, 0x32, 0x02, 0x12, 0x22, 0x32, 0x02, 0x12, 0x22, 0x32,
    0x45, 0x67, 0x45, 0x67, 0x45, 0x67, 0x45, 0x67, 0x45, 0x67, 0x45, 0x67, 0x45, 0x67, 0x45, 0x67,
    0x02, 0x12, 0x22, 0x32, 0x02, 0x12, 0x22, 0x32, 0x02, 0x12, 0x22, 0x32, 0x00, 0x10, 0x20, 0x30,
    0x47, 0x67, 0x47, 0x67, 0x47, 0x67, 0x47, 0x67, 0x47, 0x67, 0x47, 0x67, 0x47, 0x67, 0x47, 0x67,
];

/// `br_tbl`: protection-bit readback for `$5000-$5FFF`.
pub(crate) const PEC_BR_TBL: [u8; 16] = [
    0x00, 0x09, 0x00, 0x00, 0x00, 0x00, 0x00, 0x20, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02,
];

/// `PEC-586` (Subor study card).
#[derive(Clone, Debug)]
pub struct Pec586 {
    reg: [u8; 8],
    /// The 256 KiB menu ROM is either separate or follows the program ROM.
    menu_base: Option<usize>,
}

impl Pec586 {
    /// Creates the board from the image size.
    pub fn new(cart: &mut CartData) -> Pec586 {
        // `Mapper257_Init`: `WRAMSIZE = 8192` regardless of the header.
        if cart.wram.len() < 8192 {
            cart.wram.resize(8192, 0);
        }
        let menu_base = match cart.quirk {
            RomQuirk::Pec9388 | RomQuirk::Pec9388Card => Some(0),
            _ if cart.prg.len() == 512 * 1024 => Some(256 * 1024),
            _ => None,
        };
        let mut board = Pec586 {
            reg: [0; 8],
            menu_base,
        };
        board.reg[0] = if menu_base.is_some() { 0x00 } else { 0x0E };
        board.sync(cart);
        board
    }

    fn sync(&self, cart: &mut CartData) {
        cart.mirroring = if self.menu_base.is_some() && self.reg[0] & 0x18 == 0x18 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let Some(host) = self.menu_base else {
            let bank = PEC_BS_TBL[usize::from(self.reg[0] & 0x7F)];
            let (window, bank) = if addr < 0xC000 {
                (0x8000usize, usize::from(bank >> 4))
            } else {
                (0xC000usize, usize::from(bank & 0x0F))
            };
            let offset = bank * 16384 + (usize::from(addr) - window);
            return prg_byte(cart, offset);
        };
        let r0 = self.reg[0];
        if r0 & 0x10 != 0 {
            let index = usize::from(r0 & 7) * 32768 + usize::from(addr & 0x7fff);
            if host != 0 {
                return prg_byte(cart, index);
            }
            // The removable card is in socket 2. Unpopulated sockets and
            // missing banks of a partial dump must not alias the host ROM.
            return if r0 & 0x60 == 0x20 {
                cart.misc_rom.get(index).copied().unwrap_or(0xff)
            } else {
                0xff
            };
        }
        if r0 & 0x40 != 0 && addr < 0xa000 {
            let bank = usize::from((r0 & 0x0F) | ((r0 & 0x20) >> 1));
            return prg_byte(cart, host + bank * 8192 + usize::from(addr & 0x1FFF));
        }
        // The last 1 KiB of every 8 KiB page forms a continuous 32 KiB menu.
        let index = 0x1C00 | ((usize::from(addr & 0x7C00)) << 3);
        prg_byte(cart, host + index + usize::from(addr & 0x3FF))
    }

    /// `$5000-$5FFF` protection readback (register 4 bits 4-7).
    fn read_protection(&self, open_bus: u8) -> u8 {
        (open_bus & 0xD8) | PEC_BR_TBL[usize::from(self.reg[4] >> 4)]
    }
}

impl Mapper for Pec586 {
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
            return self.read_protection(ctx.open_bus);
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
            self.reg[usize::from((addr & 0x0700) >> 8)] = value;
            self.sync(cart);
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
            self.read_protection(ctx.open_bus)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x5000..0x6000).contains(&addr) {
            self.reg[usize::from((addr & 0x0700) >> 8)] = value;
            self.sync(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_byte(cart, usize::from(addr & 0x1FFF))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        // `setchr8(0)` over a CHR-RAM chip: the board writes the chip directly.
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
    ) -> Result<(), EmuError> {
        r.read_into(&mut self.reg)?;
        self.sync(cart);
        Ok(())
    }
}
