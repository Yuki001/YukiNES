//! Mapper 218 — nametable RAM used as CHR (no CHR ROM at all).
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 218.
pub struct Mapper218 {
    chr: Vec<u8>,
    page_bit: u32,
}

impl Mapper218 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper218 {
        let page_bit = match cart.mirroring {
            Mirroring::Vertical => 10,
            Mirroring::Horizontal => 11,
            Mirroring::SingleLow => 12,
            _ => 13,
        };
        Mapper218 {
            chr: vec![0u8; 2048],
            page_bit,
        }
    }

    fn map_ciram(&self, addr: u16) -> usize {
        (usize::from(addr & 0x3FF)) | (((usize::from(addr) >> self.page_bit) & 1) << 10)
    }
}

impl Mapper for Mapper218 {
    fn power_on(&mut self, _cart: &mut CartData) {
        self.chr.fill(0);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // First 32 KiB, with smaller ROMs mirrored into the entire CPU window.
        if cart.prg.is_empty() {
            return 0;
        }
        cart.prg[usize::from(addr & 0x7FFF) % cart.prg.len()]
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if cart.prg.is_empty() {
            return 0;
        }
        cart.prg[usize::from(addr & 0x7FFF) % cart.prg.len()]
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn ppu_read(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.chr[self.map_ciram(addr)]
    }

    fn ppu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let index = self.map_ciram(addr);
        self.chr[index] = value;
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.chr[self.map_ciram(0x2000 | (addr & 0xFFF))]
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.chr[self.map_ciram(0x2000 | (addr & 0xFFF))]
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        let index = self.map_ciram(0x2000 | (addr & 0xFFF));
        self.chr[index] = value;
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.chr);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.chr)?;
        Ok(())
    }
}
