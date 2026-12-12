//! Mapper 309 — LH51 (`lh51.c`).

use crate::error::EmuResult;
use crate::mappers::common::fds_regs::FdsRegs;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper309 {
    pages: PageTable,
    reg: u8,
    mirr: u8,
    fds: FdsRegs,
}

impl Mapper309 {
    pub fn new(cart: &mut CartData) -> Mapper309 {
        let mut board = Mapper309 {
            pages: PageTable::new(cart),
            reg: 0,
            mirr: 0,
            fds: FdsRegs::default(),
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_chr8(0);
        self.pages.set_prg_ram(0x6000, 0, 8192);
        self.pages.set_prg8(0x8000, i32::from(self.reg & 0x0F));
        self.pages.set_prg8(0xA000, 13);
        self.pages.set_prg8(0xC000, 14);
        self.pages.set_prg8(0xE000, 15);
        self.pages.set_mirror_code(((self.mirr >> 3) & 1) ^ 1);
        self.pages.apply_mirror(cart);
    }

    fn read_exp(&self, addr: u16, open_bus: u8) -> u8 {
        match addr {
            0x4040..=0x407F | 0x4090 | 0x4092 => self.fds.read(addr, open_bus),
            _ => open_bus,
        }
    }
}

impl Mapper for Mapper309 {
    crate::mappers::common::fds_regs::fds_audio!();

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
        self.reg = 0;
        self.mirr = 0;
        self.fds = FdsRegs::power_on();
        self.sync(cart);
        self.pages.set_chr8(0);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pages.apply_mirror(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            self.read_exp(addr, ctx.open_bus)
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.cpu_write_exp(cart, addr, value, ctx);
        } else if addr < 0x8000 {
            self.pages.write_prg_wram(cart, addr, value);
        } else {
            match addr & 0xF000 {
                0x8000 => {
                    self.reg = value;
                    self.sync(cart);
                }
                0xF000 => {
                    self.mirr = value;
                    self.sync(cart);
                }
                _ => {}
            }
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.fds.write(addr, value);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.pages.write_prg_wram(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u8(self.reg);
        w.write_u8(self.mirr);
        self.fds.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.reg = r.read_u8()?;
        self.mirr = r.read_u8()?;
        self.fds.load(r)?;
        Ok(())
    }
}
