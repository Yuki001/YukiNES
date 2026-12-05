//! Mapper 272 — Boku Dracula-kun bootleg (`272.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper272 {
    pages: PageTable,
    reg: [u8; 2],
    chr_latch: [u8; 8],
    mirr: u8,
    pal_mirr: u8,
    last_pa13: u8,
    pa13_line_edge: u8,
    irq: bool,
    irq_a: u8,
    irq_count: u16,
}

impl Mapper272 {
    pub fn new(cart: &mut CartData) -> Mapper272 {
        let mut board = Mapper272 {
            pages: PageTable::new(cart),
            reg: [0; 2],
            chr_latch: [0; 8],
            mirr: 0,
            pal_mirr: 0,
            last_pa13: 0,
            pa13_line_edge: 0,
            irq: false,
            irq_a: 0,
            irq_count: 0,
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg8(0x8000, i32::from(self.reg[0]));
        self.pages.set_prg8(0xA000, i32::from(self.reg[1]));
        self.pages.set_prg16(0xC000, -1);
        for slot in 0..8u16 {
            let bank = i32::from(self.chr_latch[usize::from(slot)]);
            self.pages.set_chr1(slot << 10, bank);
        }
        let code = match self.pal_mirr {
            2 => 2,
            3 => 3,
            _ => {
                if self.mirr != 0 {
                    0
                } else {
                    1
                }
            }
        };
        self.pages.set_mirror_code(code);
        self.pages.apply_mirror(cart);
    }

    fn pa13(&mut self, level: u8) {
        if self.last_pa13 == 1 && level == 0 && self.irq_a != 0 {
            self.pa13_line_edge = 1;
            self.irq_count = self.irq_count.wrapping_add(1);
            if self.irq_count == 84 {
                self.irq_count = 0;
                self.irq = true;
            }
        }
        self.last_pa13 = level;
    }
}

impl Mapper for Mapper272 {
    fn irq_line(&self) -> bool {
        self.irq
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.pages.chr_chip_ram = self.pages.chr_units == 0;
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.reg = [0; 2];
        self.chr_latch = [0; 8];
        self.mirr = 0;
        self.pal_mirr = 0;
        self.last_pa13 = 0;
        self.pa13_line_edge = 0;
        self.irq = false;
        self.irq_a = 0;
        self.irq_count = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = [0; 2];
        self.chr_latch = [0; 8];
        self.mirr = 0;
        self.pal_mirr = 0;
        self.last_pa13 = 0;
        self.irq_count = 0;
        self.irq_a = 0;
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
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

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        let mixed = u32::from(addr) & 0xF003;
        match mixed {
            0x8000..=0x8003 => self.reg[0] = value,
            0x9000..=0x9003 => self.mirr = value & 1,
            0xA000..=0xA003 => self.reg[1] = value,
            0xB000..=0xE003 => {
                let group = ((mixed >> 12) - 0xB) as usize;
                let sub = (mixed & 3) as usize;
                let index = group * 2 + (sub >> 1);
                if (sub & 1) == 0 {
                    self.chr_latch[index] = (self.chr_latch[index] & 0xF0) | (value & 0x0F);
                } else {
                    self.chr_latch[index] = (self.chr_latch[index] & 0x0F) | ((value & 0x0F) << 4);
                }
            }
            _ => {}
        }
        match addr & 0xC00C {
            0x8004 => self.pal_mirr = value & 3,
            0x800C => self.irq = true,
            0xC004 => self.irq = false,
            0xC008 => self.irq_a = 1,
            0xC00C => {
                self.irq_a = 0;
                self.irq_count = 0;
                self.irq = false;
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

    fn ppu_clock(&mut self, _cart: &mut CartData, addr_bus: u16, ctx: &PpuBusCtx) {
        let level = ((addr_bus >> 13) & 1) as u8;
        if ctx.render_enabled {
            self.pa13(level);
        } else if ctx.dot == 0 {
            self.pa13_line_edge = 0;
            self.pa13(level);
        } else if ctx.dot == 1 {
            let already = u16::from(self.pa13_line_edge);
            for _ in 0..42u16.saturating_sub(already) {
                self.pa13(1);
                self.pa13(0);
            }
            self.pa13(1);
            self.pa13_line_edge = 0;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
        w.write_bytes(&self.chr_latch);
        w.write_u8(self.mirr);
        w.write_u8(self.pal_mirr);
        w.write_u8(self.last_pa13);
        w.write_u8(self.pa13_line_edge);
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
        r.read_into(&mut self.chr_latch)?;
        self.mirr = r.read_u8()?;
        self.pal_mirr = r.read_u8()?;
        self.last_pa13 = r.read_u8()?;
        self.pa13_line_edge = r.read_u8()?;
        self.irq = r.read_bool()?;
        self.irq_a = r.read_u8()?;
        self.irq_count = r.read_u16()?;
        Ok(())
    }
}
