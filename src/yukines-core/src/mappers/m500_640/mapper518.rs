//! NES 2.0 mapper 518: Subor SB96.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{
    code_from_mirroring, pow2_ceil, ChrPage, PageTable, PrgPage,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper518 {
    pages: PageTable,
    reg: [u8; 2],
    chr_latch: u8,
}

impl Mapper518 {
    pub fn new(cart: &mut CartData) -> Mapper518 {
        let mut pages = PageTable::new(cart);
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages.wram_size = pow2_ceil(cart.wram.len().max(8192));
        let mut board = Mapper518 {
            pages,
            reg: [0; 2],
            chr_latch: 0,
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg_ram(0x6000, 0, 8192);
        if self.reg[1] & 0x04 != 0 {
            self.pages.set_prg32(0x8000, i32::from(self.reg[0]));
        } else {
            self.pages.set_prg16(0x8000, i32::from(self.reg[0]));
            self.pages.set_prg16(0xC000, 0);
        }
        self.pages.set_chr4(
            0x0000,
            if self.reg[1] & 0x02 != 0 {
                i32::from(self.chr_latch)
            } else {
                0
            },
        );
        self.pages.set_chr4(0x1000, 1);
        self.pages
            .set_mirror_code(if self.reg[1] & 0x01 != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }

    fn read_exp(&self, addr: u16, open_bus: u8) -> u8 {
        match (addr >> 8) & 7 {
            3 => 0x8F,
            6 => 0x00,
            _ => open_bus,
        }
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if matches!((addr >> 8) & 7, 0 | 2) {
            self.reg[usize::from((addr >> 9) & 1)] = value;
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

impl Mapper for Mapper518 {
    fn inhibit_frame_irq_on_boot(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.pages.mirror = cart.mirroring;
        self.pages.mirror_code = code_from_mirroring(cart.mirroring);
        self.reg = [0; 2];
        self.chr_latch = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = [0; 2];
        self.chr_latch = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x4020..0x6000).contains(&addr) {
            self.read_exp(addr, ctx.open_bus)
        } else if addr >= 0x6000 {
            self.pages.read_prg(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x4020..0x6000).contains(&addr) {
            self.write_reg(cart, addr, value);
        } else if (0x6000..0x8000).contains(&addr) {
            self.pages.write_prg_wram(cart, addr, value);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_reg(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.pages.write_prg_wram(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.write_chr(cart, addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, addr_bus: u16, _ctx: &PpuBusCtx) {
        if addr_bus & 0x2000 != 0 && addr_bus & 0x23C0 < 0x23C0 {
            let shift = 10 + if self.reg[1] & 0x01 != 0 { 1 } else { 0 };
            self.chr_latch = ((addr_bus >> shift) & 1) as u8;
            self.pages.set_chr4(
                0x0000,
                if self.reg[1] & 0x02 != 0 {
                    i32::from(self.chr_latch)
                } else {
                    0
                },
            );
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
        w.write_u8(self.chr_latch);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        self.chr_latch = r.read_u8()?;
        Ok(())
    }
}
