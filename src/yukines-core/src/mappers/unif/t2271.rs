//! `T-227-1`: an MMC3 multicart
//! with an outer address latch.
//!
//! The board keeps its own `setprg*`/`setchr1` page table instead of the MMC3
//! window registers: every `$8000-$FFFF` write and every `$6000-$7FFF` write
//! re-applies `FixMMC3PRG`/`FixMMC3CHR` through the outer latch stored in the
//! core's `exp[0]`. Soft reset rotates a 4-bit block counter used as the low
//! nibble of the CPU read address while `exp[0]` bit 6 is set.

use super::{chr_byte, BankMap};
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::mappers::PpuBusCtx;
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::EmuError;

/// `T-227-1` outer latch + MMC3 core.
#[derive(Clone, Debug)]
pub struct T2271 {
    map: BankMap,
    /// `reset_flag`: starts at 7, wraps modulo 16 on every soft reset.
    reset_flag: u8,
}

impl T2271 {
    /// Creates the board.
    pub fn new(cart: &CartData) -> T2271 {
        T2271 {
            map: BankMap::new(cart),
            reset_flag: 7,
        }
    }

    /// `BMCT2271PW`.
    fn pwrap(&mut self, core: &Mmc3Core, addr: u16, value: u8) {
        let e = i32::from(core.exp[0]);
        let mut va = i32::from(value & 0x3F);
        if (e & 0x20) != 0 {
            va &= 0x1F;
            va |= 0x40;
            va |= (e & 0x10) << 1;
        } else {
            va &= 0x0F;
            va |= (e & 0x18) << 1;
        }
        match e & 3 {
            0 => self.map.set_prg8(addr, va),
            2 => {
                let va = (va & 0xFD) | ((e & 4) >> 1);
                if addr < 0xC000 {
                    self.map.set_prg16(0x8000, va >> 1);
                    self.map.set_prg16(0xC000, va >> 1);
                }
            }
            _ => {
                if addr < 0xC000 {
                    self.map.set_prg32(0x8000, va >> 2);
                }
            }
        }
    }

    /// `BMCT2271CW`.
    fn cwrap(&mut self, core: &Mmc3Core, addr: u16, value: u8) {
        let e = i32::from(core.exp[0]);
        let mut va = i32::from(value);
        if (e & 0x20) != 0 {
            va |= 0x200;
            va |= (e & 0x10) << 4;
        } else {
            va &= 0x7F;
            va |= (e & 0x18) << 4;
        }
        self.map.set_chr1(i32::from(addr), va);
    }

    /// `FixMMC3PRG` + `FixMMC3CHR`.
    fn fix(&mut self, core: &Mmc3Core) {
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
            self.cwrap(core, addr as u16, value);
        }
    }

    /// `exp[0]` bit 6 remaps CPU fetches onto the reset-rotated nibble.
    fn read_addr(&self, core: &Mmc3Core, addr: u16) -> u16 {
        if (core.exp[0] & 0x40) != 0 {
            (addr & 0xFFF0) | u16::from(self.reset_flag)
        } else {
            addr
        }
    }
}

impl Mmc3Variant for T2271 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn read_wram(&mut self, _core: &Mmc3Core, cart: &CartData, addr: u16) -> u8 {
        cart.wram
            .get(usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn write_wram(&mut self, core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, _value: u8) {
        if (core.exp[0] & 0x80) == 0 {
            core.exp[0] = (addr & 0xFF) as u8;
        }
        self.fix(core);
    }

    fn cmd_write(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        core.default_cmd_write(cart, addr, value);
    }

    fn after_cmd_write(&mut self, core: &Mmc3Core, _cart: &mut CartData, _addr: u16) {
        self.fix(core);
    }

    fn cpu_read_override(
        &mut self,
        core: &Mmc3Core,
        cart: &CartData,
        addr: u16,
    ) -> Option<u8> {
        let addr = self.read_addr(core, addr);
        Some(self.map.prg_byte(cart, addr))
    }

    fn peek_prg_override(&self, core: &Mmc3Core, cart: &CartData, addr: u16) -> Option<u8> {
        let addr = self.read_addr(core, addr);
        Some(self.map.prg_byte(cart, addr))
    }

    fn ppu_read_override(&mut self, _core: &Mmc3Core, cart: &CartData, addr: u16) -> Option<u8> {
        let slot = usize::from((addr >> 10) & 7);
        Some(chr_byte(cart, self.map.chr[slot] + usize::from(addr & 0x3FF)))
    }

    fn ppu_write_override(
        &mut self,
        _core: &Mmc3Core,
        _cart: &mut CartData,
        _addr: u16,
        _value: u8,
    ) -> bool {
        true
    }

    fn line_irq_clock(&mut self, core: &mut Mmc3Core, ctx: &PpuBusCtx) -> bool {
        if ctx.rendered_hblank() {
            core.clock_counter();
        }
        true
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, cart: &mut CartData) {
        core.exp[0] = 0;
        cart.mirroring = Mirroring::Vertical;
        self.fix(core);
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        core.exp[0] = 0;
        self.reset_flag = self.reset_flag.wrapping_add(1) & 0x0F;
        self.fix(core);
    }

    fn on_state_loaded(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        self.fix(core);
    }

    fn save_extra(&self, w: &mut StateWriter) {
        w.write_u8(self.reset_flag);
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> Result<(), EmuError> {
        self.reset_flag = r.read_u8()?;
        Ok(())
    }
}
