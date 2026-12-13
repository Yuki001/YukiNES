//! Mapper 108: FDS conversions with fixed upper PRG and an 8 KiB latch.

use crate::error::EmuResult;
use crate::mappers::common::fds_regs::FdsRegs;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper108 {
    reg: u8,
    submapper: u8,
    fds: FdsRegs,
}

impl Mapper108 {
    pub fn new(cart: &mut CartData) -> Self {
        // The small CHR-ROM board ties the $6000 window to the last page.
        // Unspecified CHR-RAM boards retain the dual-range latch decode.
        let submapper = match cart.submapper {
            1..=4 => cart.submapper,
            _ if !cart.chr_is_ram && cart.prg.len() <= 32768 => 4,
            _ if !cart.chr_is_ram => 2,
            _ => 0,
        };
        Self {
            reg: 0,
            submapper,
            fds: FdsRegs::power_on(),
        }
    }
}

impl Mapper for Mapper108 {
    fn peek_low(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> Option<u8> {
        Some(self.peek_cpu(cart, addr, ctx))
    }

    crate::mappers::common::fds_regs::fds_audio!();

    fn power_on(&mut self, _cart: &mut CartData) {
        self.reg = 0;
        self.fds = FdsRegs::power_on();
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.fds.read(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.fds.write(addr, value);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x8000..=0xFFFF => cart.read_prg_bank(-1, 32768, usize::from(addr)),
            0x6000..=0x7FFF => {
                let bank = if self.submapper == 4 { -1 } else { i32::from(self.reg) };
                cart.read_prg_bank(bank, 8192, usize::from(addr))
            }
            _ => self.fds.read(addr, ctx.open_bus),
        }
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let selected = match self.submapper {
            1 => addr >= 0xF000,
            2 => addr >= 0xE000,
            3 | 4 => addr >= 0x8000,
            _ => (0x8000..=0x8FFF).contains(&addr) || addr >= 0xF000,
        };
        if selected {
            self.reg = value;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let bank = if cart.chr_is_ram { 0 } else { i32::from(self.reg) };
        cart.read_chr_bank(bank, 8192, usize::from(addr))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        cart.write_chr_bank(0, 8192, usize::from(addr), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
        w.write_bytes(b"F108");
        self.fds.save(w);
    }

    fn load_state(&mut self, _cart: &mut CartData, r: &mut StateReader<'_>, _version: i32) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        if r.consume_prefix(b"F108") {
            self.fds.load(r)?;
        } else {
            self.fds = FdsRegs::power_on();
        }
        Ok(())
    }
}
