//! Mapper 82 — Taito X1-017 (battery-backed 8 KiB WRAM, CHR bank swap).
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg8(cart: &CartData, bank: i32, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / 8192);
    let b = bank.rem_euclid(banks);
    cart.prg
        .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
        .copied()
        .unwrap_or(0)
}

/// Mapper 82.
pub struct Mapper082 {
    regs: [u8; 9],
    ctrl: u8,
}

impl Mapper082 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper082 {
        let board = Mapper082 {
            regs: [0; 9],
            ctrl: 0,
        };
        board.update_mirror(cart);
        board
    }

    /// `setmirror(ctrl & 1)`: 0 = horizontal, 1 = vertical.
    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if (self.ctrl & 1) != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }

    /// `prgBits(val)` with `is552 == 0`.
    fn prg_bits(value: u8) -> i32 {
        i32::from(value >> 2)
    }

    fn chr_map(&self, cart: &CartData, addr: u16) -> usize {
        let addr = addr & 0x1FFF;
        let banks2 = i32::max(1, cart.chr.len() as i32 / 2048);
        let banks1 = i32::max(1, cart.chr.len() as i32 / 1024);
        // swap = (ctrl & 2) << 11; windows at base ^ swap
        let a = addr ^ u16::from(self.ctrl & 2) << 11;
        if a < 0x0800 {
            let b = (i32::from(self.regs[0] >> 1)).rem_euclid(banks2);
            return (b * 2048) as usize | usize::from(addr & 0x7FF);
        }
        if a < 0x1000 {
            let b = (i32::from(self.regs[1] >> 1)).rem_euclid(banks2);
            return (b * 2048) as usize | usize::from(addr & 0x7FF);
        }
        let i = 2 + usize::from((a - 0x1000) >> 10);
        let b = i32::from(self.regs[i]).rem_euclid(banks1);
        (b * 1024) as usize | usize::from(addr & 0x3FF)
    }
}

impl Mapper for Mapper082 {
    // X1-017 registers live inside the $6000-$7FFF WRAM window, so WRAM access
    // is gated here instead of by the bus; battery .sav is `Cart.Wram`.
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        cart.wram[usize::from(addr & 0x1FFF)]
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x7EF0..=0x7EFC).contains(&addr) {
            // M82Write
            if addr <= 0x7EF5 {
                self.regs[usize::from(addr & 7)] = value;
            } else {
                // `$7EF7-$7EF9` are not X1-017 registers: the reference leaves
                // them unwritten (converting them into bank registers breaks
                // SD Keiji / any ROM that stores scratch bytes there).
                match addr {
                    0x7EF6 => {
                        self.ctrl = value & 3;
                        self.update_mirror(cart);
                    }
                    0x7EFA => self.regs[6] = value,
                    0x7EFB => self.regs[7] = value,
                    0x7EFC => self.regs[8] = value,
                    _ => {}
                }
            }
            return;
        }
        let index = usize::from(addr & 0x1FFF);
        cart.wram[index] = value;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = if addr < 0xA000 {
            Self::prg_bits(self.regs[6])
        } else if addr < 0xC000 {
            Self::prg_bits(self.regs[7])
        } else if addr < 0xE000 {
            Self::prg_bits(self.regs[8])
        } else {
            -1 // ~0 -> last 8 KiB
        };
        prg8(cart, bank, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = if addr < 0xA000 {
            Self::prg_bits(self.regs[6])
        } else if addr < 0xC000 {
            Self::prg_bits(self.regs[7])
        } else if addr < 0xE000 {
            Self::prg_bits(self.regs[8])
        } else {
            -1
        };
        prg8(cart, bank, addr)
    }

    // X1-017 has no $8000-$FFFF registers of its own
    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let index = self.chr_map(cart, addr);
        cart.chr.get(index).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let index = self.chr_map(cart, addr);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        w.write_u8(self.ctrl);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        self.ctrl = r.read_u8()?;
        self.update_mirror(cart);
        Ok(())
    }
}
