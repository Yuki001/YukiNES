//! Mapper 4 — MMC3, MMC6, fixed-mirroring TFROM and MC-ACC boards.

use crate::error::EmuResult;
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::mappers::PpuBusCtx;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Stock MMC3/MMC6 (iNES mapper 4).
#[derive(Clone, Debug)]
pub struct StockMmc3 {
    mmc6_hardware: bool,
    mmc6_wram: Vec<u8>,
}

impl StockMmc3 {
    /// Creates the stock variant; NES 2.0 submapper 1 selects MMC6 hardware.
    pub fn new(cart: &CartData) -> StockMmc3 {
        let mmc6 = cart.nes2 && cart.submapper == 1;
        StockMmc3 {
            mmc6_hardware: mmc6,
            mmc6_wram: if mmc6 { vec![0u8; 1024] } else { Vec::new() },
        }
    }

    fn always_mapped(core: &Mmc3Core, cart: &CartData, addr: u16) -> bool {
        // Legacy copier trainers keep code and mutable counters in a
        // separate 512-byte window even when $A001 protects cartridge RAM.
        core.submapper == 6
            || (!cart.nes2 && cart.trainer && (0x7000..=0x71FF).contains(&addr))
    }

    /// Whether this is MMC6 hardware.
    pub fn mmc6_hardware(&self) -> bool {
        self.mmc6_hardware
    }
}

impl Mmc3Variant for StockMmc3 {
    fn on_power_on(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        if self.mmc6_hardware {
            if !cart.keeps_work_ram() {
                self.mmc6_wram.fill(0);
            }
        } else {
            core.a001b = 0x80;
        }
        if cart.chr_is_ram && cart.prg.len() == 1024 * 1024 {
            core.prg_and = 0x7F;
        }
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        if self.mmc6_hardware {
            core.a001b = 0;
        }
        if core.submapper == 3 {
            core.exp[..2].fill(0);
        }
    }

    fn cmd_write(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        core.default_cmd_write(cart, addr, value);
        // MMC6 holds both half-RAM permissions in reset while $8000.5 is low.
        if self.mmc6_hardware && core.bank_select & 0x20 == 0 {
            core.a001b = 0;
        }
    }

    fn cpu_write_override(
        &mut self,
        core: &mut Mmc3Core,
        _cart: &mut CartData,
        addr: u16,
        _value: u8,
    ) -> bool {
        if core.submapper == 3 && addr & 0xE001 == 0xC001 {
            core.exp[0] = 0;
        }
        false
    }

    fn clock_irq_override(&mut self, core: &mut Mmc3Core, addr: u16, ctx: &PpuBusCtx) -> bool {
        match core.submapper {
            3 => {
                // MC-ACC counts the first of each eight falling A12 edges.
                // Both the divider phase and the line level are saved in EXP.
                let high = ((addr >> 12) & 1) as u8;
                if core.exp[1] != 0 && high == 0 {
                    if core.exp[0] == 0 {
                        core.clock_counter();
                    }
                    core.exp[0] = core.exp[0].wrapping_add(1) & 7;
                }
                core.exp[1] = high;
            }
            6 => {
                if ctx.render_enabled && (0..240).contains(&ctx.scanline) && ctx.dot == 256 {
                    core.clock_counter();
                }
            }
            _ => return false,
        }
        true
    }

    fn peek_prg_override(&self, _core: &Mmc3Core, cart: &CartData, addr: u16) -> Option<u8> {
        cart.quirk.mmc3_prg_override(addr, &cart.prg)
    }

    fn set_mmc6_mode(&mut self, core: &mut Mmc3Core, on: bool) {
        core.is_rev_b = !on;
    }

    fn read_wram(&self, core: &Mmc3Core, cart: &CartData, addr: u16, open_bus: u8) -> u8 {
        if !self.mmc6_hardware {
            if !core.wram_access(cart, false) && !Self::always_mapped(core, cart, addr) {
                return open_bus;
            }
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        // master enable $8000.5, halves gated by
        // $A001 bits 4/5 (lower) and 6/7 (upper); unmapped elsewhere.
        if !(0x7000..0x8000).contains(&addr) || core.bank_select & 0x20 == 0 {
            return open_bus;
        }
        let lower = (addr & 0x200) == 0;
        let read_enabled = if lower {
            (core.a001b & 0x20) != 0
        } else {
            (core.a001b & 0x80) != 0
        };
        if read_enabled {
            self.mmc6_wram[usize::from(addr & 0x3FF)]
        } else if core.a001b & 0xA0 != 0 {
            // A disabled half drives zero while the other half is selected.
            0
        } else {
            open_bus
        }
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if !self.mmc6_hardware {
            if !core.wram_access(cart, true) && !Self::always_mapped(core, cart, addr) {
                return;
            }
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
            return;
        }
        if !(0x7000..0x8000).contains(&addr) {
            return;
        }
        if (core.bank_select & 0x20) == 0 {
            return;
        }
        let lower = (addr & 0x200) == 0;
        let write_enabled = if lower {
            (core.a001b & 0x10) != 0
        } else {
            (core.a001b & 0x40) != 0
        };
        let read_enabled = if lower { 0x20 } else { 0x80 };
        if write_enabled && (core.a001b & read_enabled) != 0 {
            self.mmc6_wram[usize::from(addr & 0x3FF)] = value;
        }
    }

    fn extra_cpu_ram(&mut self) -> Option<(u16, &mut [u8])> {
        self.mmc6_hardware.then_some((0x7000, self.mmc6_wram.as_mut_slice()))
    }

    fn save_extra(&self, w: &mut StateWriter) {
        if self.mmc6_hardware {
            w.write_bytes(&self.mmc6_wram);
        }
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        if self.mmc6_hardware {
            r.read_into(&mut self.mmc6_wram)?;
        }
        Ok(())
    }

    fn battery_blocks(&self) -> Vec<Vec<u8>> {
        if self.mmc6_hardware {
            vec![self.mmc6_wram.clone()]
        } else {
            Vec::new()
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if self.mmc6_hardware {
            if let Some(block) = blocks.first() {
                let len = block.len().min(1024);
                self.mmc6_wram[..len].copy_from_slice(&block[..len]);
            }
        }
    }
}
