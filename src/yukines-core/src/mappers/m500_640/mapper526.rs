//! NES 2.0 mapper 526: BJ-56.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{
    code_from_mirroring, pow2_ceil, ChrPage, PageTable, PrgPage,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper526 {
    pages: PageTable,
    reg: [u8; 4],
    creg: [u8; 8],
    irq: bool,
    irq_count: i32,
}

impl Mapper526 {
    pub fn new(cart: &mut CartData) -> Mapper526 {
        let mut pages = PageTable::new(cart);
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages.wram_size = pow2_ceil(cart.wram.len().max(8192));
        let mut board = Mapper526 {
            pages,
            reg: [0; 4],
            creg: [0; 8],
            irq: false,
            irq_count: 0,
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg_ram(0x6000, 0, 8192);
        self.pages.set_prg8(0x8000, i32::from(self.reg[0]));
        self.pages.set_prg8(0xA000, i32::from(self.reg[1]));
        self.pages.set_prg8(0xC000, i32::from(self.reg[2]));
        self.pages.set_prg8(0xE000, i32::from(self.reg[3]));
        for index in 0..8 {
            self.pages
                .set_chr1((index as u16) << 10, i32::from(self.creg[index]));
        }
        self.pages.set_mirror_code(1);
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

impl Mapper for Mapper526 {
    fn irq_line(&self) -> bool {
        self.irq
    }

    fn wants_cpu_tick(&self) -> bool {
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
        self.reg = [0xFC, 0xFD, 0xFE, 0xFF];
        self.creg = [0; 8];
        self.irq = false;
        self.irq_count = 0;
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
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
            self.pages.write_prg_wram(cart, addr, value);
        } else if (0x8000..=0x800F).contains(&addr) {
            let masked = addr & 0xF00F;
            if masked <= 0x8007 {
                self.creg[usize::from(masked & 7)] = value;
                self.sync(cart);
            } else if masked <= 0x800B {
                self.reg[usize::from(masked & 3)] = value;
                self.sync(cart);
            } else if matches!(masked & 0x0F, 0x0D | 0x0F) {
                self.irq = false;
                self.irq_count = 0;
            }
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.pages.write_prg_wram(cart, addr, value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.irq_count = self.irq_count.wrapping_add(1);
        if self.irq_count & 4096 != 0 {
            self.irq = true;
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
        w.write_bytes(&self.creg);
        w.write_bool(self.irq);
        w.write_i32(self.irq_count);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        r.read_into(&mut self.creg)?;
        self.irq = r.read_bool()?;
        self.irq_count = r.read_i32()?;
        Ok(())
    }
}
