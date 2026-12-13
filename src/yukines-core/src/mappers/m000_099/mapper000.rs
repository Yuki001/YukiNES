//! iNES mapper 0: NROM-128, NROM-256 and the extended NROM-368 board.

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

/// Mapper 0: NROM.
pub struct MapperNrom {
    extended: bool,
}

impl MapperNrom {
    pub fn new() -> Self {
        Self { extended: false }
    }

    pub(crate) fn for_cart(cart: &CartData) -> Self {
        Self { extended: cart.prg.len() == 48 * 1024 }
    }
}

impl Default for MapperNrom {
    fn default() -> Self {
        Self::new()
    }
}

impl Mapper for MapperNrom {
    fn peek_low(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> Option<u8> {
        self.extended.then(|| self.peek_cpu(cart, addr, ctx))
    }

    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn has_exp_reads(&self) -> bool {
        self.extended
    }

    fn wram_enabled(&self) -> bool {
        !self.extended
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        // NROM-368 exposes 46 KiB above the I/O region. The first 2 KiB
        // of a 48 KiB image are padding.
        if self.extended {
            return if addr >= 0x4800 {
                prg_at(cart, usize::from(addr - 0x4000))
            } else {
                ctx.open_bus
            };
        }
        let mask = if cart.prg.len() >= 32768 { 0x7FFF } else { 0x3FFF };
        prg_at(cart, (addr & mask) as usize)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &CpuBusCtx) {}
    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_at(cart, (addr & 0x1FFF) as usize)
    }
    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        chr_set(cart, (addr & 0x1FFF) as usize, val);
    }
}
