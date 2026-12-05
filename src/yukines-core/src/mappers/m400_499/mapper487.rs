//! NES 2.0 mapper 487: AVE NINA-08.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{
    code_from_mirroring, pow2_ceil, ChrPage, PageTable, PrgPage,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper487 {
    pages: PageTable,
    submapper: u8,
    reg: [u8; 2],
}

impl Mapper487 {
    pub fn new(cart: &mut CartData) -> Mapper487 {
        let mut pages = PageTable::new(cart);
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages.wram_size = pow2_ceil(cart.wram.len().max(8192));
        let mut board = Mapper487 {
            pages,
            submapper: cart.submapper,
            reg: [0; 2],
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let mut prg = if self.reg[1] & 0x40 != 0 {
            i32::from((self.reg[0] >> 3) & 0x01)
        } else {
            i32::from(self.reg[1] & 0x01)
        } | i32::from(self.reg[1] & 0x3E);
        let mut chr = i32::from(self.reg[0] & 0x03)
            | if self.reg[1] & 0x40 != 0 {
                i32::from(self.reg[0] & 0x04)
            } else {
                i32::from((self.reg[1] << 2) & 0x04)
            }
            | i32::from((self.reg[1] << 2) & 0xF8);
        if prg & 0x30 != 0 {
            prg -= 0x10;
        }
        if chr & 0xC0 != 0 {
            chr -= 0x40;
        }
        self.pages.set_prg32(0x8000, prg);
        self.pages.set_chr8(chr);
        self.pages
            .set_mirror_code(if self.reg[1] & 0x80 != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }

    fn write_nina(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.submapper == 1 {
            if addr & 0x200 != 0 {
                self.reg[1] = value;
            } else if addr & 0x100 != 0 {
                self.reg[0] = value;
            }
            self.sync(cart);
        } else {
            if addr & 0x100 != 0 {
                if addr & 0x080 != 0 {
                    self.reg[1] = value;
                } else if self.reg[1] & 0x20 == 0 {
                    self.reg[0] = value;
                }
                self.sync(cart);
            }
            self.sync(cart);
        }
    }

    fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        cart.chr
            .get(page.base + usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0xFF)
    }

    fn write_chr(&self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        if page.writable {
            let index = page.base + usize::from(addr & 0x3FF);
            if let Some(cell) = cart.chr.get_mut(index) {
                *cell = value;
            }
        }
    }
}

impl Mapper for Mapper487 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.pages.mirror = cart.mirroring;
        self.pages.mirror_code = code_from_mirroring(cart.mirroring);
        self.reg = [0; 2];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = [0; 2];
        self.sync(cart);
    }

    fn reset_cpu_ram_pokes(&self) -> &'static [u16] {
        &[0x000]
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x8000 {
            self.pages.read_prg(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            if self.reg[1] & 0x20 != 0 {
                self.reg[0] = (value << 3 & 0x08) | (value >> 4 & 0x07);
                self.sync(cart);
            }
        } else if addr >= 0x4020 {
            self.write_nina(cart, addr, value);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_nina(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_nina(cart, addr, value);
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
        r.read_into(&mut self.reg)?;
        Ok(())
    }
}
