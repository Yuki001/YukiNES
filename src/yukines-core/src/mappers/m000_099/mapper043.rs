//! Mapper 43 — TONY-I, YS-612 and multicart conversions.
//!
//! `$4022` selects the 8 KiB PRG page at `$C000`. The 12-bit counter
//! fires a one-shot IRQ after 4096 CPU cycles.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn chr_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.chr.get(index).copied().unwrap_or(0)
}

fn write_chr(cart: &mut CartData, index: usize, value: u8) {
    if cart.chr_is_ram && index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

const SINGLE_CART_PRG: usize = 80 * 1024;
const SINGLE_CART_BANKS: [u8; 8] = [4, 3, 4, 4, 4, 7, 5, 6];
const MULTICART_BANKS: [u8; 8] = [4, 3, 5, 3, 6, 3, 7, 3];

/// Mapper 43.
pub struct Mapper043 {
    reg: u8,
    swap: u8,
    irq_enabled: bool,
    irq_count: i32,
    irq_asserted: bool,
}

impl Mapper043 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper043 {
        Mapper043 {
            reg: if cart.prg.len() == SINGLE_CART_PRG {
                SINGLE_CART_BANKS[0]
            } else {
                0
            },
            swap: 0,
            irq_enabled: false,
            irq_count: 0,
            irq_asserted: false,
        }
    }
}

impl Mapper for Mapper043 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // $6000-$7FFF is PRG bank (swap ? 0 : 2), not WRAM
        let bank = if self.swap != 0 { 0 } else { 2 };
        prg_page(cart, bank, 8192, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        self.cpu_write(cart, addr, value, ctx);
    }

    fn peek_cpu_exp(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x5000 {
            return ctx.open_bus;
        }
        // A11 is unconnected on the 2 KiB chip. The dump repeats it four
        // times to pad the interval between the 64 KiB and 8 KiB chips.
        if cart.prg.len() == SINGLE_CART_PRG {
            prg_page(cart, 32, 2048, addr)
        } else {
            prg_page(cart, 16, 4096, addr)
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        self.cpu_write(cart, addr, value, ctx);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = match addr {
            a if a < 0x8000 => {
                if self.swap != 0 {
                    0
                } else {
                    2
                }
            }
            a if a < 0xA000 => 1,
            a if a < 0xC000 => 0,
            a if a < 0xE000 => i32::from(self.reg),
            _ => {
                if self.swap != 0 {
                    8
                } else {
                    9
                }
            }
        };
        prg_page(cart, bank, 8192, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0xF1FF {
            0x4022 => {
                let banks = if cart.prg.len() == SINGLE_CART_PRG {
                    SINGLE_CART_BANKS
                } else {
                    MULTICART_BANKS
                };
                self.reg = banks[usize::from(value & 7)];
            }
            0x4120 => self.swap = value & 1,
            0x8122 | 0x4122 => {
                self.irq_enabled = (value & 1) != 0;
                self.irq_asserted = false;
                self.irq_count = 0;
            }
            _ => {}
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if !self.irq_enabled {
            return;
        }
        self.irq_count += 1;
        if self.irq_count >= 4096 {
            self.irq_enabled = false;
            self.irq_asserted = true;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_page(cart, 0, 8192, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        write_chr(cart, usize::from(addr & 0x1FFF), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
        w.write_u8(self.swap);
        w.write_bool(self.irq_enabled);
        w.write_i32(self.irq_count);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        self.swap = r.read_u8()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_count = r.read_i32()?;
        self.irq_asserted = r.read_bool()?;
        Ok(())
    }
}
