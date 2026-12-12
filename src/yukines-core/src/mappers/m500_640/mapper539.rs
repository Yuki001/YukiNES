//! NES 2.0 mapper 539: Kid Icarus (Parthena) FDS conversion.
//!
//! One PRG bank register at `$A000`, a mirroring bit at the `$F0xx` addresses
//! with bits 0, 2 and 5 set, a sparse work-RAM decode spread over
//! `$6000-$65FF`, `$8200-$82FF`, `$C000-$D1FF` and `$DF00-$DFFF`, plus the FDS
//! sound register file in `$4020-$5FFF`.

use crate::error::EmuResult;
use crate::mappers::common::fds_regs::FdsRegs;
use crate::mappers::common::page_table::{pow2_ceil, ChrSrc, PageTable};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// High bytes of the CPU addresses the board maps to its own work RAM.
const RAM_PAGES: [u8; 24] = [
    0x60, 0x62, 0x64, 0x65, 0x82, 0xC0, 0xC1, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA,
    0xCB, 0xCC, 0xCD, 0xCE, 0xCF, 0xD0, 0xD1, 0xDF,
];

pub struct Mapper539 {
    pages: PageTable,
    /// `preg`: 8 KiB PRG bank at `$A000`.
    reg: [u8; 2],
    fds: FdsRegs,
}

impl Mapper539 {
    pub fn new(cart: &mut CartData) -> Mapper539 {
        let mut mapper = Mapper539 {
            pages: Self::new_pages(cart),
            reg: [0; 2],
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
        self.pages.set_prg8(0x6000, 13);
        self.pages.set_prg8(0x8000, 12);
        self.pages.set_prg8(0xA000, i32::from(self.reg[0]));
        self.pages.set_prg8(0xC000, 14);
        self.pages.set_prg8(0xE000, 15);
        self.pages.set_chr8(0);
        self.pages
            .set_mirror_code(if self.reg[1] & 0x08 != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }

    /// `GetWRAMAddress`.
    fn wram_address(&self, addr: u16) -> u16 {
        (addr & 0x1FFF)
            | if addr < 0xC000 { 0x1000 } else { 0 }
            | if addr < 0x8000 { 0x0800 } else { 0 }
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

    fn read_board(&self, cart: &CartData, addr: u16) -> u8 {
        if RAM_PAGES.contains(&((addr >> 8) as u8)) {
            self.read_wram(cart, usize::from(self.wram_address(addr)))
        } else {
            self.pages.read_prg(cart, addr)
        }
    }

    fn write_board(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if RAM_PAGES.contains(&((addr >> 8) as u8)) {
            let index = usize::from(self.wram_address(addr));
            self.write_wram(cart, index, value);
            return;
        }
        match addr & 0xF000 {
            0xA000 => {
                self.reg[0] = value;
                self.sync(cart);
            }
            0xF000 => {
                if addr & 0x0025 == 0x0025 {
                    self.reg[1] = value;
                    self.sync(cart);
                }
            }
            _ => {}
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

impl Mapper for Mapper539 {
    crate::mappers::common::fds_regs::fds_audio!();

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = Self::new_pages(cart);
        self.reg = [0; 2];
        self.fds = FdsRegs::power_on();
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4020..=0x5FFF => self.fds.read(addr, ctx.open_bus),
            0x6000..=0xFFFF => self.read_board(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4020..=0x5FFF => self.fds.read(addr, ctx.open_bus),
            0x6000..=0x7FFF => self.read_board(cart, addr),
            0x8000..=0xFFFF => self.pages.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x4020..=0x5FFF => self.fds.write(addr, value),
            0x6000..=0xFFFF => self.write_board(cart, addr, value),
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
        self.read_board(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_board(cart, addr, value);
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
        self.fds.load(r)
    }
}
