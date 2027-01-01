//! Simple Sachen latches — mappers 133/145/146/148/149/160.
//!
//! Open-bus reads
//! (`X.DB`) are approximated with `0xFF`, matching the reference behaviour.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Which simple SA board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaKind {
    /// Mapper 133 (SA72008).
    Sa72008,
    /// Mapper 145 (SA72007).
    Sa72007,
    /// Mapper 146 (SA0161M).
    Sa0161m,
    /// Mapper 148 (SA0037).
    Sa0037,
    /// Mapper 149 (SA0036).
    Sa0036,
    /// Mapper 160 (SA009).
    Sa009,
}

/// Mappers 133/145/146/148/149/160.
pub struct MapperSaSimple {
    kind: SaKind,
    latch: u8,
    write_at_8000: bool,
    prg: i32,
    chr: i32,
}

impl MapperSaSimple {
    /// Creates the board.
    pub fn new(kind: SaKind, _cart: &mut CartData) -> MapperSaSimple {
        let write_at_8000 = matches!(kind, SaKind::Sa0037 | SaKind::Sa0036);
        let mut board = MapperSaSimple {
            kind,
            latch: 0,
            write_at_8000,
            prg: 0,
            chr: 0,
        };
        board.sync(0);
        board
    }

    fn sync(&mut self, latch: u8) {
        match self.kind {
            SaKind::Sa72008 => {
                self.prg = i32::from((latch >> 2) & 1);
                self.chr = i32::from(latch & 3);
            }
            SaKind::Sa72007 => self.chr = i32::from(latch >> 7),
            SaKind::Sa0161m | SaKind::Sa0037 => {
                self.prg = i32::from((latch >> 3) & 1);
                self.chr = i32::from(latch & 7);
            }
            SaKind::Sa0036 => self.chr = i32::from(latch >> 7),
            SaKind::Sa009 => self.chr = i32::from(latch & 1),
        }
    }

    fn write_reg(&mut self, addr: u16, value: u8) {
        if self.write_at_8000 {
            if addr < 0x8000 {
                return;
            }
        } else {
            // SAPower: SetWriteHandler(0x4100, 0x5FFF, SAWrite); SAWrite acts on A & 0x100
            if !(0x4100..=0x5FFF).contains(&addr) || (addr & 0x100) == 0 {
                return;
            }
        }
        self.latch = value;
        self.sync(self.latch);
    }

    fn prg_bank(&self, cart: &CartData) -> i32 {
        let bank = match self.kind {
            SaKind::Sa0036 | SaKind::Sa009 => 0,
            _ => self.prg,
        };
        bank.rem_euclid(i32::max(1, cart.prg.len() as i32 / 32768))
    }

    fn read_chr8(&self, cart: &CartData, bank: i32, addr: u16) -> u8 {
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        cart.chr
            .get((bank.rem_euclid(banks) * 8192) as usize | usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }
}

impl Mapper for MapperSaSimple {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.kind, cart);
    }

    // SA-boards have no WRAM
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        match self.kind {
            SaKind::Sa72007 => {
                // Known SA72007 dumps have only 16 KiB PRG, mirrored into both halves
                if cart.prg.is_empty() {
                    return 0;
                }
                cart.prg[usize::from(addr - 0x8000) % cart.prg.len()]
            }
            _ => {
                let bank = self.prg_bank(cart);
                cart.prg
                    .get((bank * 32768) as usize | usize::from(addr & 0x7FFF))
                    .copied()
                    .unwrap_or(0)
            }
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        match self.kind {
            SaKind::Sa72007 => {
                if cart.prg.is_empty() {
                    return 0;
                }
                cart.prg[usize::from(addr - 0x8000) % cart.prg.len()]
            }
            _ => {
                let bank = self.prg_bank(cart);
                cart.prg
                    .get((bank * 32768) as usize | usize::from(addr & 0x7FFF))
                    .copied()
                    .unwrap_or(0)
            }
        }
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_reg(addr, value);
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_reg(addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_chr8(cart, self.chr, addr & 0x1FFF)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let index = usize::from(addr & 0x1FFF);
        if cart.chr_is_ram && index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.latch);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latch = r.read_u8()?;
        self.sync(self.latch);
        Ok(())
    }
}
