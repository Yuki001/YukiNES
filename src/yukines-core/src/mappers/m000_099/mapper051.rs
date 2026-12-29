//! Mapper 51 — 11-in-1 multicart.
//!
//! `$6000-$7FFF` selects
//! the 32 KiB mode bit, `$8000-$FFFF` sets the outer bank and (on A14) the
//! 16 KiB/32 KiB split.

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

fn write_chr(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mapper 51.
pub struct Mapper051 {
    bank: u8,
    mode: u8,
    header_mirror: Mirroring,
}

impl Mapper051 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper051 {
        // JY-010 uploads tiles to a single, unbanked pattern RAM. Some
        // dumps also contain a dummy CHR-ROM page. Keep the file's CRC
        // and give the PPU the RAM specified by the board.
        if !cart.chr_is_ram && cart.chr_rom_size == 8192 && cart.chr_ram_size == 8192 {
            cart.chr = vec![0; 8192];
            cart.chr_rom_size = 0;
            cart.chr_is_ram = true;
        }
        let board = Mapper051 {
            bank: 0,
            mode: 2,
            header_mirror: cart.mirroring,
        };
        if cart.submapper == 1 {
            board.update_mirror(cart);
        }
        board
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if cart.submapper == 1 && self.mode & 2 == 0 {
            self.header_mirror
        } else if self.mode == 0x12 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }
}

impl Mapper for Mapper051 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.reset(cart);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = if cart.submapper == 1 {
            (i32::from(self.bank) << 1) | 0x23
        } else if (self.mode & 2) != 0 {
            (i32::from(self.bank & 7) << 2) | 0x23
        } else {
            (i32::from(self.bank & 4) << 2) | 0x2F
        };
        prg_page(cart, bank, 8192, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // M51WriteMode ($6000-$7FFF)
        self.mode = value & 0x12;
        self.update_mirror(cart);
    }

    // M51Reset
    fn reset(&mut self, cart: &mut CartData) {
        self.bank = 0;
        self.mode = 2;
        if cart.submapper == 1 {
            self.update_mirror(cart);
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if cart.submapper == 1 {
            if self.mode & 2 != 0 {
                return prg_page(cart, i32::from(self.bank >> 1), 32768, addr);
            }
            let outer = ((self.bank >> 2) & 0x10) | ((self.bank >> 1) & 8);
            let inner = if addr < 0xC000 { self.bank & 7 } else { 7 };
            return prg_page(cart, i32::from(outer | inner), 16384, addr);
        }
        if (self.mode & 2) != 0 {
            let bit = i32::from(((addr >> 14) & 1) as u8);
            return prg_page(cart, (i32::from(self.bank) << 1) | bit, 16384, addr);
        }
        if addr < 0xC000 {
            return prg_page(
                cart,
                (i32::from(self.bank) << 1) | i32::from(self.mode >> 4),
                16384,
                addr,
            );
        }
        prg_page(cart, (i32::from(self.bank & 0xC) << 1) | 7, 16384, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // M51WriteBank ($8000-$FFFF)
        if cart.submapper == 1 {
            self.bank = value;
        } else {
            self.bank = value & 0x0F;
            if addr & 0x4000 != 0 {
                self.mode = (self.mode & 2) | (value & 0x10);
            }
        }
        self.update_mirror(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_page(cart, 0, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.bank);
        w.write_u8(self.mode);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.bank = r.read_u8()?;
        self.mode = r.read_u8()?;
        if cart.submapper == 1 {
            self.update_mirror(cart);
        }
        Ok(())
    }
}
