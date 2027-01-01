//! Mapper 76 — Namco 108 with four independent 2 KiB CHR windows.

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::mappers::PpuBusCtx;
use crate::rom::CartData;

/// Shares the register file and save layout, but has no MMC3 mode bits or IRQ.
#[derive(Clone, Debug, Default)]
pub struct M76;

impl Mmc3Variant for M76 {
    // No $A001 register. The RAM window, when populated, is always enabled.
    fn read_wram(&self, _core: &Mmc3Core, cart: &CartData, addr: u16, open_bus: u8) -> u8 {
        if cart.has_prg_ram() {
            cart.wram[usize::from(addr & 0x1FFF)]
        } else {
            open_bus
        }
    }

    fn write_wram(&mut self, _core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if cart.has_prg_ram() {
            cart.wram[usize::from(addr & 0x1FFF)] = value;
        }
    }

    fn cpu_write_override(
        &mut self,
        core: &mut Mmc3Core,
        _cart: &mut CartData,
        addr: u16,
        value: u8,
    ) -> bool {
        match addr & 0xE001 {
            0x8000 => core.bank_select = i32::from(value & 7),
            0x8001 => core.regs[(core.bank_select & 7) as usize] = value,
            _ => {}
        }
        true
    }

    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        v & core.prg_and & 0x1F
    }

    fn map_chr_override(&mut self, core: &Mmc3Core, addr: u16) -> Option<(i32, bool)> {
        let unit = usize::from((addr >> 11) & 3);
        let bank = i32::from(core.regs[2 + unit]) * 2 + i32::from((addr >> 10) & 1);
        Some((bank, false))
    }

    fn clock_irq_override(&mut self, _core: &mut Mmc3Core, _addr: u16, _ctx: &PpuBusCtx) -> bool {
        true
    }

    fn on_state_loaded(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.bank_select &= 7;
        core.irq_enabled = false;
        core.irq_asserted = false;
    }
}
