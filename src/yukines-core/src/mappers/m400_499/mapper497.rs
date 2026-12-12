//! Subor LOGO switches the upper pattern table on nametable page reads.
use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper497 {
    control: u8,
    page: u8,
    ciram: [u8; 4096],
}

impl Default for Mapper497 {
    fn default() -> Self {
        Self {
            control: 0,
            page: 0,
            ciram: [0; 4096],
        }
    }
}

impl Mapper497 {
    fn bank(&self, addr: u16) -> i32 {
        if addr < 0x1000 {
            0
        } else if self.control & 2 == 0 || (self.control & 1 != 0 && self.page == 3) {
            1
        } else {
            i32::from(self.page) + 2
        }
    }
}

impl Mapper for Mapper497 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.ciram.fill(0);
        self.reset(cart);
    }

    fn reset(&mut self, _: &mut CartData) {
        self.control = 0;
        self.page = 0;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _: &CpuBusCtx) -> u8 {
        cart.read_prg_bank(0, 32768, usize::from(addr))
    }

    fn cpu_write(&mut self, _: &mut CartData, _: u16, value: u8, _: &CpuBusCtx) {
        self.control = value;
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn read_nt(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        if addr & 0xff == 0 {
            self.page = (addr >> 8) as u8 & 3;
        }
        self.peek_nt(cart, addr, ctx)
    }

    fn peek_nt(&self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        self.ciram[cart.mirroring.ciram_index(addr)]
    }

    fn write_nt(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        self.ciram[cart.mirroring.ciram_index(addr)] = value;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        cart.read_chr_bank(self.bank(addr), 4096, usize::from(addr))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        cart.write_chr_bank(self.bank(addr), 4096, usize::from(addr), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.control);
        w.write_u8(self.page);
        w.write_bytes(&self.ciram);
    }

    fn load_state(&mut self, _: &mut CartData, r: &mut StateReader<'_>, _: i32) -> EmuResult<()> {
        self.control = r.read_u8()?;
        self.page = r.read_u8()? & 3;
        r.read_into(&mut self.ciram)
    }
}
