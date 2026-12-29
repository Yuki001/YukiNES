//! Mapper 52 — Mario 7-in-1 EXPREGS bank scheme.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::mappers::PpuBusCtx;
use crate::rom::CartData;

/// Mapper 52.
#[derive(Clone, Debug)]
pub struct M52 {
    ab892: bool,
    split_latch: bool,
    has_chr_ram: bool,
}

impl M52 {
    /// Creates the board; `chr_ram` is installed by [`Mapper::power_on`] wiring.
    pub fn new(cart: &CartData) -> M52 {
        M52 {
            // AB892 shares PRG/CHR A18 and selects CHR RAM with D5.
            // Early headers also numbered this 1 MiB + 1 MiB board 13.
            ab892: cart.submapper == 14
                || (cart.nes2
                    && cart.submapper == 13
                    && cart.prg.len() == 0x100000
                    && cart.chr_rom_size == 0x100000
                    && cart.chr_ram_size == 8192),
            // The 2 MiB Super Card images marked 52.2 use A4 to select
            // the second latch. A single 8213 latch can only address 1 MiB.
            split_latch: cart.nes2
                && cart.submapper == 2
                && cart.prg.len() == 0x200000
                && cart.chr_rom_size == 0x200000,
            has_chr_ram: cart.nes2 && cart.chr_rom_size > 0 && cart.chr_ram_size > 0,
        }
    }
}

impl Mmc3Variant for M52 {
    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        if self.split_latch {
            let mask = if core.exp[1] & 8 != 0 { 0x0F } else { 0x1F };
            let outer = (i32::from(core.exp[0] & 0x38) << 2) | (i32::from(core.exp[1] & 1) << 4);
            return outer | (v & mask);
        }
        let mask = 0x1F ^ ((i32::from(core.exp[0]) & 8) << 1);
        let bank = ((i32::from(core.exp[0]) & 6)
            | ((i32::from(core.exp[0]) >> 3) & i32::from(core.exp[0]) & 1))
            << 4;
        bank | (v & mask)
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        if self.split_latch {
            let mask = if core.exp[1] & 0x40 != 0 { 0x7F } else { 0xFF };
            let outer = (i32::from(core.exp[0] & 0x30) << 5) | (i32::from(core.exp[1] & 0x30) << 3);
            return outer | (v & mask);
        }
        let mask = 0xFF ^ ((i32::from(core.exp[0]) & 0x40) << 1);
        if self.ab892 {
            let bank = ((i32::from(core.exp[0]) << 3) & 0x80) | ((i32::from(core.exp[0]) << 7) & 0x300);
            return (bank & !mask) | (v & mask);
        }
        let e = i32::from(core.exp[0]);
        let bank = (((e >> 4) & 2) | (e & 4) | ((e >> 6) & (e >> 4) & 1)) << 7;
        bank | (v & mask)
    }

    fn map_chr_override(&mut self, core: &Mmc3Core, addr: u16) -> Option<(i32, bool)> {
        let selected = if self.ab892 {
            core.exp[0] & 0x20 != 0
        } else {
            core.exp[0] & 3 == 3
        };
        // The 8 KiB RAM chip takes A0-A12 directly from the PPU.
        (self.has_chr_ram && selected).then_some((i32::from(addr >> 10), true))
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if self.split_latch {
            if core.exp[1] & 0x80 == 0 {
                core.exp[usize::from((addr >> 4) & 1)] = value;
            }
            return;
        }
        if core.exp[1] != 0 {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
            return;
        }
        core.exp[1] = value & 0x80;
        core.exp[0] = value;
    }

    fn clock_irq_override(&mut self, core: &mut Mmc3Core, _addr: u16, ctx: &PpuBusCtx) -> bool {
        if !self.split_latch {
            return false;
        }
        // The 8210 uses the same scanline clock and zero reload as mapper 395.
        if ctx.rendered_hblank() {
            core.clock_counter_with_zero_reload(true);
        }
        true
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        if self.split_latch {
            core.default_cmd_write(cart, 0xA000, 0);
        }
        core.exp[0] = 0;
        core.exp[1] = 0;
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
        core.exp[1] = 0;
    }
}
