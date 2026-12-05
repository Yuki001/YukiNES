//! Mapper 286 — BS-5 (`bs-5.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper286 {
    pages: PageTable,
    prg_reg: [u8; 4],
    chr_reg: [u8; 4],
    pad_dip: u8,
    dip_switch: u8,
}

impl Mapper286 {
    pub fn new(cart: &mut CartData) -> Mapper286 {
        let mut board = Mapper286 {
            pages: PageTable::new(cart),
            prg_reg: [0xFF; 4],
            chr_reg: [0; 4],
            pad_dip: 0,
            dip_switch: 0,
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        for slot in 0..4u16 {
            let bank = i32::from(self.prg_reg[usize::from(slot)]);
            self.pages.set_prg8(0x8000 + (slot << 13), bank);
        }
        for slot in 0..4u16 {
            let bank = i32::from(self.chr_reg[usize::from(slot)]);
            self.pages.set_chr2(slot << 11, bank);
        }
        self.pages.set_mirror_code(1);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper286 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.pages.chr_chip_ram = self.pages.chr_units == 0;
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.pad_dip = 0;
        self.prg_reg = [0xFF; 4];
        self.chr_reg = [0; 4];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pad_dip = (self.pad_dip + 1) & 3;
        self.prg_reg = [0xFF; 4];
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad_dip = value & 3;
        self.dip_switch = value;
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
            self.pages.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        let select = ((addr & 0xC00) >> 10) as usize;
        match addr & 0xF000 {
            0x8000 => self.chr_reg[select] = (addr & 0x1F) as u8,
            0xA000 => {
                if (addr & (1 << (self.pad_dip + 4))) != 0 {
                    self.prg_reg[select] = (addr & 0x0F) as u8;
                }
            }
            _ => {}
        }
        self.sync(cart);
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
        w.write_bytes(&self.prg_reg);
        w.write_bytes(&self.chr_reg);
        w.write_u8(self.pad_dip);
        w.write_u8(self.dip_switch);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.prg_reg)?;
        r.read_into(&mut self.chr_reg)?;
        self.pad_dip = r.read_u8()?;
        self.dip_switch = r.read_u8()?;
        Ok(())
    }
}
