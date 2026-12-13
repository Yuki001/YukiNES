//! Mapper 168 — RacerMate Challenge II.
//!
//! The board owns 64 KiB of
//! CHR RAM that stays write-protected until a `$C000`/`$E000` port
//! transition, and A7 of the `$C000-$FFFF` address latches the IRQ
//! enable/acknowledge state.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 168.
pub struct Mapper168 {
    reg: u8,
    chr_ram: Vec<u8>,
    irq_counter: u16,
    irq_disabled: bool,
    irq_asserted: bool,
    chr_protected: bool,
}

impl Mapper168 {
    /// Creates the board.
    pub fn new(_cart: &mut CartData) -> Mapper168 {
        Mapper168 {
            reg: 0,
            chr_ram: vec![0u8; 8192 * 8], // hardware CHRRAMSIZE
            irq_counter: 0,
            irq_disabled: false,
            irq_asserted: false,
            chr_protected: true,
        }
    }
}

impl Mapper for Mapper168 {
    crate::mappers::private_ram!(chr_ram);

    fn power_on(&mut self, _cart: &mut CartData) {
        self.reg = 0;
        self.irq_counter = 0;
        self.irq_disabled = false;
        self.irq_asserted = false;
        self.chr_protected = true;
    }

    fn wram_enabled(&self) -> bool {
        false // writes $4020-$7FFF are dummy
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            i32::from(self.reg >> 6)
        } else {
            banks - 1
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            i32::from(self.reg >> 6)
        } else {
            banks - 1
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x8000..=0xBFFF).contains(&addr) {
            self.reg = value;
            return;
        }
        if addr < 0xC000 {
            return;
        }
        // RacerMate decodes A7 as IRQ disable/ack. A transition from the
        // disabled port ($F080) to the enabled port ($F000) also unlocks CHR.
        let disabled = (addr & 0x0080) != 0;
        if self.irq_disabled && !disabled {
            self.chr_protected = false;
        }
        self.irq_disabled = disabled;
        if disabled {
            self.irq_counter = 0;
            self.irq_asserted = false;
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0xFF // open bus
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_disabled {
            self.irq_counter = 0;
            return;
        }
        self.irq_counter = self.irq_counter.wrapping_add(1);
        self.irq_asserted = (self.irq_counter & 0x0400) != 0;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let bank4 = if addr < 0x1000 {
            0
        } else {
            i32::from(self.reg & 0x0F)
        };
        let index = (bank4 * 4096) as usize | usize::from(addr & 0x0FFF);
        self.chr_ram
            .get(index)
            .copied()
            .unwrap_or_else(|| cart.chr.get(addr as usize).copied().unwrap_or(0))
    }

    fn ppu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if self.chr_protected {
            return;
        }
        let addr = addr & 0x1FFF;
        let bank4 = if addr < 0x1000 {
            0
        } else {
            i32::from(self.reg & 0x0F)
        };
        let index = (bank4 * 4096) as usize | usize::from(addr & 0x0FFF);
        if index < self.chr_ram.len() {
            self.chr_ram[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
        w.write_bytes(&self.chr_ram);
        w.write_u16(self.irq_counter);
        w.write_bool(self.irq_disabled);
        w.write_bool(self.irq_asserted);
        w.write_bool(self.chr_protected);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        r.read_into(&mut self.chr_ram)?;
        self.irq_counter = r.read_u16()?;
        self.irq_disabled = r.read_bool()?;
        self.irq_asserted = r.read_bool()?;
        self.chr_protected = r.read_bool()?;
        Ok(())
    }
}
