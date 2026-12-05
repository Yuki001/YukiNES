//! Mapper 504 — K-3054 (`504.c`).
//!
//! Split out of `mappers/nes2_w5c.rs`; the `$6000-$7FFF` address latch, the
//! NROM-128 override of the inner PRG bank and the save-state round-trip are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{Nes2Mmc3Core, MMC3_TYPE_AX5202P};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 504.
pub struct Mapper504 {
    core: Nes2Mmc3Core,
    /// `reg` — the low byte of the last `$6000-$7FFF` write address.
    reg: u8,
    /// The Kick Master scanline hack is active for the current PRG mapping.
    kick_master: bool,
}

impl Mapper504 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper504 {
        let mut board = Mapper504 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
            reg: 0,
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    /// `Power`: the outer latch is *not* cleared (`reg` = 0 from construction).
    fn power(&mut self, cart: &mut CartData) {
        self.core.reset_regs();
        self.sync(cart);
    }

    /// `Reset`.
    fn reset_board(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.core.reset_regs();
        self.sync(cart);
    }

    /// `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let reg = self.reg;
        let prg_and = if (reg & 0x02) != 0 { 0x0F } else { 0x1F };
        let chr_and = if (reg & 0x02) != 0 { 0x7F } else { 0xFF };
        let prg_or = i32::from(reg) << 4;
        let chr_or = i32::from(reg) << 7;
        self.sync_prg(cart, prg_and, prg_or & !prg_and);
        self.core.sync_chr(chr_and, chr_or & !chr_and);
        self.core.sync_mirror(cart);
    }

    /// `getPRGBank`: `$6000` D0/D1 = 3 with D3 clear pins the inner bank to odd.
    fn prg_bank(&self, slot: u8) -> i32 {
        if (self.reg & 0x03) == 0x03 && (self.reg & 0x08) == 0 {
            (self.core.prg_bank(slot & 1) & !1) | i32::from(slot & 1)
        } else {
            self.core.prg_bank(slot)
        }
    }

    /// `MMC3_syncPRG` plus the Kick Master detection.
    fn sync_prg(&mut self, cart: &mut CartData, and: i32, or: i32) {
        for slot in 0..4u8 {
            let bank = (self.prg_bank(slot) & and) | or;
            self.core.prg8[usize::from(slot)] = bank;
        }
        self.kick_master = kick_master_signature(&self.core, cart);
    }

    /// `MMC3_writeWRAM` with this board's `writeReg`.
    fn write_low(&mut self, cart: &mut CartData, addr: u16, _value: u8) {
        let gate = ((self.core.a001b & 0x80) != 0
            || self.core.mmc3_type == MMC3_TYPE_AX5202P)
            && (self.core.a001b & 0x40) == 0;
        if !gate {
            return;
        }
        self.reg = (addr & 0xFF) as u8;
        self.sync(cart);
    }

    /// `MMC3_writeReg`.
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }

    fn save(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.reg);
        w.write_bool(self.kick_master);
    }

    fn load(&mut self, cart: &mut CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.reg = r.read_u8()?;
        self.kick_master = r.read_bool()?;
        Ok(())
    }
}

/// The Kick Master / Shougi Meikan multicart scanline signature, tested in the
/// visible PRG mapping after every PRG re-sync.
fn kick_master_signature(core: &Nes2Mmc3Core, cart: &CartData) -> bool {
    core.read_prg(cart, 0xF885) == 0xA2
        && core.read_prg(cart, 0xF886) == 0x08
        && core.read_prg(cart, 0xF887) == 0xCA
        && core.read_prg(cart, 0xF888) == 0xD0
        && core.read_prg(cart, 0xF894) == 0x20
        && core.read_prg(cart, 0xF895) == 0xA7
        && core.read_prg(cart, 0xF896) == 0xFA
        && core.read_prg(cart, 0xF897) == 0xAD
}

impl Mapper for Mapper504 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reset_board(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return 0;
        }
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return 0;
        }
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.write_low(cart, addr, value);
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if !ctx.rendered_hblank() {
            return;
        }
        if self.kick_master && ctx.scanline == 238 {
            self.core.clock_irq_counter();
        }
        self.core.clock_irq_counter();
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.load(cart, r)
    }
}
