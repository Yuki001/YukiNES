//! `81-01-31-C`: an MMC3
//! multicart on the ET-4320 PCB with the TKS nametable hooks.
//!
//! The outer latch lives in the MMC3 core's `exp[0]` (`$6000` writes while
//! `$A001` bits 7-6 are `10`) and selects the PRG/CHR OR masks plus one of the
//! two TKS modes:
//!
//! * `exp[0]` bit 4 maps a slot onto the board's 8 KiB CHR-RAM chip,
//!   `exp[0]` bits 5+3 extend the CHR bank with the latch bits 0-2;
//! * `exp[0]` bit 3 installs the `TKSMIR` page table, so each slot's CHR bank
//!   bit 7 selects single-screen low/high CIRAM for the whole board.
//!
//! CHR bank writes always refresh the `TKSMIR[]` entry for the destination
//! slot, and the PPU address-bus hook tracks which slot was fetched last so a
//! `cwrap` can only re-target the mirroring of the slot it just programmed.

use super::{cart_mirroring_from_a000, chr_byte, pages_from_mirroring, BankMap};
use crate::mappers::common::jy_core::mirroring_from_pages;
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::mappers::PpuBusCtx;
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::EmuError;

/// `81-01-31-C` ET-4320 board.
#[derive(Clone, Debug)]
pub struct Bmc810131c {
    map: BankMap,
    chr_is_ram: [bool; 8],
    chr_ram_mask: i32,
    /// `TKSMIR[]`: per-slot CIRAM page selected by the CHR bank bit 7.
    mir: [u8; 8],
    /// `PPUCHRBus`: slot of the last pattern/nametable fetch.
    ppu_chr_bus: u8,
    tks: bool,
    /// `PPU_hook` results feed the 2 KiB CIRAM this board owns.
    nt_ram: Vec<u8>,
    nt_page: [u8; 4],
    /// `setchr1r(0x10, ...)` chip: 8 KiB of board CHR RAM.
    chr_ram: Vec<u8>,
}

impl Bmc810131c {
    /// Creates the board (the 8 KiB CHR-RAM chip is installed by the registry).
    pub fn new(cart: &CartData) -> Bmc810131c {
        Bmc810131c {
            map: BankMap::new(cart),
            chr_is_ram: [false; 8],
            chr_ram_mask: 7,
            mir: [0; 8],
            ppu_chr_bus: 0,
            tks: false,
            nt_ram: vec![0u8; 2048],
            nt_page: pages_from_mirroring(Mirroring::Vertical),
            chr_ram: vec![0u8; 8192],
        }
    }

    fn set_mirroring(&mut self, cart: &mut CartData, mirroring: Mirroring) {
        cart.mirroring = mirroring;
        self.nt_page = pages_from_mirroring(mirroring);
    }

    /// `BMC810131C_PW`.
    fn pwrap(&mut self, core: &Mmc3Core, addr: u16, value: u8) {
        let e = i32::from(core.exp[0]);
        let bank = if (e >> 3) & 1 != 0 {
            i32::from(value & 0x1F) | ((e & 7) << 4)
        } else {
            i32::from(value & 0x0F) | ((e & 7) << 4)
        };
        self.map.set_prg8(addr, bank);
    }

    /// `BMC810131C_CW`.
    fn cwrap(&mut self, core: &Mmc3Core, cart: &mut CartData, addr: i32, value: u8) {
        let e = core.exp[0];
        let slot = ((addr >> 10) & 7) as usize;
        if (e >> 4) & 1 != 0 {
            self.chr_is_ram[slot] = true;
            self.map
                .set_chr1_raw(addr, i32::from(value), self.chr_ram_mask);
        } else if ((e >> 5) & 1) != 0 && ((e >> 3) & 1) != 0 {
            self.chr_is_ram[slot] = false;
            let bank = i32::from(value) | (i32::from(e & 7) << 7);
            self.map.set_chr1(addr, bank);
        } else {
            self.chr_is_ram[slot] = false;
            let bank = i32::from(value & 0x7F) | (i32::from(e & 7) << 7);
            self.map.set_chr1(addr, bank);
        }
        // `TKSMIR[A >> 10]`: `A` is the destination PPU slot
        // `cwrap` (`cbase ^ slot address`), i.e. the address Mmc3Board hands us.
        self.mir[slot] = value >> 7;
        if ((e >> 3) & 1) != 0 && i32::from(self.ppu_chr_bus) == (slot as i32) {
            let mirroring = if (value >> 7) != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            };
            self.set_mirroring(cart, mirroring);
        }
    }

    /// `FixMMC3PRG` + `FixMMC3CHR`.
    fn fix(&mut self, core: &Mmc3Core, cart: &mut CartData) {
        let cmd = core.bank_select as u8;
        if (cmd & 0x40) != 0 {
            self.pwrap(core, 0xC000, core.regs[6]);
            self.pwrap(core, 0x8000, 0xFE);
        } else {
            self.pwrap(core, 0x8000, core.regs[6]);
            self.pwrap(core, 0xC000, 0xFE);
        }
        self.pwrap(core, 0xA000, core.regs[7]);
        self.pwrap(core, 0xE000, 0xFF);

        let cbase = i32::from(cmd & 0x80) << 5;
        let slots = [
            (cbase, core.regs[0] & !1),
            (cbase ^ 0x400, core.regs[0] | 1),
            (cbase ^ 0x800, core.regs[1] & !1),
            (cbase ^ 0xC00, core.regs[1] | 1),
            (cbase ^ 0x1000, core.regs[2]),
            (cbase ^ 0x1400, core.regs[3]),
            (cbase ^ 0x1800, core.regs[4]),
            (cbase ^ 0x1C00, core.regs[5]),
        ];
        for (addr, value) in slots {
            self.cwrap(core, cart, addr, value);
        }
    }

    fn nt_page_for(&self, addr: u16) -> usize {
        let slot = usize::from((addr >> 10) & 3);
        let page = if self.tks {
            self.mir[slot]
        } else {
            self.nt_page[slot]
        };
        usize::from(page)
    }
}

impl Mmc3Variant for Bmc810131c {
    fn handles_nametables(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn read_wram(&self, _core: &Mmc3Core, cart: &CartData, addr: u16, _open_bus: u8) -> u8 {
        cart.wram
            .get(usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if (core.a001b & 0xC0) == 0x80 && (core.exp[0] & 7) == 0 {
            core.exp[0] = (addr & 0x3F) as u8;
            self.fix(core, cart);
        } else {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
        }
    }

    fn cmd_write(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        core.default_cmd_write(cart, addr, value);
        if (addr & 0xE001) == 0xA000 {
            self.nt_page = pages_from_mirroring(cart_mirroring_from_a000(core.a000b));
        }
    }

    fn after_cmd_write(&mut self, core: &Mmc3Core, cart: &mut CartData, _addr: u16) {
        self.fix(core, cart);
    }

    fn peek_prg_override(&self, _core: &Mmc3Core, cart: &CartData, addr: u16) -> Option<u8> {
        Some(self.map.prg_byte(cart, addr))
    }

    fn ppu_read_override(&mut self, _core: &Mmc3Core, cart: &CartData, addr: u16) -> Option<u8> {
        let addr = addr & 0x1FFF;
        let slot = usize::from((addr >> 10) & 7);
        if self.chr_is_ram[slot] {
            return Some(
                self.chr_ram
                    .get(self.map.chr[slot] + usize::from(addr & 0x3FF))
                    .copied()
                    .unwrap_or(0),
            );
        }
        Some(chr_byte(cart, self.map.chr[slot] + usize::from(addr & 0x3FF)))
    }

    fn ppu_write_override(
        &mut self,
        _core: &Mmc3Core,
        _cart: &mut CartData,
        addr: u16,
        value: u8,
    ) -> bool {
        let addr = addr & 0x1FFF;
        let slot = usize::from((addr >> 10) & 7);
        if self.chr_is_ram[slot] {
            let index = self.map.chr[slot] + usize::from(addr & 0x3FF);
            if index < self.chr_ram.len() {
                self.chr_ram[index] = value;
            }
        }
        true
    }

    fn ppu_clock_hook(&mut self, core: &Mmc3Core, cart: &mut CartData, addr: u16) {
        let slot = ((addr & 0x1FFF) >> 10) as u8;
        self.ppu_chr_bus = slot;
        self.tks = (core.exp[0] >> 3) & 1 != 0;
        if self.tks {
            let mirroring = if self.mir[usize::from(slot)] != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            };
            self.set_mirroring(cart, mirroring);
        }
    }

    fn clock_irq_override(&mut self, core: &mut Mmc3Core, _addr: u16, ctx: &PpuBusCtx) -> bool {
        if ctx.rendered_hblank() {
            core.clock_counter();
        }
        true
    }

    fn read_nt_override(&mut self, addr: u16) -> Option<u8> {
        let page = self.nt_page_for(addr);
        Some(self.nt_ram[page * 0x400 + usize::from(addr & 0x3FF)])
    }

    fn write_nt_override(&mut self, addr: u16, value: u8) -> bool {
        let page = self.nt_page_for(addr);
        self.nt_ram[page * 0x400 + usize::from(addr & 0x3FF)] = value;
        true
    }

    fn nt_peek(&self, addr: u16) -> Option<u8> {
        let page = self.nt_page_for(addr);
        Some(self.nt_ram[page * 0x400 + usize::from(addr & 0x3FF)])
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        self.nt_ram.fill(0);
        self.chr_ram.fill(0);
        self.ppu_chr_bus = 0;
        core.exp[0] = 0;
        self.tks = false;
        self.set_mirroring(cart, Mirroring::Vertical);
        self.fix(core, cart);
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        core.exp[0] = 0;
        self.tks = false;
        self.nt_page = pages_from_mirroring(cart.mirroring);
        self.fix(core, cart);
    }

    fn on_state_loaded(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        // Leaving TKS mode can keep a single-screen page latched until
        // the next $A000 write. The MMC3 mirror bit cannot encode it.
        cart.mirroring = mirroring_from_pages(self.nt_page);
        self.fix(core, cart);
    }

    fn save_extra(&self, w: &mut StateWriter) {
        w.write_bytes(&self.mir);
        w.write_bytes(&self.nt_ram);
        w.write_bytes(&self.nt_page);
        w.write_bytes(&self.chr_ram);
        w.write_u8(self.ppu_chr_bus);
        w.write_bool(self.tks);
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> Result<(), EmuError> {
        r.read_into(&mut self.mir)?;
        r.read_into(&mut self.nt_ram)?;
        r.read_into(&mut self.nt_page)?;
        r.read_into(&mut self.chr_ram)?;
        self.ppu_chr_bus = r.read_u8()?;
        self.tks = r.read_bool()?;
        Ok(())
    }
}
