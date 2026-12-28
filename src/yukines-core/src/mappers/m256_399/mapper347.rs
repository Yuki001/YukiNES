//! Mapper 347 — KS7030 / Doki Doki Panic FDS conversion (`KS7030.c`).

use crate::error::EmuResult;
use crate::mappers::common::fds_regs::FdsRegs;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::{CartData, RomQuirk};
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper347 {
    pages: PageTable,
    reg: [u8; 2],
    fds: FdsRegs,
}

impl Mapper347 {
    pub fn new(cart: &mut CartData) -> Mapper347 {
        let mut board = Mapper347 {
            pages: PageTable::new(cart),
            reg: [0; 2],
            fds: FdsRegs::default(),
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.pages.set_chr8(0);
        self.pages.set_prg32(0x8000, -1);
        // $7000 selects an upper 4 KiB page. A lower page is split between
        // $C000 (first 3 KiB) and $6C00 (last 1 KiB). Early dumps rotated
        // those fragments and stored the $7000 banks first.
        let legacy = cart.quirk == RomQuirk::RotatedPrgFragments;
        let upper = if legacy { 0 } else { 16 };
        let lower = if legacy { 8 } else { 0 };
        self.pages.set_prg4(0x7000, upper + i32::from(self.reg[0] & 7));
        self.pages.set_prg4(0xC000, lower + i32::from(self.reg[1] & 15));
        self.pages.set_mirror_code(((self.reg[0] >> 3) & 1) ^ 1);
        self.pages.apply_mirror(cart);
    }

    fn read_wram(&self, cart: &CartData, index: usize) -> u8 {
        cart.wram
            .get(index & self.pages.wram_size.saturating_sub(1))
            .copied()
            .unwrap_or(0)
    }

    fn write_wram(&self, cart: &mut CartData, index: usize, value: u8) {
        let index = index & self.pages.wram_size.saturating_sub(1);
        if let Some(cell) = cart.wram.get_mut(index) {
            *cell = value;
        }
    }

    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        if (0x6000..=0x6BFF).contains(&addr) {
            self.read_wram(cart, usize::from(addr - 0x6000))
        } else if (0x6C00..=0x6FFF).contains(&addr) {
            let base = if cart.quirk == RomQuirk::RotatedPrgFragments { 0xC000 } else { 0xCC00 };
            self.pages.read_prg(cart, base + (addr - 0x6C00))
        } else if (0x7000..=0x7FFF).contains(&addr) {
            self.pages.read_prg(cart, addr)
        } else {
            0
        }
    }

    fn read_high(&self, cart: &CartData, addr: u16) -> u8 {
        if (0xB800..=0xBFFF).contains(&addr) {
            self.read_wram(cart, 0x0C00 + usize::from(addr - 0xB800))
        } else if (0xC000..=0xCBFF).contains(&addr) {
            let offset = if cart.quirk == RomQuirk::RotatedPrgFragments { 0x400 } else { 0 };
            self.pages.read_prg(cart, addr + offset)
        } else if (0xCC00..=0xD7FF).contains(&addr) {
            self.read_wram(cart, 0x1400 + usize::from(addr - 0xCC00))
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn write_low(&self, cart: &mut CartData, addr: u16, value: u8) {
        if (0x6000..=0x6BFF).contains(&addr) {
            self.write_wram(cart, usize::from(addr - 0x6000), value);
        }
    }

    fn write_high(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (0xB800..=0xBFFF).contains(&addr) {
            self.write_wram(cart, 0x0C00 + usize::from(addr - 0xB800), value);
        } else if (0xCC00..=0xD7FF).contains(&addr) {
            self.write_wram(cart, 0x1400 + usize::from(addr - 0xCC00), value);
        } else if (0x8000..=0x8FFF).contains(&addr) {
            self.reg[0] = (addr & 0x0F) as u8;
            self.sync(cart);
        } else if (0x9000..=0x9FFF).contains(&addr) {
            self.reg[1] = (addr & 0x0F) as u8;
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper347 {
    crate::mappers::common::fds_regs::fds_audio!();

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = PageTable::new(cart);
        self.fds = FdsRegs::power_on();
        self.reg = [0xFF; 2];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.pages.apply_mirror(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            self.fds.read(addr, ctx.open_bus)
        } else if addr < 0x8000 {
            self.read_low(cart, addr)
        } else {
            self.read_high(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.fds.write(addr, value);
        } else if addr < 0x8000 {
            self.write_low(cart, addr, value);
        } else {
            self.write_high(cart, addr, value);
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.fds.read(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.fds.write(addr, value);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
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
        self.fds.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        self.fds.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
