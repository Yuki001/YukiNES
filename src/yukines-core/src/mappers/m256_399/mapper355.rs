//! Mapper 355 — 3D-BLOCK with a PIC16C54 (`355.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::common::pic16c54::Pic16c54;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper355 {
    pages: PageTable,
    address: u16,
    pic: Pic16c54,
    pic_enabled: bool,
}

impl Mapper355 {
    pub fn new(cart: &mut CartData) -> Mapper355 {
        let mut board = Mapper355 {
            pages: PageTable::new(cart),
            address: 0,
            pic: Pic16c54::new(),
            pic_enabled: !cart.misc_rom.is_empty(),
        };
        Mapper::power_on(&mut board, cart);
        board
    }
}

impl Mapper for Mapper355 {
    fn irq_line(&self) -> bool {
        self.pic.irq()
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.address = 0;
        self.pic = Pic16c54::new();
        self.pic.reset(true);
        self.pages.set_prg32(0x8000, 0);
        self.pages.set_chr8(0);
        self.pages.apply_mirror(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.address = 0;
        self.pic.reset(false);
        self.pages.apply_mirror(cart);
    }

    fn clear_irq_line(&mut self) {
        self.pic.clear_irq();
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.address = addr;
        if addr < 0x8000 {
            ctx.open_bus
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            ctx.open_bus
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        self.address = addr;
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.address = addr;
        ctx.open_bus
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        self.address = addr;
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.address = addr;
        ctx.open_bus
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        self.address = addr;
    }

    fn cpu_tick(&mut self, cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.pic_enabled {
            self.pic.run(&cart.misc_rom, self.address);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u16(self.address);
        w.write_bool(self.pic_enabled);
        self.pic.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.address = r.read_u16()?;
        self.pic_enabled = r.read_bool()?;
        self.pic.load(r)?;
        Ok(())
    }
}
