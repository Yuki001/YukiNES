//! Mapper 45 — Multicart with serial EXPREGS programming.
//!
//! A four-write latch supplies the outer page and inner address masks.

use crate::mappers::common::mmc3::{bank_mask, Mmc3Core, Mmc3Variant};
use crate::rom::{CartData, RomQuirk};

/// Mapper 45.
#[derive(Clone, Debug)]
pub struct M45 {
    prg_len: usize,
    chr_mask: Option<i32>,
    inner_chr_a17: bool,
}

impl M45 {
    /// Creates the board.
    pub fn new(cart: &CartData) -> M45 {
        M45 {
            prg_len: cart.prg.len(),
            inner_chr_a17: cart.quirk == RomQuirk::InnerChrA17,
            chr_mask: (cart.chr.len() != 8192).then(|| bank_mask((cart.chr.len() / 1024) as i32)),
        }
    }

    fn prg_open_bus(&self, core: &Mmc3Core) -> bool {
        let prg = self.prg_len;
        (prg < 0x200000 && core.exp[5] == 1 && (core.exp[1] & 0x80) != 0)
            || (prg < 0x200000 && core.exp[5] == 2 && (core.exp[2] & 0x40) != 0)
            || (prg < 0x100000 && core.exp[5] == 3 && (core.exp[1] & 0x40) != 0)
            || (prg < 0x100000 && core.exp[5] == 4 && (core.exp[2] & 0x20) != 0)
    }
}

impl Mmc3Variant for M45 {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn open_bus_read(&self, core: &Mmc3Core, addr: u16, open_bus: u8) -> Option<u8> {
        match addr {
            0x4020..=0x4FFF => Some(open_bus),
            0x5000..=0x5FFF => {
                // The New Year 15-in-1 menu probes A4..A11 one at a time.
                // The selected line reads low on D0; D1..D7 float.
                let selected = 0x10u16 << (core.exp[5] & 7);
                let d0 = u8::from(addr & 0x0FF0 & !selected != 0);
                Some((open_bus & 0xFE) | d0)
            }
            0x8000..=0xFFFF if self.prg_open_bus(core) => Some(open_bus),
            _ => None,
        }
    }

    fn inner_prg_banks(&self, physical_banks: i32) -> i32 {
        // The inner chip drives six page bits. A partial second 512 KiB
        // group cannot move the menu vectors out of pages $3E and $3F.
        physical_banks.min(64)
    }

    fn p_wrap(&self, core: &Mmc3Core, v: i32) -> i32 {
        // The mask gates only the MMC3 output. The outer latch can
        // assert A17 or A18 even when the inner page drives that line.
        let prg_and = !i32::from(core.exp[3]) & 0x3F;
        let prg_or = i32::from(core.exp[1]) | ((i32::from(core.exp[2]) << 2) & 0x300);
        (v & prg_and) | prg_or
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        let Some(mask) = self.chr_mask else {
            return v;
        };
        let chr_and = 0xFF >> (!core.exp[2] & 0xF);
        let mut chr_or = i32::from(core.exp[0]) | ((i32::from(core.exp[2]) << 4) & 0xF00);
        if self.inner_chr_a17 {
            chr_or &= !(chr_and & 0x80);
        }
        // Drop unconnected high lines before wrapping a partial chip.
        // MMK-011-01 checksums page $108, selected with $908 on the bus.
        ((v & chr_and) | chr_or) & mask
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if (core.exp[3] & 0x40) != 0 {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
            return;
        }
        core.exp[(core.exp[4] & 3) as usize] = value;
        core.exp[4] = (core.exp[4] + 1) & 3;
    }

    fn read_wram(&self, core: &Mmc3Core, cart: &CartData, addr: u16, _open_bus: u8) -> u8 {
        if (core.exp[3] & 0x40) != 0 {
            return cart
                .wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        0xFF
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
        core.exp[1] = 0;
        core.exp[3] = 0;
        core.exp[4] = 0;
        core.exp[5] = 0;
        core.exp[2] = 0x0F;
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
        core.exp[1] = 0;
        core.exp[3] = 0;
        core.exp[4] = 0;
        core.exp[2] = 0x0F;
        core.exp[5] = (core.exp[5] + 1) & 7;
    }
}
