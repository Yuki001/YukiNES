//! Mapper 357 — Bit Corp 4-in-1 (`357.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

const BITCORP_BANKS: [u8; 8] = [4, 3, 5, 3, 6, 3, 7, 3];
const BITCORP_OUTER: [u8; 4] = [0x00, 0x08, 0x10, 0x18];

pub struct Mapper357 {
    pages: PageTable,
    reg: [u8; 3],
    dip: u8,
    irq: bool,
    irq_a: u8,
    irq_count: u16,
}

impl Mapper357 {
    pub fn new(cart: &mut CartData) -> Mapper357 {
        let mut board = Mapper357 {
            pages: PageTable::new(cart),
            reg: [0; 3],
            dip: 0,
            irq: false,
            irq_a: 0,
            irq_count: 0,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        if self.dip == 0 {
            self.pages.set_prg4(0x5000, 16);
            self.pages
                .set_prg8(0x6000, if self.reg[1] != 0 { 0 } else { 2 });
            self.pages.set_prg8(0x8000, 1);
            self.pages.set_prg8(0xA000, 0);
            self.pages.set_prg8(
                0xC000,
                i32::from(BITCORP_BANKS[usize::from(self.reg[0] & 7)]),
            );
            self.pages
                .set_prg8(0xE000, if self.reg[1] != 0 { 8 } else { 10 });
        } else {
            let outer = BITCORP_OUTER[usize::from(self.dip & 3)];
            self.pages.set_prg16(0x8000, i32::from(outer | self.reg[2]));
            self.pages.set_prg16(0xC000, i32::from(outer | 7));
        }
        self.pages.set_chr8(0);
        self.pages
            .set_mirror_code(if self.dip == 3 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper357 {
    fn irq_line(&self) -> bool {
        self.irq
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
        self.reg = [0; 3];
        self.dip = 0;
        self.irq = false;
        self.irq_a = 0;
        self.irq_count = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.irq_a = 0;
        self.irq_count = 0;
        self.dip = (self.dip + 1) & 3;
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.dip = value & 3;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x4022 => {
                self.reg[0] = value & 7;
                self.sync(cart);
            }
            0x4120 => {
                self.reg[1] = value & 1;
                self.sync(cart);
            }
            0x4122 => {
                self.irq_a = value & 1;
                if self.irq_a == 0 {
                    self.irq_count = 0;
                    self.irq = false;
                }
            }
            0x8000..=0xFFFF => {
                self.reg[2] = value & 7;
                self.sync(cart);
            }
            _ => {}
        }
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        self.cpu_write(cart, addr, value, ctx);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_a != 0 {
            if self.irq_count < 4096 {
                self.irq_count = self.irq_count.wrapping_add(1);
            } else {
                self.irq_a = 0;
                self.irq = true;
            }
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
        w.write_bytes(&self.reg);
        w.write_u8(self.dip);
        w.write_bool(self.irq);
        w.write_u8(self.irq_a);
        w.write_u16(self.irq_count);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        self.dip = r.read_u8()?;
        self.irq = r.read_bool()?;
        self.irq_a = r.read_u8()?;
        self.irq_count = r.read_u16()?;
        Ok(())
    }
}
