//! TXC / Micro Genius board family — iNES 36, 132, 136, 147, 172, 173.
//!
//! Reads select the chip with A8. Only writes use A0/A1 to select a command.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Which TXC board variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TxcKind {
    /// Mapper 36 (TXC 01-22110-200).
    M36,
    /// Mapper 132 (TXC 01-22111-000).
    M132,
    /// Mapper 136 (JV001).
    M136,
    /// Mapper 147 (JV001, bit-rotated).
    M147,
    /// Mapper 172 (JV001, 1991 Du Ma Racing).
    M172,
    /// Mapper 173 (TXC 01-22111-100).
    M173,
}

/// Shared TXC command-register core plus the board-specific mapping.
pub struct MapperTxc {
    kind: TxcKind,
    is_jv001: bool,
    accumulator: u8,
    inverter: u8,
    staging: u8,
    output: u8,
    increase: bool,
    y_flag: bool,
    invert: u8,
    creg: u8,
    prg_bank32: i32,
    chr_bank8: i32,
}

impl MapperTxc {
    /// Creates the board.
    pub fn new(kind: TxcKind, cart: &mut CartData) -> MapperTxc {
        let is_jv001 = matches!(kind, TxcKind::M136 | TxcKind::M147 | TxcKind::M172);
        let mut board = MapperTxc {
            kind,
            is_jv001,
            accumulator: 0,
            inverter: 0,
            staging: 0,
            output: 0,
            increase: false,
            y_flag: false,
            invert: if is_jv001 { 0xFF } else { 0x00 },
            creg: 0,
            prg_bank32: 0,
            chr_bank8: 0,
        };
        board.sync(Some(cart));
        board
    }

    fn mask(&self) -> u8 {
        if self.is_jv001 {
            0x0F
        } else {
            0x07
        }
    }

    fn sync(&mut self, cart: Option<&mut CartData>) {
        match self.kind {
            TxcKind::M36 => {
                self.prg_bank32 = i32::from(self.output & 0x03);
                self.chr_bank8 = i32::from(self.creg & 0x0F);
            }
            TxcKind::M132 => {
                self.prg_bank32 = i32::from((self.output >> 2) & 0x01);
                self.chr_bank8 = i32::from(self.output & 0x03);
            }
            TxcKind::M136 => {
                self.prg_bank32 = i32::from((self.output >> 4) & 0x01);
                self.chr_bank8 = i32::from(self.output & 0x07);
            }
            TxcKind::M147 => {
                self.prg_bank32 = i32::from(((self.output >> 4) & 0x02) | (self.output & 0x01));
                self.chr_bank8 = i32::from((self.output >> 1) & 0x0F);
            }
            TxcKind::M172 => {
                self.prg_bank32 = 0;
                self.chr_bank8 = i32::from(self.output);
                if let Some(cart) = cart {
                    cart.mirroring = if self.invert != 0 {
                        Mirroring::Vertical
                    } else {
                        Mirroring::Horizontal
                    };
                }
            }
            TxcKind::M173 => {
                self.prg_bank32 = 0;
                self.chr_bank8 = i32::from(
                    (self.output & 1) | (u8::from(self.y_flag) << 1) | ((self.output & 2) << 1),
                );
            }
        }
    }

    fn cmd_read(&self, addr: u16) -> Option<u8> {
        if addr & 0xE100 != 0x4100 {
            return None;
        }
        let mask = self.mask();
        Some((self.accumulator & mask) | ((self.inverter ^ self.invert) & !mask))
    }

    /// `value` is the board-transformed data byte.
    fn cmd_write(&mut self, addr: u16, value: u8) {
        if (addr & 0x8000) != 0 {
            self.output = if self.is_jv001 {
                (self.accumulator & 0x0F) | (self.inverter & 0xF0)
            } else {
                (self.accumulator & 0x0F) | ((self.inverter << 1) & 0x10)
            };
        } else if addr & 0x100 != 0 {
            match addr & 3 {
                0 => {
                    if self.increase {
                        self.accumulator = self.accumulator.wrapping_add(1);
                    } else {
                        let mask = self.mask();
                        self.accumulator =
                            (self.accumulator & !mask) | ((self.staging ^ self.invert) & mask);
                    }
                }
                1 => {
                    self.invert = if (value & 0x01) != 0 { 0xFF } else { 0x00 };
                }
                2 => {
                    let mask = self.mask();
                    self.staging = value & mask;
                    self.inverter = value & !mask;
                }
                _ => {
                    self.increase = (value & 0x01) != 0;
                }
            }
        }
        self.y_flag = self.invert == 0 || (value & 0x10) != 0;
    }

    /// Hardware `GetValue()` for mapper 172: reverses the low 6 bits
    fn get_value_172(value: u8) -> u8 {
        let v = i32::from(value);
        (((v << 5) & 0x20)
            | ((v << 3) & 0x10)
            | ((v << 1) & 0x08)
            | ((v >> 1) & 0x04)
            | ((v >> 3) & 0x02)
            | ((v >> 5) & 0x01)) as u8
    }

    /// Board write handler, addr in `$4100-$FFFF`.
    fn tx_write(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match self.kind {
            TxcKind::M36 => {
                if (addr & 0xF200) == 0x4200 {
                    self.creg = value;
                }
                self.cmd_write(addr, (value >> 4) & 0x03);
            }
            TxcKind::M132 => self.cmd_write(addr, value & 0x0F),
            TxcKind::M136 => self.cmd_write(addr, value & 0x3F),
            TxcKind::M147 => {
                let v = ((value >> 2) & 0x3F) | ((value << 6) & 0xC0);
                self.cmd_write(addr, v);
            }
            TxcKind::M172 => {
                let v = Self::get_value_172(value);
                self.cmd_write(addr, v);
            }
            TxcKind::M173 => self.cmd_write(addr, value & 0x0F),
        }
        self.sync(Some(cart));
    }

    fn read_pins(&self, value: u8, open_bus: u8) -> u8 {
        match self.kind {
            TxcKind::M36 => (open_bus & 0xCF) | ((value << 4) & 0x30),
            TxcKind::M132 | TxcKind::M173 => (open_bus & 0xF0) | (value & 0x0F),
            TxcKind::M136 => (open_bus & 0xC0) | (value & 0x3F),
            TxcKind::M147 => value.rotate_left(2),
            TxcKind::M172 => (open_bus & 0xC0) | Self::get_value_172(value),
        }
    }
}

impl Mapper for MapperTxc {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.kind, cart);
    }

    // These boards carry no WRAM. Writes reach the latch through $FFFF.
    fn wram_enabled(&self) -> bool {
        false
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 32768);
        let bank = self.prg_bank32.rem_euclid(banks);
        // TXC mapper 173 also has 16 KiB dumps; a 32 KiB mapping mirrors them.
        if cart.prg.is_empty() {
            return 0;
        }
        let index = ((bank * 32768) + i32::from(addr & 0x7FFF)) as usize % cart.prg.len();
        cart.prg[index]
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 32768);
        let bank = self.prg_bank32.rem_euclid(banks);
        if cart.prg.is_empty() {
            return 0;
        }
        let index = ((bank * 32768) + i32::from(addr & 0x7FFF)) as usize % cart.prg.len();
        cart.prg[index]
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.tx_write(cart, addr, value);
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x4100 {
            self.tx_write(cart, addr, value);
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.tx_write(cart, addr, value);
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.cmd_read(addr)
            .map_or(ctx.open_bus, |v| self.read_pins(v, ctx.open_bus))
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let Some(value) = self.cmd_read(addr) else {
            return ctx.open_bus;
        };
        self.y_flag = self.invert == 0 || value & 0x10 != 0;
        self.sync(None);
        self.read_pins(value, ctx.open_bus)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        // On the 8 KiB 2764 EPROM the Y pin drives /PGM instead of CHR A14.
        if self.kind == TxcKind::M173 && !self.y_flag && !cart.chr_is_ram && cart.chr.len() == 8192
        {
            return addr as u8;
        }
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        let bank = self.chr_bank8.rem_euclid(banks);
        if cart.chr.is_empty() {
            return 0;
        }
        cart.chr[(bank * 8192) as usize | usize::from(addr & 0x1FFF)]
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        let bank = self.chr_bank8.rem_euclid(banks);
        let index = (bank * 8192) as usize | usize::from(addr & 0x1FFF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.accumulator);
        w.write_u8(self.inverter);
        w.write_u8(self.staging);
        w.write_u8(self.output);
        w.write_bool(self.increase);
        w.write_bool(self.y_flag);
        w.write_u8(self.invert);
        w.write_u8(self.creg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.accumulator = r.read_u8()?;
        self.inverter = r.read_u8()?;
        self.staging = r.read_u8()?;
        self.output = r.read_u8()?;
        self.increase = r.read_bool()?;
        self.y_flag = r.read_bool()?;
        self.invert = r.read_u8()?;
        self.creg = r.read_u8()?;
        self.sync(Some(cart));
        Ok(())
    }
}
