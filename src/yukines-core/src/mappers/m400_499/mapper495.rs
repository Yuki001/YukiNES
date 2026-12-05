//! NES 2.0 mapper 495: N-46 MMC4-style multicart.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{
    code_from_mirroring, pow2_ceil, ChrPage, PageTable, PrgPage,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper495 {
    pages: PageTable,
    reg: [u8; 3],
    chr_regs: [u8; 4],
    latches: [u8; 2],
}

impl Mapper495 {
    pub fn new(cart: &mut CartData) -> Mapper495 {
        let mut pages = PageTable::new(cart);
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages.wram_size = pow2_ceil(cart.wram.len().max(8192));
        let mut board = Mapper495 {
            pages,
            reg: [0; 3],
            chr_regs: [0; 4],
            latches: [0; 2],
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg8(0x8000, i32::from(self.reg[0]));
        self.pages.set_prg8(0xA000, i32::from(self.reg[1]));
        self.pages.set_prg8(0xC000, i32::from(self.reg[2]));
        self.pages.set_prg8(0xE000, 0xFF);
        self.pages.set_chr4(
            0x0000,
            i32::from(self.chr_regs[usize::from(self.latches[0])]),
        );
        self.pages.set_chr4(
            0x1000,
            i32::from(self.chr_regs[usize::from(self.latches[1]) + 2]),
        );
        match self.chr_regs[usize::from(self.latches[0])] >> 6 {
            0 => {
                self.pages.set_mirror_pages([0, 0, 0, 1]);
                self.pages.mirror_code = 4;
            }
            code => {
                let mirror_code = match code {
                    1 => 0,
                    2 => 1,
                    _ => 3,
                };
                self.pages.set_mirror_code(mirror_code);
                self.pages.nt_page = match mirror_code {
                    0 => [0, 0, 1, 1],
                    1 => [0, 1, 0, 1],
                    _ => [1, 1, 1, 1],
                };
            }
        }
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

impl Mapper for Mapper495 {
    fn handles_nametables(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.pages.nt_page = [0; 4];
        self.pages.nt_ram = [0; 2048];
        self.pages.mirror = cart.mirroring;
        self.pages.mirror_code = code_from_mirroring(cart.mirroring);
        self.reg = [0; 3];
        self.chr_regs = [0; 4];
        self.latches = [0; 2];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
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
        if addr >= 0x8000 {
            if addr < 0xE000 {
                self.reg[usize::from((addr >> 13) & 3)] = value;
            } else {
                self.chr_regs[usize::from((addr >> 10) & 3)] = value;
            }
            self.sync(cart);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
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

    fn ppu_clock(&mut self, cart: &mut CartData, addr_bus: u16, _ctx: &PpuBusCtx) {
        if addr_bus & 0x2FF0 == 0xFD0 || addr_bus & 0x2FF0 == 0xFE0 {
            let index = usize::from((addr_bus >> 12) & 1);
            self.latches[index] = u8::from((addr_bus >> 5) & 1 == 0);
            self.sync(cart);
        }
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_nt(addr)
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_nt(addr)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        self.pages.write_nt(addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, true);
        w.write_bytes(&self.reg);
        w.write_bytes(&self.chr_regs);
        w.write_bytes(&self.latches);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, true)?;
        r.read_into(&mut self.reg)?;
        r.read_into(&mut self.chr_regs)?;
        r.read_into(&mut self.latches)?;
        Ok(())
    }
}
