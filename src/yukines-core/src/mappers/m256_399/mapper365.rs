//! Asder PC-95. The last PRG window has its low bank bit tied high.
use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper365 {
    prg: [u8; 4],
    chr: [u8; 8],
}

impl Default for Mapper365 {
    fn default() -> Self {
        Self {
            prg: [0xfc, 0xfd, 0xfe, 0xff],
            chr: [0; 8],
        }
    }
}

impl Mapper for Mapper365 {
    fn power_on(&mut self, _: &mut CartData) {
        *self = Self::default();
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _: &CpuBusCtx) -> u8 {
        let bank = self.prg[usize::from(addr >> 13 & 3)];
        cart.read_prg_bank(i32::from(bank), 8192, usize::from(addr & 0x1fff))
    }

    fn cpu_write(&mut self, _: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        match addr {
            0x8000..=0x9fff => {
                let slot = usize::from(addr & 3);
                self.prg[slot] = value | u8::from(slot == 3);
            }
            0xa000..=0xbfff => self.chr[usize::from(addr & 7)] = value,
            _ => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        let bank = self.chr[usize::from(addr >> 10 & 7)];
        cart.read_chr_bank(i32::from(bank), 1024, usize::from(addr & 1023))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        let bank = self.chr[usize::from(addr >> 10 & 7)];
        cart.write_chr_bank(i32::from(bank), 1024, usize::from(addr & 1023), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.prg);
        w.write_bytes(&self.chr);
    }

    fn load_state(&mut self, _: &mut CartData, r: &mut StateReader<'_>, _: i32) -> EmuResult<()> {
        r.read_into(&mut self.prg)?;
        self.prg[3] |= 1;
        r.read_into(&mut self.chr)
    }
}
