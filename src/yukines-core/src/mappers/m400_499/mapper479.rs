//! CoolX Lite. Six configuration bytes select MMC3, 32 KiB or 16 KiB latch banking.
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::ppu::Mirroring;
use crate::rom::CartData;

pub struct CoolX;

impl CoolX {
    fn configure(core: &mut Mmc3Core, cart: &mut CartData) {
        core.a000b = 0;
        core.exp.fill(0);
        if cart.submapper == 0 {
            core.exp[5] = 3;
        } else {
            core.exp[4] = 0x1f | (cart.submapper << 6);
            core.exp[5] = 0x1f;
        }
        Self::mirror(core, cart);
    }

    fn mirror(core: &Mmc3Core, cart: &mut CartData) {
        let high = if core.exp[3] & 0x0c == 4 {
            core.regs[6] & 0x10 != 0
        } else if core.exp[4] & 0x40 != 0 && core.a000b & 2 == 0 {
            core.a000b & 1 != 0
        } else {
            core.set_mirroring(cart, core.a000b);
            return;
        };
        cart.mirroring = if high {
            Mirroring::SingleHigh
        } else {
            Mirroring::SingleLow
        };
    }

    fn wram_index(core: &Mmc3Core, cart: &CartData, addr: u16) -> usize {
        (usize::from(core.exp[3] >> 6) * 8192 + usize::from(addr & 0x1fff)) % cart.wram.len()
    }
}

impl Mmc3Variant for CoolX {
    fn on_power_on(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        Self::configure(core, cart);
    }
    fn on_reset(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        Self::configure(core, cart);
    }
    fn on_state_loaded(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        Self::mirror(core, cart);
    }

    fn write_exp(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        if (0x4ff0..=0x4ff5).contains(&addr) && core.exp[3] & 2 == 0 {
            core.exp[usize::from(addr & 7)] = value;
            Self::mirror(core, cart);
        }
    }

    fn cpu_write_override(
        &mut self,
        core: &mut Mmc3Core,
        cart: &mut CartData,
        addr: u16,
        value: u8,
    ) -> bool {
        if core.exp[3] & 0x0c != 0 {
            core.regs[6] = value;
        } else if addr & 0xe001 == 0xa000 {
            core.a000b = value;
        } else {
            return false;
        }
        Self::mirror(core, cart);
        true
    }

    fn peek_prg_override(&self, core: &Mmc3Core, cart: &CartData, addr: u16) -> Option<u8> {
        let reg = &core.exp;
        let mask = i32::from(reg[5] & 31) * 2 + 1;
        let outer = (i32::from(reg[1] & 31) * 2) | (i32::from(reg[2]) << 6);
        let latch = i32::from(core.regs[6]);
        let (bank, size) = if reg[3] & 0x0c == 4 || reg[4] & 0x80 != 0 {
            ((latch & (mask >> 2)) | (outer >> 2), 32768)
        } else if reg[3] & 8 != 0 {
            let inner = if addr < 0xc000 { latch } else { 0xff };
            ((inner & (mask >> 1)) | (outer >> 1), 16384)
        } else {
            let swap = core.bank_select & 0x40 != 0;
            let inner = match addr >> 13 {
                4 if !swap => latch,
                5 => i32::from(core.regs[7]),
                6 if swap => latch,
                7 => 0xff,
                _ => 0xfe,
            };
            ((inner & mask) | outer, 8192)
        };
        Some(cart.read_prg_bank(bank, size, usize::from(addr)))
    }

    fn cpu_read_override(&mut self, core: &Mmc3Core, cart: &CartData, addr: u16) -> Option<u8> {
        self.peek_prg_override(core, cart, addr)
    }

    fn c_wrap(&mut self, core: &Mmc3Core, _: i32, bank: i32) -> i32 {
        bank & i32::from((core.exp[4] << 3) | 7)
    }

    fn ppu_write_override(&mut self, core: &Mmc3Core, _: &mut CartData, _: u16, _: u8) -> bool {
        core.exp[3] & 1 != 0
    }

    fn read_wram_peek(&self, core: &Mmc3Core, cart: &CartData, addr: u16) -> u8 {
        cart.wram[Self::wram_index(core, cart, addr)]
    }
    fn read_wram(&mut self, core: &Mmc3Core, cart: &CartData, addr: u16) -> u8 {
        self.read_wram_peek(core, cart, addr)
    }
    fn write_wram(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        let index = Self::wram_index(core, cart, addr);
        cart.wram[index] = value;
    }
}
