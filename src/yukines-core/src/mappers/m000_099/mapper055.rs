//! iNES mapper 55: Genius / Fly Mario bootleg board with fixed banks and a
//! `$6000-$7FFF` window that mirrors PRG-ROM below `$7000`.
//!
//! Split out of `mappers/basic.rs`; behaviour and save-state layout are
//! unchanged.

use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;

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

#[inline]
fn chr_set(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && !cart.chr.is_empty() {
        let len = cart.chr.len();
        cart.chr[index % len] = value;
    }
}

fn ram_len(cart: &CartData) -> usize {
    let size = cart.prg_ram_size + cart.prg_ram_save_size;
    cart.wram.len().min(if size == 0 { 4096 } else { size })
}

/// Mapper 55: Genius/Fly Mario bootleg board (no bank registers).
pub struct Mapper055;

impl Mapper055 {
    pub fn new() -> Self {
        Mapper055
    }
}

impl Default for Mapper055 {
    fn default() -> Self {
        Self::new()
    }
}

impl Mapper for Mapper055 {
    fn wram_enabled(&self) -> bool {
        false
    }
    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x7000 {
            let offset = 8 * 4096 + (addr & 0x0FFF) as usize;
            return prg_at(cart, offset);
        }
        let len = ram_len(cart);
        if len == 0 {
            0
        } else {
            cart.wram[(addr & 0x0FFF) as usize % len]
        }
    }
    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x7000 {
            let len = ram_len(cart);
            if len > 0 {
                cart.wram[(addr & 0x0FFF) as usize % len] = value;
            }
        }
    }
    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_at(cart, (addr & 0x7FFF) as usize)
    }
    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        prg_at(cart, (addr & 0x7FFF) as usize)
    }
    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &CpuBusCtx) {}
    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_at(cart, (addr & 0x1FFF) as usize)
    }
    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        chr_set(cart, (addr & 0x1FFF) as usize, val);
    }
}
