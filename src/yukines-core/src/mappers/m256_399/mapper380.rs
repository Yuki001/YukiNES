//! Mapper 380 — 42 to 80,000 / 970630C (`380.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper380 {
    pages: PageTable,
    submapper: u8,
    latch: u16,
    dip: u8,
}

impl Mapper380 {
    pub fn new(cart: &mut CartData) -> Mapper380 {
        let mut board = Mapper380 {
            pages: PageTable::new(cart),
            submapper: cart.submapper,
            latch: 0,
            dip: 0,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        let kn35a = self.submapper == 1;
        let is4k1 = self.submapper == 2;
        let latch = self.latch;
        if (latch & 0x200) != 0 {
            if (latch & 1) != 0 {
                self.pages.set_prg16(0x8000, i32::from(latch >> 2));
                self.pages.set_prg16(0xC000, i32::from(latch >> 2));
            } else {
                self.pages.set_prg32(0x8000, i32::from(latch >> 3));
            }
        } else {
            self.pages.set_prg16(0x8000, i32::from(latch >> 2));
            let mut high = (latch >> 2) | 7;
            if kn35a && (latch & 0x100) != 0 {
                high |= 8;
            }
            self.pages.set_prg16(0xC000, i32::from(high));
        }
        let mirror_bit = if is4k1 { 0x040 } else { 0x002 };
        self.pages
            .set_mirror_code(if (latch & mirror_bit) != 0 { 0 } else { 1 });
        self.pages.set_chr8(0);
        self.pages.apply_mirror(cart);
    }

    fn read_rom(&self, cart: &CartData, addr: u16) -> u8 {
        if (self.latch & 0x100) != 0 && self.submapper != 1 {
            self.pages
                .read_prg(cart, (addr & !0x0F) | u16::from(self.dip & 0x0F))
        } else {
            self.pages.read_prg(cart, addr)
        }
    }
}

impl Mapper for Mapper380 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.dip = 0;
        self.latch = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.dip = (self.dip + 1) & 0x0F;
        self.latch = 0;
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.dip = value & 0x0F;
        self.sync(cart);
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            ctx.open_bus
        } else {
            self.read_rom(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.latch = addr;
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u16(self.latch);
        w.write_u8(self.dip);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.latch = r.read_u16()?;
        self.dip = r.read_u8()?;
        Ok(())
    }
}
