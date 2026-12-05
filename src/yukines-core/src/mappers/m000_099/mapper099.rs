//! iNES mapper 99: VS System board with the `$4016` DIP-switch latch.
//!
//! Split out of `mappers/misc2.rs`; behaviour and save-state layout are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 99: VS System board with `$4016` DIP latch.
pub struct Mapper099 {
    latch: u8,
}

impl Mapper099 {
    /// Creates a mapper 99 board.
    pub fn new() -> Self {
        Mapper099 { latch: 0 }
    }

    #[inline]
    fn prg_at(cart: &CartData, index: usize) -> u8 {
        if cart.prg.is_empty() {
            0
        } else {
            cart.prg[index % cart.prg.len()]
        }
    }

    #[inline]
    fn chr_at(cart: &CartData, index: usize) -> u8 {
        if cart.chr.is_empty() {
            0
        } else {
            cart.chr[index % cart.chr.len()]
        }
    }

    fn read_wram(cart: &CartData, addr: u16) -> u8 {
        if cart.wram.is_empty() {
            0
        } else {
            cart.wram[(addr & 0x07FF) as usize % cart.wram.len()]
        }
    }
}

impl Default for Mapper099 {
    fn default() -> Self {
        Self::new()
    }
}

impl Mapper for Mapper099 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        Self::read_wram(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let len = cart.wram.len();
        if len > 0 {
            cart.wram[(addr & 0x07FF) as usize % len] = value;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return Self::read_wram(cart, addr);
        }
        let prg_banks = (cart.prg.len() / 8192).max(1) as i32;
        if cart.prg.len() == 24576 {
            if addr < 0xA000 {
                return 0xFF;
            }
            let short_bank = ((addr - 0xA000) >> 13) as usize;
            return Self::prg_at(cart, (short_bank * 8192) | (addr & 0x1FFF) as usize);
        }

        let mut bank = ((addr >> 13) & 3) as i32;
        // Only the ordinary single-system board lets $4016 D2 replace the first
        // 8K PRG page. Protection/dual-system variants use D2 for the other
        // console and keep the main 32K mapping fixed.
        if addr < 0xA000 && cart.vs_hardware_type == 0 && cart.prg.len() > 32768 {
            bank = (self.latch & 4) as i32;
        }
        Self::prg_at(
            cart,
            ((bank.rem_euclid(prg_banks) as usize) * 8192) | (addr & 0x1FFF) as usize,
        )
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let mut clone = Mapper099 { latch: self.latch };
        clone.cpu_read(cart, addr, ctx)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &CpuBusCtx) {}

    // M99Write: the $4016 controller strobe write latches the VS DIP value
    fn cpu_write_4016(&mut self, _cart: &mut CartData, value: u8) {
        self.latch = value;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let banks8 = (cart.chr.len() / 8192).max(1) as i32;
        let bank = (((self.latch >> 2) & 1) as i32).rem_euclid(banks8);
        Self::chr_at(cart, (bank as usize * 8192) | (addr & 0x1FFF) as usize)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram && !cart.chr.is_empty() {
            let len = cart.chr.len();
            cart.chr[(addr & 0x1FFF) as usize % len] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.latch);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latch = r.read_u8()?;
        Ok(())
    }
}
