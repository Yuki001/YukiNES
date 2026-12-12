//! Mapper 359 — SB-5013 / GCL8050 / 841242C FDS conversion (`359.c`).

use crate::error::EmuResult;
use crate::mappers::common::fds_regs::FdsRegs;
use crate::mappers::common::page_table::{PageTable, HBLANK_DOT};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper359 {
    pages: PageTable,
    reg: [u8; 4],
    creg: [u8; 8],
    ex_regs: [u8; 4],
    fds: FdsRegs,
    irq: bool,
    irq_a: u8,
    irq_latch: u8,
    irq_reload: u8,
    irq_pa12: u8,
    irq_auto_enable: u8,
    irq_count8: u8,
    irq_count16: i16,
}

impl Mapper359 {
    pub fn new(cart: &mut CartData) -> Mapper359 {
        let mut board = Mapper359 {
            pages: PageTable::new(cart),
            reg: [0; 4],
            creg: [0; 8],
            ex_regs: [0; 4],
            fds: FdsRegs::default(),
            irq: false,
            irq_a: 0,
            irq_latch: 0,
            irq_reload: 0,
            irq_pa12: 0,
            irq_auto_enable: 0,
            irq_count8: 0,
            irq_count16: 0,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        let mask = match self.ex_regs[1] & 3 {
            0 => 0x3Fu8,
            1 => 0x1Fu8,
            2 => 0x2Fu8,
            _ => 0x0Fu8,
        };
        let outer = (self.ex_regs[0] & 0x38) << 1;
        self.pages
            .set_prg8(0x6000, i32::from((self.reg[3] & mask) | outer));
        self.pages
            .set_prg8(0x8000, i32::from((self.reg[0] & mask) | outer));
        self.pages
            .set_prg8(0xA000, i32::from((self.reg[1] & mask) | outer));
        self.pages
            .set_prg8(0xC000, i32::from((self.reg[2] & mask) | outer));
        self.pages.set_prg8(0xE000, i32::from(mask | outer));
        if self.pages.chr_chip_ram {
            self.pages.set_chr8(0);
        } else {
            let chr_mask = if (self.ex_regs[1] & 0x40) != 0 {
                0xFF
            } else {
                0x7F
            };
            let chr_outer = u16::from(self.ex_regs[3]) << 7;
            for i in 0..8usize {
                let bank = i32::from(u16::from(self.creg[i] & chr_mask) | chr_outer);
                self.pages.set_chr1((i as u16) << 10, bank);
            }
        }
        if (self.ex_regs[2] & 2) != 0 {
            self.pages.set_mirror_code(2 + (self.ex_regs[2] & 1));
        } else {
            self.pages.set_mirror_code((self.ex_regs[2] & 1) ^ 1);
        }
        self.pages.apply_mirror(cart);
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 0xF000 {
            0x8000 => {
                self.reg[usize::from(addr & 3)] = value;
                self.sync(cart);
            }
            0x9000 => {
                self.ex_regs[usize::from(addr & 3)] = value;
                self.sync(cart);
            }
            0xA000 | 0xB000 => {
                let index = usize::from(((addr >> 10) & 4) | (addr & 3));
                self.creg[index] = value;
                self.sync(cart);
            }
            0xC000 => match addr & 3 {
                0 => {
                    if self.irq_auto_enable != 0 {
                        self.irq_a = 0;
                    }
                    self.irq_count16 =
                        ((self.irq_count16 as u16 & 0xFF00) | u16::from(value)) as i16;
                    self.irq_reload = 1;
                    self.irq = false;
                }
                1 => {
                    if self.irq_auto_enable != 0 {
                        self.irq_a = 1;
                    }
                    self.irq_count16 =
                        ((self.irq_count16 as u16 & 0x00FF) | (u16::from(value) << 8)) as i16;
                    self.irq_latch = value;
                    self.irq = false;
                }
                2 => {
                    self.irq_a = value & 1;
                    self.irq_pa12 = (value & 2) >> 1;
                    self.irq_auto_enable = (value & 4) >> 2;
                    self.irq = false;
                }
                _ => {
                    self.irq_a = value & 1;
                    self.irq = false;
                }
            },
            _ => {}
        }
    }
}

impl Mapper for Mapper359 {
    crate::mappers::common::fds_regs::fds_audio!();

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
        self.reg = [0; 4];
        self.creg = [0; 8];
        self.ex_regs = [0; 4];
        self.fds = FdsRegs::power_on();
        self.irq = false;
        self.irq_a = 0;
        self.irq_latch = 0;
        self.irq_reload = 0;
        self.irq_pa12 = 0;
        self.irq_auto_enable = 0;
        self.irq_count8 = 0;
        self.irq_count16 = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.fds = FdsRegs::power_on();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            self.fds.read(addr, ctx.open_bus)
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.fds.write(addr, value);
        } else if addr >= 0x8000 {
            self.write_rom(cart, addr, value);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.fds.read(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.fds.write(addr, value);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_pa12 == 0 && self.irq_a != 0 && self.irq_count16 != 0 {
            self.irq_count16 = self.irq_count16.wrapping_sub(1);
            if self.irq_count16 <= 0 {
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

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.dot == HBLANK_DOT && self.irq_pa12 != 0 {
            if self.irq_count8 == 0 || self.irq_reload != 0 {
                self.irq_count8 = self.irq_latch;
                self.irq_reload = 0;
            } else {
                self.irq_count8 -= 1;
            }
            if self.irq_count8 == 0 && self.irq_a != 0 {
                self.irq = true;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
        w.write_bytes(&self.creg);
        w.write_bytes(&self.ex_regs);
        self.fds.save(w);
        w.write_bool(self.irq);
        w.write_u8(self.irq_a);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_reload);
        w.write_u8(self.irq_pa12);
        w.write_u8(self.irq_auto_enable);
        w.write_u8(self.irq_count8);
        w.write_i16(self.irq_count16);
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
        r.read_into(&mut self.ex_regs)?;
        self.fds.load(r)?;
        self.irq = r.read_bool()?;
        self.irq_a = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_reload = r.read_u8()?;
        self.irq_pa12 = r.read_u8()?;
        self.irq_auto_enable = r.read_u8()?;
        self.irq_count8 = r.read_u8()?;
        self.irq_count16 = r.read_i16()?;
        Ok(())
    }
}
