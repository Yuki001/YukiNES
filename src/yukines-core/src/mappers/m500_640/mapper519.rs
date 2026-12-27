//! NES 2.0 mapper 519: EH8813A.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{
    code_from_mirroring, pow2_ceil, ChrPage, PageTable, PrgPage,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper519 {
    pages: PageTable,
    addr_latch: u8,
    data_latch: u8,
    lock_bit: u8,
    hw_mode: u8,
    // Four 4-bit registers, independent of the bank lock and soft reset.
    scratch: [u8; 4],
}

impl Mapper519 {
    pub fn new(cart: &mut CartData) -> Mapper519 {
        let mut pages = PageTable::new(cart);
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages.wram_size = pow2_ceil(cart.wram.len().max(8192));
        let mut board = Mapper519 {
            pages,
            addr_latch: 0,
            data_latch: 0,
            lock_bit: 0,
            hw_mode: 0,
            scratch: [0; 4],
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let prg = i32::from(self.addr_latch & 0x3F);
        self.pages.set_chr8(i32::from(self.data_latch));
        if self.addr_latch & 0x80 != 0 {
            self.pages.set_prg16(0x8000, prg);
            self.pages.set_prg16(0xC000, prg);
        } else {
            self.pages.set_prg32(0x8000, prg >> 1);
        }
        self.pages
            .set_mirror_code(if self.data_latch & 0x80 != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }

    fn read_rom(&self, cart: &CartData, addr: u16) -> u8 {
        if self.addr_latch & 0x40 != 0 {
            self.pages
                .read_prg(cart, (addr & 0xFFF0) | u16::from(self.hw_mode))
        } else {
            self.pages.read_prg(cart, addr)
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

impl Mapper for Mapper519 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.pages.mirror = cart.mirroring;
        self.pages.mirror_code = code_from_mirroring(cart.mirroring);
        self.addr_latch = 0;
        self.data_latch = 0;
        self.lock_bit = 0;
        self.hw_mode = 0;
        self.scratch = [0; 4];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.addr_latch = 0;
        self.data_latch = 0;
        self.lock_bit = 0;
        self.hw_mode = (self.hw_mode + 1) & 0x0F;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x8000 {
            self.read_rom(cart, addr)
        } else {
            self.peek_cpu_exp(cart, addr, ctx)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            if self.lock_bit == 0 {
                self.addr_latch = (addr & 0xFF) as u8;
                self.data_latch = value & 0xFC;
                self.lock_bit = ((addr & 0x100) >> 8) as u8;
            }
            self.data_latch = (self.data_latch & !0x03) | (value & 0x03);
            self.sync(cart);
        } else {
            self.cpu_write_exp(cart, addr, value, ctx);
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x5800..=0x5FFF).contains(&addr) {
            self.scratch[usize::from(addr & 3)]
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x5800..=0x5FFF).contains(&addr) {
            self.scratch[usize::from(addr & 3)] = value & 0x0F;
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
        w.write_u8(self.addr_latch);
        w.write_u8(self.data_latch);
        w.write_u8(self.lock_bit);
        w.write_u8(self.hw_mode);
        w.write_bytes(b"S519");
        w.write_bytes(&self.scratch);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.addr_latch = r.read_u8()?;
        self.data_latch = r.read_u8()?;
        self.lock_bit = r.read_u8()?;
        self.hw_mode = r.read_u8()?;
        if r.consume_prefix(b"S519") {
            for value in &mut self.scratch {
                *value = r.read_u8()? & 0x0F;
            }
        } else {
            self.scratch = [0; 4];
        }
        Ok(())
    }
}
