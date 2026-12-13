//! NES 2.0 mapper 535: LH53 FDS conversion.
//!
//! Fixed PRG layout with a single 8 KiB bank register at `$F000-$FFFF`, four
//! 2 KiB work-RAM windows at `$B800-$D7FF`, a periodic CPU-cycle IRQ gated by
//! `$E000-$EFFF` and the FDS sound register file in `$4020-$5FFF`.

use crate::error::EmuResult;
use crate::mappers::common::fds_regs::FdsRegs;
use crate::mappers::common::page_table::{pow2_ceil, ChrSrc, PageTable};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper535 {
    pages: PageTable,
    /// `reg`: PRG bank mapped at `$6000-$7FFF`.
    chr_latch: u8,
    /// `IRQa`: `$02` enables the periodic IRQ.
    irq_gate: u8,
    /// `IRQCount`.
    irq_count: i32,
    irq: bool,
    fds: FdsRegs,
}

impl Mapper535 {
    pub fn new(cart: &mut CartData) -> Mapper535 {
        let mut mapper = Mapper535 {
            pages: Self::new_pages(cart),
            chr_latch: 0,
            irq_gate: 0,
            irq_count: 0,
            irq: false,
            fds: FdsRegs::default(),
        };
        mapper.power_on(cart);
        mapper
    }

    fn new_pages(cart: &CartData) -> PageTable {
        let mut pages = PageTable::new(cart);
        pages.wram_size = 8192;
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_chr8(0);
        self.pages.set_prg8(0x6000, i32::from(self.chr_latch));
        self.pages.set_prg8(0x8000, 0x0C);
        self.pages.set_prg4(0xA000, 0x1A);
        self.pages.set_prg2(0xB000, 0x36);
        self.pages.set_prg_ram(0xB800, 4, 2048);
        self.pages.set_prg_ram(0xC000, 5, 2048);
        self.pages.set_prg_ram(0xC800, 6, 2048);
        self.pages.set_prg_ram(0xD000, 7, 2048);
        self.pages.set_prg2(0xD800, 0x3B);
        self.pages.set_prg8(0xE000, 0x0F);
        self.pages.apply_mirror(cart);
    }

    fn write_wram(&self, cart: &mut CartData, index: usize, value: u8) {
        let index = index & self.pages.wram_size.saturating_sub(1);
        if let Some(cell) = cart.wram.get_mut(index) {
            *cell = value;
        }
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

impl Mapper for Mapper535 {
    fn peek_low(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> Option<u8> {
        Some(self.peek_cpu(cart, addr, ctx))
    }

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
        self.chr_latch = 0;
        self.irq_gate = 0;
        self.irq_count = 0;
        self.irq = false;
        self.fds = FdsRegs::power_on();
        self.sync(cart);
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
            0x4020..=0x5FFF => self.fds.write(addr, value),
            0xB800..=0xD7FF => self.write_wram(cart, usize::from(addr - 0xB800), value),
            0xE000..=0xEFFF => {
                self.irq_gate = value & 0x02;
                self.irq_count = 0;
                if self.irq_gate == 0 {
                    self.irq = false;
                }
            }
            0xF000..=0xFFFF => {
                self.chr_latch = value;
                self.sync(cart);
            }
            _ => {}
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
        if self.irq_gate != 0 {
            self.irq_count = self.irq_count.wrapping_add(1);
            if self.irq_count > 7560 {
                self.irq = true;
            }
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
        w.write_u8(self.chr_latch);
        w.write_u8(self.irq_gate);
        w.write_i32(self.irq_count);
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
        self.chr_latch = r.read_u8()?;
        self.irq_gate = r.read_u8()?;
        self.irq_count = r.read_i32()?;
        self.irq = r.read_bool()?;
        self.fds.load(r)
    }
}
