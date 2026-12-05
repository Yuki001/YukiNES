//! Mapper 508 — JY-014 (`508.c`).
//!
//! Split out of `mappers/nes2_w5c.rs`; the three PRG modes, the fixed 8 KiB CHR
//! window at bank 0, the DIP readback and the save-state round-trip are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{Nes2Mmc3Core, MMC3_TYPE_AX5202P};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 508.
pub struct Mapper508 {
    core: Nes2Mmc3Core,
    /// `reg` — value of the last `$6000-$7FFF` write.
    reg: u8,
    /// `pad` — DIP value, advanced on every soft reset.
    pad: u8,
    /// The Kick Master scanline hack is active for the current PRG mapping.
    kick_master: bool,
}

impl Mapper508 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper508 {
        let mut board = Mapper508 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
            reg: 0x0F,
            pad: 0,
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    /// `Power`.
    fn power(&mut self, cart: &mut CartData) {
        self.reg = 0x0F;
        self.pad = 0;
        self.core.reset_regs();
        self.sync(cart);
    }

    /// `Reset`.
    fn reset_board(&mut self, cart: &mut CartData) {
        self.reg = 0x0F;
        self.pad = self.pad.wrapping_add(1);
        self.core.reset_regs();
        self.sync(cart);
    }

    /// `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let reg = self.reg;
        if (reg & 0x80) != 0 {
            self.sync_prg(cart, 0x1F, (i32::from(reg) >> 1) & !0x1F);
        } else {
            let bank = (i32::from(reg) & 0x0F) | ((i32::from(reg) >> 2) & !0x0F);
            if (reg & 0x20) != 0 {
                self.core.set_prg32(bank >> 1);
            } else {
                self.core.set_prg16(0x8000, bank);
                self.core.set_prg16(0xC000, bank);
            }
        }
        self.core.set_chr8(0);
        self.core.sync_mirror(cart);
    }

    /// `MMC3_syncPRG` plus the Kick Master detection.
    fn sync_prg(&mut self, cart: &mut CartData, and: i32, or: i32) {
        self.core.sync_prg(and, or);
        self.kick_master = kick_master_signature(&self.core, cart);
    }

    /// `readPad`: the DIP value replaces the whole `$6000-$7FFF` window.
    fn read_low(&self) -> u8 {
        self.pad
    }

    /// `MMC3_writeWRAM` with this board's `writeReg`.
    fn write_low(&mut self, cart: &mut CartData, _addr: u16, value: u8) {
        let gate = ((self.core.a001b & 0x80) != 0
            || self.core.mmc3_type == MMC3_TYPE_AX5202P)
            && (self.core.a001b & 0x40) == 0;
        if !gate {
            return;
        }
        self.reg = value;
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
        w.write_u8(self.pad);
        w.write_bool(self.kick_master);
    }

    fn load(&mut self, cart: &mut CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.reg = r.read_u8()?;
        self.pad = r.read_u8()?;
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

impl Mapper for Mapper508 {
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

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low();
        }
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low();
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
        self.read_low()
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
