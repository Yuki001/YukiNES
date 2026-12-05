//! NES 2.0 mapper 476: Croaky Karaoke.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{pow2_ceil, ChrPage, PageTable, PrgPage};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper476 {
    pages: PageTable,
    reg: [u8; 4],
}

impl Mapper476 {
    pub fn new(cart: &mut CartData) -> Mapper476 {
        let mut pages = PageTable::new(cart);
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages.wram_size = pow2_ceil(cart.wram.len().max(8192));
        let mut board = Mapper476 { pages, reg: [0; 4] };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        if self.reg[2] & 0x04 != 0 {
            self.pages.set_prg32(0x8000, i32::from(self.reg[0]));
        } else {
            self.pages.set_prg16(0x8000, i32::from(self.reg[0]));
            self.pages.set_prg16(0xC000, i32::from(self.reg[0]));
        }
        self.pages.set_chr8(0);
        self.pages
            .set_mirror_code(if self.reg[2] & 0x01 != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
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

impl Mapper for Mapper476 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn remaps_controller_ports(&self) -> bool {
        true
    }

    fn cpu_read_controller(&mut self, addr: u16, pad1: u8) -> Option<u8> {
        let value = if addr == 0x4016 {
            u8::from(pad1 & 0x09 != 0) | (u8::from(pad1 & 0x06 != 0) << 1)
        } else {
            (u8::from(pad1 & 0x20 != 0) << 3)
                | (u8::from(pad1 & 0x10 != 0) << 1)
                | (u8::from(pad1 & 0x40 != 0) << 2)
                | (u8::from(pad1 & 0x80 != 0) << 4)
        };
        Some(value)
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.reg = [0; 4];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = [0; 4];
        self.sync(cart);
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
        if (0x5000..=0x5FFF).contains(&addr) {
            self.reg[usize::from((addr >> 8) & 3)] = value;
            self.sync(cart);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        self.cpu_write(cart, addr, value, ctx);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn cpu_write_wram(
        &mut self,
        _cart: &mut CartData,
        _addr: u16,
        _value: u8,
        _ctx: &CpuBusCtx,
    ) {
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
