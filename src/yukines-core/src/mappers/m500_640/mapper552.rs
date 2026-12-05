//! NES 2.0 mapper 552: Taito X1-017.
//!
//! Eight CHR registers plus a swap bit and three PRG registers, all at
//! `$7EF0-$7EFC`. The low six bits of each PRG bank register arrive bit
//! reversed, and `$E000` is fixed to the last 8 KiB bank.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{pow2_ceil, ChrSrc, PageTable};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper552 {
    pages: PageTable,
    /// `regs[0..9]`: `reg[9]` holds `ctrl` (CHR swap in bit 1, mirroring in bit 0).
    reg: [u8; 10],
}

impl Mapper552 {
    pub fn new(cart: &mut CartData) -> Mapper552 {
        let mut mapper = Mapper552 {
            pages: Self::new_pages(cart),
            reg: [0; 10],
        };
        mapper.power_on(cart);
        mapper
    }

    fn new_pages(cart: &CartData) -> PageTable {
        let mut pages = PageTable::new(cart);
        pages.wram_size = pow2_ceil(cart.wram.len().max(8192));
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages
    }

    /// `prgBits`: reverse the low six bits of a PRG bank register.
    fn prg_bits(value: u8) -> i32 {
        i32::from(
            (value >> 5 & 0x01)
                | (value >> 3 & 0x02)
                | (value >> 1 & 0x04)
                | (value << 1 & 0x08)
                | (value << 3 & 0x10)
                | (value << 5 & 0x20),
        )
    }

    fn sync(&mut self, cart: &mut CartData) {
        let swap = u16::from(self.reg[9] & 2) << 11;
        self.pages.set_chr2(swap, i32::from(self.reg[0] >> 1));
        self.pages
            .set_chr2(0x0800 ^ swap, i32::from(self.reg[1] >> 1));
        self.pages.set_chr1(0x1000 ^ swap, i32::from(self.reg[2]));
        self.pages.set_chr1(0x1400 ^ swap, i32::from(self.reg[3]));
        self.pages.set_chr1(0x1800 ^ swap, i32::from(self.reg[4]));
        self.pages.set_chr1(0x1C00 ^ swap, i32::from(self.reg[5]));
        self.pages.set_prg_ram(0x6000, 0, 8192);
        self.pages.set_prg8(0x8000, Self::prg_bits(self.reg[6]));
        self.pages.set_prg8(0xA000, Self::prg_bits(self.reg[7]));
        self.pages.set_prg8(0xC000, Self::prg_bits(self.reg[8]));
        self.pages.set_prg8(0xE000, 0xFF);
        self.pages.set_mirror_code(self.reg[9] & 1);
        self.pages.apply_mirror(cart);
    }

    /// `$7EF0-$7EFC` (`M82Write`).
    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr <= 0x7EF5 {
            self.reg[usize::from(addr & 7)] = value;
        } else {
            match addr {
                0x7EF6 => self.reg[9] = value & 3,
                0x7EFA => self.reg[6] = value,
                0x7EFB => self.reg[7] = value,
                0x7EFC => self.reg[8] = value,
                _ => {}
            }
        }
        self.sync(cart);
    }

    fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        match page.src {
            ChrSrc::Cart => cart
                .chr
                .get(page.base + usize::from(addr & 0x3FF))
                .copied()
                .unwrap_or(0xFF),
            ChrSrc::Zero => 0,
        }
    }

    fn write_chr(&self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        if page.src == ChrSrc::Cart && page.writable {
            if let Some(cell) = cart.chr.get_mut(page.base + usize::from(addr & 0x3FF)) {
                *cell = value;
            }
        }
    }
}

impl Mapper for Mapper552 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = Self::new_pages(cart);
        self.reg = [0; 10];
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x6000 {
            self.pages.read_prg(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x6000 {
            self.pages.read_prg(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x6000..0x8000).contains(&addr) {
            if (0x7EF0..=0x7EFC).contains(&addr) {
                self.write_reg(cart, addr, value);
            } else {
                self.pages.write_prg_wram(cart, addr, value);
            }
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x7EF0..=0x7EFC).contains(&addr) {
            self.write_reg(cart, addr, value);
        } else {
            self.pages.write_prg_wram(cart, addr, value);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)
    }
}
