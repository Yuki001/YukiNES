//! Mapper 374: reset-selected MMC1 multicarts with 4, 8 or 16 games.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper374 {
    core: Nes2Mmc1Core,
    submapper: u8,
    game_mask: u8,
    game: u8,
}

impl Mapper374 {
    pub fn new(cart: &mut CartData) -> Mapper374 {
        // Each populated position needs 128 KiB on both ROMs. The original
        // four-position counter is also used for undersized dumps.
        let game_mask = match cart.prg.len().min(cart.chr_rom_size) / (128 * 1024) {
            16.. => 15,
            8.. => 7,
            _ => 3,
        };
        let mut board = Mapper374 {
            core: Nes2Mmc1Core::new(false, false),
            submapper: cart.submapper,
            game_mask,
            game: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.chr_writable = true;
        if self.submapper != 7 {
            self.core.sync_mirror(cart);
        }
        self.core.sync_prg(cart, 0x07, i32::from(self.game) << 3);
        self.core.sync_chr(cart, 0x1F, i32::from(self.game) << 5);
    }

    fn write_mmc1(&mut self, cart: &mut CartData, cycle: i64, addr: u16, value: u8) {
        if self.core.write(cycle, addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper374 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.game = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.game = (self.game + 1) & self.game_mask;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_mmc1(cart, ctx.cpu_cycle, addr, value);
        }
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
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.game = r.read_u8()? & self.game_mask;
        self.sync(cart);
        Ok(())
    }
}
