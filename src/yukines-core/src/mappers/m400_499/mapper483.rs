//! NES 2.0 mapper 483: 3927 reset-cycled SLROM/CNROM/SEROM multicart.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper483 {
    core: Nes2Mmc1Core,
    game: u8,
    latch: u8,
    mode483: u8,
}

impl Mapper483 {
    pub fn new(cart: &mut CartData) -> Mapper483 {
        let mut board = Mapper483 {
            core: Nes2Mmc1Core::new(true, false),
            game: 0,
            latch: 0,
            mode483: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.chr_writable = true;
        if self.mode483 == 0 {
            self.core.sync_mirror(cart);
            self.core.sync_prg(cart, 0x07, i32::from(self.game) << 3);
            self.core.sync_chr(cart, 0x1F, i32::from(self.game) << 5);
        } else if self.mode483 == 1 {
            self.core.set_prg32(cart, 0x0C + i32::from(self.game) - 3);
            self.core.set_chr8(
                cart,
                0x30 | ((i32::from(self.game) - 3) << 2) | i32::from(self.latch & 0x03),
            );
            cart.mirroring = Mirroring::Vertical;
        } else {
            self.core.set_prg32(cart, 0x0F);
            self.core.sync_chr(cart, 0x07, 0x78);
            self.core.sync_mirror(cart);
        }
    }

    fn apply_mode(&mut self, cart: &mut CartData, clear: bool) {
        self.mode483 = if self.game <= 2 {
            0
        } else if self.game <= 5 {
            1
        } else {
            2
        };
        if clear {
            if self.mode483 == 1 {
                self.latch = 0;
            } else {
                self.core.clear();
            }
        }
        self.sync(cart);
    }

    fn write_mmc1(&mut self, cart: &mut CartData, cycle: i64, addr: u16, value: u8) {
        if self.core.write(cycle, addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper483 {
    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.game = 0;
        self.apply_mode(cart, true);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.game = if self.game + 1 >= 7 { 0 } else { self.game + 1 };
        self.apply_mode(cart, true);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        if self.mode483 == 1 {
            self.latch = value;
            self.sync(cart);
        } else {
            self.write_mmc1(cart, ctx.cpu_cycle, addr, value);
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.core.cpu_tick();
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.game);
        w.write_u8(self.latch);
        w.write_u8(self.mode483);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.game = r.read_u8()?;
        self.latch = r.read_u8()?;
        self.mode483 = r.read_u8()?;
        self.sync(cart);
        Ok(())
    }
}
