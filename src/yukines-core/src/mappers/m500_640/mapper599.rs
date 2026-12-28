//! Mapper 599 — ET-133A dual-PRG discrete latch multicart.
//!
//! The board
//! carries two PRG chips (256/512 KiB + 128 KiB) selected by A10 and a CHR
//! chip that is either the main CHR-ROM or a second, writable CHR-RAM chip.
//! The 24/40-bank partition masks come from the header PRG size, A14 locks the
//! address latch and, with a 40-bank image, A9 returns open bus while a DIP bit
//! is set.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 599 (ET-133A).
pub struct Mapper599 {
    /// `Latch_address`.
    addr: u16,
    /// `Latch_data`.
    data: u8,
    /// DIP switch value (`pad`).
    pad: u8,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
    /// 8 KiB CHR bank, or -1 until a populated chip has been selected.
    chr8: i32,
    /// True while the extra CHR-RAM chip is mapped.
    chr_extra: bool,
    /// The board's separate CHR-RAM chip.
    extra_chr: Vec<u8>,
}

impl Mapper599 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper599 {
        let extra_chr = if cart.chr_rom_size > 0 && cart.chr_ram_size > 0 {
            vec![0u8; cart.chr_ram_size]
        } else {
            Vec::new()
        };
        let mut board = Mapper599 {
            addr: 0,
            data: 0,
            pad: cart.dip_switch,
            prg: PrgMap::EMPTY,
            chr8: if cart.chr_is_ram { 0 } else { -1 },
            chr_extra: !cart.chr_is_ram,
            extra_chr,
        };
        board.sync(cart);
        board
    }

    /// Applies the latches.
    fn sync(&mut self, cart: &mut CartData) {
        let addr = self.addr;
        let data = self.data;

        // Two PRG chips: the first is 256 or 512 KiB, the second 128 KiB.
        let (prg_and, prg_or) = if cart.prg_bank_count(16384) >= 32 {
            if addr & 0x0400 != 0 {
                (0x07, 0x20)
            } else {
                (0x1F, 0x00)
            }
        } else if addr & 0x0400 != 0 {
            (0x07, 0x10)
        } else {
            (0x0F, 0x00)
        };
        let bank = prg_or | i32::from(addr >> 2) & prg_and;
        if addr & 0x0080 != 0 {
            if addr & 0x0001 != 0 {
                self.prg.set32(cart, bank >> 1);
            } else {
                self.prg.set16(cart, 0x8000, bank);
                self.prg.set16(cart, 0xC000, bank);
            }
        } else {
            self.prg.set16(cart, 0x8000, bank);
            self.prg.set16(cart, 0xC000, prg_or);
        }
        if addr & 0x0400 != 0 {
            self.chr_extra = false;
            self.chr8 = i32::from(addr >> 6 & !0x03) | i32::from(data & 0x03);
        } else if !self.extra_chr.is_empty() {
            self.chr8 = 0;
            self.chr_extra = true;
        }
        cart.mirroring = horizontal_when(addr & 0x0002 != 0);
    }

    /// Open-bus reply of the DIP/A9 decode.
    fn intercept(&self, cart: &CartData, open_bus: u8) -> Option<u8> {
        (cart.prg_bank_count(16384) >= 32
            && self.addr & 0x0200 != 0
            && self.addr & 0x0400 == 0
            && self.pad & 1 != 0)
            .then_some(open_bus)
    }
}

impl Mapper for Mapper599 {
    crate::mappers::private_ram!(chr_ram, extra_chr);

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
        self.pad = 0;
        self.chr_extra = !cart.chr_is_ram;
        self.chr8 = if cart.chr_is_ram { 0 } else { -1 };
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pad = self.pad.wrapping_add(1);
        self.addr = 0;
        self.data = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(cart, ctx.open_bus) {
            return byte;
        }
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(byte) = self.intercept(cart, ctx.open_bus) {
            return byte;
        }
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        // A14 locks the address latch.
        if self.addr & 0x4000 == 0 {
            self.addr = addr;
        }
        self.data = value;
        self.sync(cart);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        if self.chr_extra {
            if self.extra_chr.is_empty() {
                return 0;
            }
            let index =
                (self.chr8.max(0) as usize * 8192 + usize::from(addr)) % self.extra_chr.len();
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
        w.write_u8(self.pad);
        self.prg.save(w);
        w.write_i32(self.chr8);
        w.write_sized_bytes(&self.extra_chr);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.addr = r.read_u16()?;
        self.data = r.read_u8()?;
        self.pad = r.read_u8()?;
        self.prg.load(r)?;
        self.chr8 = r.read_i32()?;
        self.extra_chr = r.read_sized_bytes()?.to_vec();
        self.chr_extra = self.chr8 < 0;
        // Re-derive every window from the latches.
        self.sync(cart);
        Ok(())
    }
}
