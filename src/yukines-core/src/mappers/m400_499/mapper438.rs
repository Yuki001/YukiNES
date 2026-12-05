//! Mapper 438 — K-3071 multicart (`asic_latch.c`, submapper 1 adds a second
//! CHR-RAM chip).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the submapper 1 UNROM/CHR-RAM
//! mode, the extra CHR chip that survives switching back to CHR-ROM, the reset
//! `unrom` toggle, the DIP-gated open bus and the save-state round-trip are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 438.
pub struct Mapper438 {
    submapper: u8,
    /// `latch.addr` / `Latch_address`.
    addr: u16,
    /// `latch.data` / `Latch_data`.
    data: u8,
    /// UNROM/CHR-RAM mode of submapper 1 (`unrom`).
    unrom: bool,
    /// DIP switch value (`pad`).
    pad: u8,
    prg: PrgMap,
    /// 8 KiB CHR bank of the main chip, or of the extra chip.
    chr8: i32,
    /// True while the extra CHR-RAM chip is mapped.
    chr_extra: bool,
    /// Submapper 1's separate CHR-RAM chip.
    extra_chr: Vec<u8>,
}

impl Mapper438 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper438 {
        let extra_chr = if cart.submapper == 1 && cart.chr_rom_size > 0 && cart.chr_ram_size > 0 {
            vec![0u8; cart.chr_ram_size]
        } else {
            Vec::new()
        };
        let mut board = Mapper438 {
            submapper: cart.submapper,
            addr: 0,
            data: 0,
            unrom: false,
            pad: cart.dip_switch,
            prg: PrgMap::EMPTY,
            chr8: 0,
            chr_extra: false,
            extra_chr,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let addr = self.addr;
        let data = self.data;
        self.chr_extra = false;
        if self.submapper == 1 {
            let mask = (cart.prg_bank_count(16384) as i32 - 9).max(1);
            if self.unrom {
                self.prg
                    .set16(cart, 0x8000, i32::from(data & 0x07) | (mask + 1));
                self.prg.set16(cart, 0xC000, 0x07 | (mask + 1));
                // `setchr8r(0x10, 0)`: no-op when the board has no extra
                // CHR-RAM chip, so the previous CHR-ROM mapping stays.
                if !self.extra_chr.is_empty() {
                    self.chr8 = 0;
                    self.chr_extra = true;
                }
                cart.mirroring = Mirroring::Vertical;
            } else {
                if addr & 0x01 != 0 {
                    self.prg.set32(cart, (i32::from(addr >> 2)) & (mask >> 1));
                } else {
                    let bank = i32::from(addr >> 1) & mask;
                    self.prg.set16(cart, 0x8000, bank);
                    self.prg.set16(cart, 0xC000, bank);
                }
                self.chr8 = i32::from(data >> 1);
                cart.mirroring = horizontal_when(data & 0x01 != 0);
            }
        } else {
            if addr & 0x01 != 0 {
                self.prg.set32(cart, i32::from(addr >> 2));
            } else {
                self.prg.set16(cart, 0x8000, i32::from(addr >> 1));
                self.prg.set16(cart, 0xC000, i32::from(addr >> 1));
            }
            self.chr8 = i32::from(data >> 1);
            cart.mirroring = horizontal_when(data & 0x01 != 0);
        }
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn intercept(&self, open_bus: u8) -> Option<u8> {
        if self.submapper != 0 {
            return None;
        }
        // Keyed on the *latched write address*, not on the address being read.
        (self.addr & 0x0080 != 0
            && self.addr & 0x0020 == 0
            && self.addr & 0x0100 == 0
            && self.pad & 1 != 0)
            .then_some(open_bus)
    }
}

impl Mapper for Mapper438 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.sync(cart);
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.addr = 0;
        self.data = 0;
        self.unrom = false;
        self.pad = cart.dip_switch;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.unrom = !self.unrom;
        self.pad = self.pad.wrapping_add(1);
        self.addr = 0;
        self.data = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(ctx.open_bus) {
            return byte;
        }
        self.mapped_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(ctx.open_bus) {
            return byte;
        }
        self.mapped_read(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.addr = addr;
        self.data = value;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        if self.chr_extra {
            if self.extra_chr.is_empty() {
                return 0;
            }
            let len = self.extra_chr.len();
            let index = (self.chr8.max(0) as usize * 8192 + usize::from(addr)) % len;
            return self.extra_chr[index];
        }
        chr8_read(cart, self.chr8, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let addr = addr & 0x1FFF;
        if self.chr_extra {
            if self.extra_chr.is_empty() {
                return;
            }
            let len = self.extra_chr.len();
            let index = (self.chr8.max(0) as usize * 8192 + usize::from(addr)) % len;
            self.extra_chr[index] = value;
            return;
        }
        chr8_write(cart, self.chr8, true, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.addr);
        w.write_u8(self.data);
        w.write_bool(self.unrom);
        w.write_u8(self.pad);
        w.write_i32(self.chr8);
        w.write_sized_bytes(&self.extra_chr);
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.addr = r.read_u16()?;
        self.data = r.read_u8()?;
        self.unrom = r.read_bool()?;
        self.pad = r.read_u8()?;
        self.chr8 = r.read_i32()?;
        self.extra_chr = r.read_sized_bytes()?.to_vec();
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
