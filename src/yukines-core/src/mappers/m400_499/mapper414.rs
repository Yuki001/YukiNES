//! Mapper 414 — 9999999-in-1 multicart (`414.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. The address latch is written by any
//! `$8000-$FFFF` access (`latch_data = DD & PRG[addr]`), `$C000-$FFFF` reads
//! come back as open bus while the latched read gate is closed, `$6000-$7FFF`
//! floats, and the reset button only rotates the solder-pad byte — it never
//! re-syncs, so the installed read gate survives a reset.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{code_from_mirroring, ChrPage, PageTable, PrgPage};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 414.
pub struct Mapper414 {
    pages: PageTable,
    /// Latched address (`latch.addr`); `Sync` reads the bank bits and the
    /// mirroring/read-gate bits out of it.
    latch_addr: u16,
    /// Latched CHR bank (`latch.data = DD & PRG[addr]`).
    latch_data: u8,
    /// Solder-pad byte the read gate compares against.
    dip: u8,
    /// `read_gate`: latched by `Sync`, so a reset keeps the old handler.
    read_gate: bool,
    /// Host DIP value the board reports back (saved for round-trip parity).
    dip_switch: u8,
}

impl Mapper414 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper414 {
        let mut board = Mapper414 {
            pages: PageTable::new(cart),
            latch_addr: 0,
            latch_data: 0,
            dip: 0,
            read_gate: false,
            dip_switch: 0,
        };
        board.power_on(cart);
        board
    }

    /// Clears the latch and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.latch_addr = 0;
        self.latch_data = 0;
        self.read_gate = false;
    }

    /// `Mapper414_Init` / `Sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let addr = self.latch_addr;
        if (addr & 0x2000) != 0 {
            self.pages.set_prg32(0x8000, i32::from(addr >> 2));
        } else {
            self.pages.set_prg16(0x8000, i32::from(addr >> 1));
            self.pages.set_prg16(0xC000, i32::from(addr >> 1));
        }
        self.pages.set_chr8(i32::from(self.latch_data));
        self.pages.set_mirror_code((addr & 1) as u8 ^ 1);
        // `SetReadHandler` inside `Sync`: the gate only moves when the board
        // re-syncs.
        self.read_gate = (addr & 0x100) == 0 && (addr & u16::from(self.dip)) != 0;
        self.pages.apply_mirror(cart);
    }

    /// Any `$8000-$FFFF` write latches the address and the masked data byte.
    fn write_latch(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        self.latch_addr = addr;
        let prg = self.pages.read_prg(cart, addr);
        self.latch_data = value & prg;
        self.sync(cart);
    }
}

impl Mapper for Mapper414 {
    // `$6000-$7FFF` is open bus.
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.clear_state();
        self.pages.mirror = cart.mirroring;
        self.pages.mirror_code = code_from_mirroring(cart.mirroring);
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.dip = 0;
        self.sync(cart);
    }

    fn reset(&mut self, _cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        // `Mapper414_Reset` only advances the solder pad; it never re-syncs,
        // so the mapping and the read gate stay untouched.
        self.dip = if self.dip == 0xF0 {
            0
        } else {
            (self.dip << 1) | 0x10
        };
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.dip = value;
        self.dip_switch = value;
        // `runner_set_dip` runs `GameStateRestore` after poking the byte.
        self.sync(cart);
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        if addr >= 0xC000 && self.read_gate {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        if addr >= 0xC000 && self.read_gate {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_latch(cart, addr, val);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, val);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u16(self.latch_addr);
        w.write_u8(self.latch_data);
        w.write_u8(self.dip);
        w.write_bool(self.read_gate);
        w.write_u8(self.dip_switch);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.latch_addr = r.read_u16()?;
        self.latch_data = r.read_u8()?;
        self.dip = r.read_u8()?;
        self.read_gate = r.read_bool()?;
        self.dip_switch = r.read_u8()?;
        Ok(())
    }
}
