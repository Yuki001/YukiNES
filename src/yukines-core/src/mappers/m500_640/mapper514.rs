//! Mapper 514 — Subor Karaoke multicart (`asic_latch.c`, PPU nametable hook +
//! battery WRAM).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the nametable-fetch CHR selector,
//! the two 4 KiB CHR windows, the header-sized `$6000-$7FFF` battery window and
//! the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// RAM size mapper 514 maps at `$6000` (`CartInfo_PRGRAM_bytes`).
fn wram_size(cart: &CartData) -> usize {
    let declared = cart.prg_ram_size + cart.prg_ram_save_size;
    let size = if cart.nes2 { declared } else { 8192 };
    size.max(1).min(cart.wram.len().max(1))
}

fn chr4_read(cart: &CartData, bank: i32, offset: u16) -> u8 {
    if cart.chr.is_empty() {
        return 0;
    }
    let banks = cart.chr_bank_count(4096) as i32;
    let page = bank.rem_euclid(banks) as usize;
    cart.chr
        .get(page * 4096 + usize::from(offset & 0x0FFF))
        .copied()
        .unwrap_or(0)
}

/// Mapper 514.
pub struct Mapper514 {
    /// `latch.data` / `Latch_data` (the address latch is never used).
    data: u8,
    /// The two `setchr4` windows.
    chr4: [i32; 2],
    /// Nametable-driven CHR selector.
    chr_hook: u8,
    prg: PrgMap,
}

impl Mapper514 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper514 {
        let mut board = Mapper514 {
            data: 0,
            chr4: [0, 1],
            chr_hook: 0,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.prg.set32(cart, i32::from(self.data));
        self.chr4 = [
            if self.data & 0x80 != 0 {
                i32::from(self.chr_hook)
            } else {
                0
            },
            1,
        ];
        cart.mirroring = horizontal_when(self.data & 0x40 != 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    /// The nametable fetch below `$23C0` selects the low CHR half.
    fn ppu_address_change(&mut self, addr: u16) {
        if addr & 0x2000 != 0 && (addr & 0x23C0) < 0x23C0 {
            let shift = 10 + if self.data & 0x40 != 0 { 1 } else { 0 };
            self.chr_hook = ((addr >> shift) & 1) as u8;
            self.chr4[0] = if self.data & 0x80 != 0 {
                i32::from(self.chr_hook)
            } else {
                0
            };
        }
    }
}

impl Mapper for Mapper514 {
    fn wram_enabled(&self) -> bool {
        // The battery RAM lives in `CartData::wram` but is masked to the
        // header-declared size, so the bus must not serve it directly.
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.data = 0;
        self.chr_hook = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.data = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.data = value;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let size = wram_size(cart);
        let index = usize::from(addr & 0x1FFF) % size;
        cart.wram.get(index).copied().unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let size = wram_size(cart);
        let index = usize::from(addr & 0x1FFF) % size;
        if let Some(slot) = cart.wram.get_mut(index) {
            *slot = value;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let bank = self.chr4[usize::from(addr >> 12)];
        chr4_read(cart, bank, addr & 0x0FFF)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram || cart.chr.is_empty() {
            return;
        }
        let addr = addr & 0x1FFF;
        let bank = self.chr4[usize::from(addr >> 12)];
        let banks = cart.chr_bank_count(4096) as i32;
        let page = bank.rem_euclid(banks) as usize;
        let index = page * 4096 + usize::from(addr & 0x0FFF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, addr_bus: u16, _ctx: &PpuBusCtx) {
        self.ppu_address_change(addr_bus);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.data);
        w.write_i32(self.chr4[0]);
        w.write_i32(self.chr4[1]);
        w.write_u8(self.chr_hook);
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.data = r.read_u8()?;
        self.chr4[0] = r.read_i32()?;
        self.chr4[1] = r.read_i32()?;
        self.chr_hook = r.read_u8()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
