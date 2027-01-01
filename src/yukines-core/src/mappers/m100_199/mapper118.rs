//! Mapper 118 — TKS-ROM with per-slot single-screen mirroring.
//!
//! Board captured by
//! MMC3 variant board expressed as an
//! [`Mmc3Variant`] over the shared [`Mmc3Core`].

use crate::error::EmuResult;
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 118.
#[derive(Clone, Debug)]
pub struct M118 {
    mir: [bool; 8],
    nt_ram: Vec<u8>,
    four_screen: bool,
}

impl M118 {
    /// Creates the board.
    pub fn new(_cart: &CartData) -> M118 {
        M118 {
            mir: [false; 8],
            nt_ram: vec![0u8; 2048],
            four_screen: false,
        }
    }

    fn sync(&mut self, core: &Mmc3Core) {
        let cbase = (core.bank_select & 0x80) << 5;
        for slot in 0..8 {
            let physical = cbase ^ (slot * 0x400);
            let value = if physical < 0x1000 {
                let reg = ((physical >> 11) & 1) as usize;
                (i32::from(core.regs[reg]) & !1) | ((physical >> 10) & 1)
            } else {
                i32::from(core.regs[2 + ((physical - 0x1000) >> 10) as usize])
            };
            self.mir[slot as usize] = (value & 0x80) != 0;
        }
    }

    fn nt_index(&self, addr: u16) -> usize {
        let page = usize::from((addr >> 10) & 3);
        usize::from(self.mir[page]) * 0x400 + usize::from(addr & 0x3FF)
    }
}

impl Mmc3Variant for M118 {
    const TXROM_WRAM: bool = true;

    fn handles_nametables(&self) -> bool {
        true
    }

    fn c_wrap(&mut self, _core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        v & 0x7F
    }

    fn cmd_write(&mut self, core: &mut Mmc3Core, cart: &mut CartData, addr: u16, value: u8) {
        let old = core.bank_select;
        core.default_cmd_write(cart, addr, value);
        let select_changed = ((old ^ core.bank_select) & 0x80) != 0;
        if ((addr & 0xE001) == 0x8001 || select_changed) && !self.four_screen {
            self.sync(core);
        }
    }

    fn nt_peek(&self, addr: u16) -> Option<u8> {
        Some(self.nt_ram[self.nt_index(addr)])
    }

    fn write_nt_override(&mut self, addr: u16, value: u8) -> bool {
        let index = self.nt_index(addr);
        self.nt_ram[index] = value;
        true
    }

    fn on_power_on(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        self.nt_ram.fill(0);
        self.sync(core);
    }

    fn on_reset(&mut self, core: &mut Mmc3Core, _cart: &mut CartData) {
        self.sync(core);
    }

    fn save_extra(&self, w: &mut StateWriter) {
        for v in self.mir {
            w.write_bool(v);
        }
        w.write_bytes(&self.nt_ram);
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        for v in &mut self.mir {
            *v = r.read_bool()?;
        }
        r.read_into(&mut self.nt_ram)?;
        Ok(())
    }
}
