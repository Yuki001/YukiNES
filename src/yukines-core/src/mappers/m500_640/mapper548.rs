//! NES 2.0 mapper 548: CTC-15 FDS conversion.
//!
//! The latch at `$4800-$4FFF` selects one of four PRG pages (16 KiB at
//! `$8000`, fixed 3 at `$C000`) and starts/stops a free-running CPU-cycle
//! counter that raises the IRQ on a fixed schedule (FDS disk timing), plus the
//! FDS sound register file in `$4020-$5FFF`.

use crate::error::EmuResult;
use crate::mappers::common::fds_regs::FdsRegs;
use crate::mappers::common::page_table::{pow2_ceil, ChrSrc, PageTable};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper548 {
    pages: PageTable,
    /// `latch` in index 0, `reg` (the mapped bank) in index 1.
    reg: [u8; 2],
    counting: bool,
    counter: u16,
    irq: bool,
    fds: FdsRegs,
}

impl Mapper548 {
    pub fn new(cart: &mut CartData) -> Mapper548 {
        let mut mapper = Mapper548 {
            pages: Self::new_pages(cart),
            reg: [0; 2],
            counting: false,
            counter: 0,
            irq: false,
            fds: FdsRegs::default(),
        };
        mapper.power_on(cart);
        mapper
    }

    fn new_pages(cart: &CartData) -> PageTable {
        let mut pages = PageTable::new(cart);
        pages.wram_size = pow2_ceil(cart.wram.len().max(8192));
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg_ram(0x6000, 0, 8192);
        self.pages.set_prg16(0x8000, i32::from(self.reg[1]));
        self.pages.set_prg16(0xC000, 3);
        self.pages.set_chr8(0);
        self.pages.apply_mirror(cart);
    }

    fn reset_board(&mut self, cart: &mut CartData) {
        self.fds = FdsRegs::power_on();
        self.irq = false;
        self.reg[0] = 0x07;
        self.reg[1] = self.reg[0] ^ 0x05;
        self.counting = false;
        self.counter = 0;
        self.sync(cart);
    }

    fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        match page.src {
            ChrSrc::Cart => cart
                .chr
                .get(page.base + usize::from(addr & 0x3FF))
                .copied()
                .unwrap_or(0xFF),
            ChrSrc::Zero => 0,
        }
    }

    fn write_chr(&self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        if page.src == ChrSrc::Cart && page.writable {
            if let Some(cell) = cart.chr.get_mut(page.base + usize::from(addr & 0x3FF)) {
                *cell = value;
            }
        }
    }
}

impl Mapper for Mapper548 {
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
        self.pages = Self::new_pages(cart);
        self.reg = [0; 2];
        self.counting = false;
        self.counter = 0;
        self.irq = false;
        self.fds = FdsRegs::power_on();
        self.reset_board(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reset_board(cart);
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4020..=0x5FFF => self.fds.read(addr, ctx.open_bus),
            0x6000..=0xFFFF => self.pages.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4020..=0x5FFF => self.fds.read(addr, ctx.open_bus),
            0x6000..=0xFFFF => self.pages.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x4020..=0x5FFF => self.write_exp(cart, addr, value),
            0x6000..=0x7FFF => self.pages.write_prg_wram(cart, addr, value),
            _ => {}
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.fds.read(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.pages.write_prg_wram(cart, addr, value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.counting {
            if self.counter == 23680 {
                self.irq = true;
            } else if self.counter == 24320 {
                self.irq = false;
            }
            self.counter = self.counter.wrapping_add(1);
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
        w.write_bytes(&self.reg);
        w.write_bool(self.counting);
        w.write_u16(self.counter);
        w.write_bool(self.irq);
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
        self.counting = r.read_bool()?;
        self.counter = r.read_u16()?;
        self.irq = r.read_bool()?;
        self.fds.load(r)
    }
}

impl Mapper548 {
    /// `$4020-$5FFF` write: the `$4800` latch, the `$5000` synced bank, or the
    /// FDS sound registers.
    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (0x4800..=0x4FFF).contains(&addr) {
            self.reg[0] = ((addr >> 2) & 0x03 | (addr >> 3) & 0x04) as u8;
            if addr & 0x04 != 0 {
                self.counting = false;
                self.counter = 0;
                self.irq = false;
            } else {
                self.counting = true;
            }
        } else if (0x5000..=0x57FF).contains(&addr) {
            self.reg[1] = self.reg[0] ^ 0x05;
            self.sync(cart);
        } else {
            self.fds.write(addr, value);
        }
    }
}
