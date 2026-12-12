//! Dancing Expert. The three controller outputs supply the high CHR bank bits.
use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

#[derive(Default)]
pub struct Mapper604 {
    regs: [u8; 4],
    port: u8,
}

impl Mapper for Mapper604 {
    fn power_on(&mut self, _: &mut CartData) {
        *self = Self::default();
    }
    fn reset(&mut self, cart: &mut CartData) {
        self.power_on(cart);
    }
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _: &CpuBusCtx) -> u8 {
        let bank = if addr < 0xc000 {
            i32::from(self.regs[0])
        } else {
            0xff
        };
        cart.read_prg_bank(bank, 16384, usize::from(addr))
    }

    fn cpu_write(&mut self, _: &mut CartData, _: u16, _: u8, _: &CpuBusCtx) {}

    fn cpu_write_exp(&mut self, _: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        if (0x5000..=0x57ff).contains(&addr) {
            self.regs[usize::from(addr >> 8 & 3)] = value;
        }
    }

    fn cpu_write_4016(&mut self, _: &mut CartData, value: u8) {
        self.port = value;
    }

    fn remaps_controller_ports(&self) -> bool {
        true
    }

    fn cpu_read_controller(&mut self, addr: u16, pad: u8) -> Option<u8> {
        // Active high, parallel: Up, Left, Down, Right, then the four buttons.
        match addr {
            0x4016 => Some(0xfe),
            0x4017 => {
                Some((pad << 4) | ((pad & 0x90) >> 4) | ((pad & 0x40) >> 5) | ((pad & 0x20) >> 3))
            }
            _ => None,
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        let bank = (self.regs[1] & 3) | ((self.port & 7) << 2);
        cart.read_chr_bank(i32::from(bank), 8192, usize::from(addr))
    }
    fn ppu_write(&mut self, _: &mut CartData, _: u16, _: u8, _: &PpuBusCtx) {}

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        w.write_u8(self.port);
    }

    fn load_state(&mut self, _: &mut CartData, r: &mut StateReader<'_>, _: i32) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        self.port = r.read_u8()?;
        Ok(())
    }
}
