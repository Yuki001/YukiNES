//! Mapper 525 — KS7021A VRC2 derivative with packed CHR writes.

use crate::error::EmuResult;
use crate::mappers::common::nes2_vrc24::Nes2Vrc24Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper525 {
    core: Nes2Vrc24Core,
}

impl Mapper525 {
    pub fn new(cart: &mut CartData) -> Mapper525 {
        let mut mapper = Mapper525 {
            core: Nes2Vrc24Core::new(false, true, 0x01, 0x02),
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.sync_prg(0x1F, 0);
        self.core.sync_chr(0x1FF, 0);
        self.core.sync_mirror(cart);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let decoded = self.core.decode_reg(addr);
        if self.core.write_reg(addr, value) {
            if decoded & 0xF000 == 0x9000 {
                self.core.mirroring = value;
            }
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper525 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x8000 {
            self.core.read_prg(cart, addr)
        } else if addr < 0x7000 {
            self.core.pins
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x7000 {
            self.core.pins = value;
            self.sync(cart);
        } else if (0xB000..0xF000).contains(&addr) {
            let index = 0xB000 + (((addr << 11) & 0x3000) | ((addr << 1) & 0x0002));
            self.write_reg(cart, index, value & 0x0F);
            self.write_reg(cart, index | 1, value >> 4);
        } else if addr >= 0x8000 {
            self.write_reg(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x7000 {
            self.core.pins
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x7000 {
            self.core.pins = value;
            self.sync(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], &mut [], addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.core.sync_mirror(cart);
        Ok(())
    }
}
