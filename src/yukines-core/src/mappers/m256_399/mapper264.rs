//! Mapper 264 — YOKO (`83_264.c`).

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::{CartData, RomQuirk};
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper264 {
    pages: PageTable,
    submapper: u8,
    reg: [u8; 16],
    scratch: [u8; 4],
    flags: u8,
    pad: u8,
    dip_switch: u8,
    irq: bool,
}

impl Mapper264 {
    pub fn new(cart: &mut CartData) -> Mapper264 {
        let mut board = Mapper264 {
            pages: PageTable::new(cart),
            submapper: cart.submapper,
            reg: [0; 16],
            scratch: [0; 4],
            flags: 0,
            pad: 0,
            dip_switch: 0,
            irq: false,
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let and = 0x0Fu32;
        let reg0 = u32::from(self.reg[0]);
        let outer = (reg0 << 1) & !and;
        match self.reg[1] & 0x18 {
            0x00 => {
                self.pages.set_prg16(0x8000, i32::from(self.reg[0]));
                self.pages.set_prg16(0xC000, (reg0 | (and >> 1)) as i32);
            }
            0x08 => {
                self.pages.set_prg16(0x8000, i32::from(self.reg[0]));
                self.pages.set_prg16(0xC000, i32::from(self.reg[0]));
            }
            _ => {
                self.pages
                    .set_prg8(0x8000, (outer | u32::from(self.reg[4]) & and) as i32);
                self.pages
                    .set_prg8(0xA000, (outer | u32::from(self.reg[5]) & and) as i32);
                self.pages
                    .set_prg8(0xC000, (outer | u32::from(self.reg[6]) & and) as i32);
                self.pages.set_prg8(0xE000, (outer | 0xFF & and) as i32);
            }
        }
        self.pages
            .set_prg8(0x6000, (outer | u32::from(self.reg[7]) & and) as i32);
        self.pages.set_chr2(0x0000, i32::from(self.reg[8]));
        self.pages.set_chr2(0x0800, i32::from(self.reg[9]));
        self.pages.set_chr2(0x1000, i32::from(self.reg[14]));
        self.pages.set_chr2(0x1800, i32::from(self.reg[15]));
        self.pages.set_mirror_code(match self.reg[1] & 0x03 {
            0 => 1,
            1 => 0,
            2 => 2,
            _ => 3,
        });
        self.pages.apply_mirror(cart);
    }

    fn clock_counter(&mut self) {
        let counter = u16::from(self.reg[2]) | (u16::from(self.reg[3]) << 8);
        if (self.flags & 0x80) == 0 || counter == 0 {
            return;
        }
        let next = if (self.reg[1] & 0x40) != 0 {
            counter.wrapping_sub(1)
        } else {
            counter.wrapping_add(1)
        };
        if next == 0 {
            self.irq = true;
            self.flags &= !0x80;
        }
        self.reg[2] = next as u8;
        self.reg[3] = (next >> 8) as u8;
    }

    fn read_exp(&self, addr: u16, _open_bus: u8) -> u8 {
        if (addr & 0x400) != 0 {
            self.scratch[usize::from(addr & 3)]
        } else {
            self.pad
        }
    }

    fn read_low(&self, cart: &CartData, addr: u16, open_bus: u8) -> u8 {
        if self.submapper == 2 || (self.reg[1] & 0x20) != 0 {
            self.pages.read_prg(cart, addr)
        } else {
            open_bus
        }
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.submapper == 2 || (self.reg[1] & 0x20) != 0 {
            self.pages.write_prg_wram(cart, addr, value);
        }
    }
}

impl Mapper for Mapper264 {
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
        self.pages.chr_chip_ram = self.pages.chr_units == 0;
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.reg = [0; 16];
        self.scratch = [0; 4];
        self.flags = 0;
        self.pad = if cart.quirk == RomQuirk::RegionSolderPad {
            u8::from(cart.tv_system != 1)
        } else {
            0
        };
        self.irq = false;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = [0; 16];
        if cart.quirk == RomQuirk::RegionSolderPad {
            self.pad = u8::from(cart.tv_system != 1);
        } else {
            self.pad = self.pad.wrapping_add(1);
        }
        self.irq = false;
        self.flags = 0;
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.dip_switch = value;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            self.read_exp(addr, ctx.open_bus)
        } else if addr < 0x8000 {
            self.read_low(cart, addr, ctx.open_bus)
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            self.read_exp(addr, ctx.open_bus)
        } else if addr < 0x8000 {
            self.read_low(cart, addr, ctx.open_bus)
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.cpu_write_exp(cart, addr, value, _ctx);
        } else if addr < 0x8000 {
            self.write_low(cart, addr, value);
        } else {
            let a = ((u32::from(addr) >> 2) & !0x3Fu32) | (u32::from(addr) & 0x3F);
            match a & 0x318 {
                0x000 | 0x008 | 0x010 | 0x018 | 0x100 | 0x108 | 0x110 | 0x118 => {
                    self.reg[((a >> 8) & 1) as usize] = value;
                    self.sync(cart);
                }
                0x200 | 0x208 | 0x210 | 0x218 => {
                    self.reg[(2 | (a & 1)) as usize] = value;
                    if (a & 1) != 0 {
                        self.flags = (self.flags & !0x80) | (self.reg[1] & 0x80);
                    } else {
                        self.irq = false;
                    }
                }
                0x300 | 0x308 => {
                    self.reg[(4 | (a & 3)) as usize] = value;
                    self.sync(cart);
                }
                0x310 => {
                    self.reg[(8 | (a & 7)) as usize] = value;
                    self.sync(cart);
                }
                0x318 => self.flags = (self.flags & !0x40) | (value & 0x40),
                _ => {}
            }
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x5000..0x6000).contains(&addr) {
            self.scratch[usize::from(addr & 3)] = value;
        }
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr, ctx.open_bus)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if (self.flags & 0x40) == 0 {
            self.clock_counter();
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() && (self.flags & 0x40) != 0 {
            for _ in 0..8 {
                self.clock_counter();
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
        w.write_bytes(&self.scratch);
        w.write_u8(self.flags);
        w.write_u8(self.pad);
        w.write_u8(self.dip_switch);
        w.write_bool(self.irq);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        r.read_into(&mut self.scratch)?;
        self.flags = r.read_u8()?;
        self.pad = r.read_u8()?;
        self.dip_switch = r.read_u8()?;
        self.irq = r.read_bool()?;
        Ok(())
    }
}
