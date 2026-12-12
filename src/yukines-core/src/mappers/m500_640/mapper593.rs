//! PMMC3 uses the CPU address high nibble instead of an index/data pair.
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::ppu::Mirroring;
use crate::rom::CartData;

pub struct Pmmc3;

impl Pmmc3 {
    fn mirror(core: &Mmc3Core, cart: &mut CartData) {
        cart.mirroring = if core.regs[7] & 1 == 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }
}

impl Mmc3Variant for Pmmc3 {
    fn wram_enabled(&self) -> bool {
        true
    }

    fn peek_prg_override(&self, core: &Mmc3Core, cart: &CartData, addr: u16) -> Option<u8> {
        let bank = match addr >> 13 {
            4 => core.regs[2],
            5 => core.regs[3],
            6 => 0xfe,
            _ => 0xff,
        };
        Some(cart.read_prg_bank(i32::from(bank), 8192, usize::from(addr)))
    }

    fn cpu_read_override(&mut self, core: &Mmc3Core, cart: &CartData, addr: u16) -> Option<u8> {
        self.peek_prg_override(core, cart, addr)
    }

    fn map_chr_override(&mut self, core: &Mmc3Core, addr: u16) -> Option<(i32, bool)> {
        let bank = core.regs[usize::from(addr >> 12 & 1)];
        Some((i32::from(bank) * 4 + i32::from(addr >> 10 & 3), false))
    }

    fn cpu_write_override(
        &mut self,
        core: &mut Mmc3Core,
        cart: &mut CartData,
        addr: u16,
        value: u8,
    ) -> bool {
        let index = usize::from(addr >> 12 & 7);
        core.regs[index] = value;
        match index {
            6 => {
                // A single write acknowledges and programs an N-edge countdown.
                core.irq_write(0xc000, value.wrapping_sub(1));
                core.irq_write(0xc001, 0);
                core.irq_write(0xe000, 0);
                if value != 0 {
                    core.irq_write(0xe001, 0);
                }
            }
            7 => Self::mirror(core, cart),
            _ => {}
        }
        true
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        Self::mirror(core, cart);
    }
    fn on_reset(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        Self::mirror(core, cart);
    }
    fn on_state_loaded(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        Self::mirror(core, cart);
    }
}
