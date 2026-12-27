//! Mapper 82 — Taito X1-017 with PRG bank numbers on D2–D7.

use crate::error::EmuResult;
use crate::mappers::families::taito_x1017::X1017Ports;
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
    ports: X1017Ports,
}

impl Mapper082 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper082 {
        let board = Mapper082 {
            regs: [0; 9],
            ctrl: 0,
            ports: X1017Ports::new(),
        };
        board.update_mirror(cart);
        board
    }

    /// Control bit 0 selects horizontal or vertical mirroring.
    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if (self.ctrl & 1) != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }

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
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.ports.tick();
    }

    fn irq_line(&self) -> bool {
        self.ports.irq_line()
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.ports.peek(cart, addr)
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.ports.read(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x7EF0..=0x7EF5 => self.regs[usize::from(addr & 7)] = value,
            0x7EF6 => {
                self.ctrl = value & 3;
                self.update_mirror(cart);
            }
            0x7EFA..=0x7EFC => self.regs[6 + usize::from(addr - 0x7EFA)] = value,
            _ => self.ports.write(cart, addr, value),
        }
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
        self.ports.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        self.ctrl = r.read_u8()?;
        self.ports.load(cart, r)?;
        self.update_mirror(cart);
        Ok(())
    }
}
