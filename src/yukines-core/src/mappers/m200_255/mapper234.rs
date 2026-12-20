//! Mapper 234 — Maxi-15 (bank latched from PRG reads at $FF80/$FFE8).
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn chr_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.chr.get(index).copied().unwrap_or(0)
}

fn write_chr_page(cart: &mut CartData, page: i32, size: usize, addr: u16, value: u8) {
    if !cart.chr_is_ram {
        return;
    }
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    if index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Maxi-15. A read returns the old bank's byte before clocking the latch.
pub struct Mapper234 {
    bank: u8,
    preg: u8,
    prototype: bool,
    initial: u8,
    index: u8,
    cycles: u8,
}

impl Mapper234 {
    pub fn new(cart: &mut CartData) -> Mapper234 {
        // Standalone prototype images start with the outer bank strapped.
        let prototype = cart.submapper == 1;
        let mut initial = 0;
        if prototype && cart.prg.len() <= 65536 {
            initial = 0x3F;
            if cart.mirroring == Mirroring::Horizontal {
                initial |= 0x80;
            }
            if cart.prg.len() == 65536 || cart.chr.len() >= 65536 {
                initial |= 0x40;
            }
        }
        let board = Mapper234 {
            bank: initial,
            preg: 0,
            prototype,
            initial,
            index: 0xFF,
            cycles: 0,
        };
        if prototype {
            board.update_mirror(cart);
        }
        board
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if self.bank & 0x80 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn pages(&self, cart: &CartData) -> (i32, i32) {
        let (mut prg, mut chr) = if self.bank & 0x40 != 0 {
            (
                self.bank & 0xE | self.preg & 1,
                (self.bank & 0xE) << 2 | (self.preg >> 4) & 7,
            )
        } else {
            (
                self.bank & 0xF,
                (self.bank & 0xF) << 2 | (self.preg >> 4) & 3,
            )
        };
        if self.prototype && self.bank & 0x30 != 0x20 {
            prg = (prg | 0x10) & (cart.prg_bank_count(32768) - 1) as u8;
            chr = (chr | 0x40) & (cart.chr.len() / 8192).saturating_sub(1) as u8;
        }
        (i32::from(prg), i32::from(chr))
    }
}

impl Mapper for Mapper234 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.reset(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.bank = self.initial;
        self.preg = 0;
        self.index = 0xFF;
        self.cycles = 0;
        self.update_mirror(cart);
    }

    fn has_exp_reads(&self) -> bool {
        self.prototype
    }
    fn wants_cpu_tick(&self) -> bool {
        self.prototype
    }
    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.prototype && addr & 0xF100 == 0x4100 {
            self.index = addr as u8;
            self.cycles = 5;
        }
        ctx.open_bus
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.cycles != 0 {
            self.cycles -= 1;
            if self.cycles == 0 {
                self.index = 0xFF;
            }
        }
    }

    fn read_prg_bus(&mut self, cart: &mut CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let value = self.cpu_read(cart, addr, ctx);
        self.update_mirror(cart);
        value
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let r = self.peek_cpu(cart, addr, ctx);
        if self.prototype {
            match self.index & 0xC0 {
                0x00 => self.preg = r,
                0x80 => self.bank = r,
                _ => {} // The middle latch is not connected to either ROM.
            }
        } else if self.bank == 0 && (0xFF80..=0xFF9F).contains(&addr) {
            self.bank = r;
        } else if (0xFFE8..=0xFFF7).contains(&addr) {
            self.preg = r;
        }
        r
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_page(cart, self.pages(cart).0, 32768, addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_page(cart, self.pages(cart).1, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr_page(cart, 0, 8192, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.bank);
        w.write_u8(self.preg);
        if self.prototype {
            w.write_bytes(b"P234");
            w.write_u8(self.index);
            w.write_u8(self.cycles);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.bank = r.read_u8()?;
        self.preg = r.read_u8()?;
        self.index = 0xFF;
        self.cycles = 0;
        if self.prototype && r.consume_prefix(b"P234") {
            self.index = r.read_u8()?;
            self.cycles = r.read_u8()?.min(5);
        }
        self.update_mirror(cart);
        Ok(())
    }
}
