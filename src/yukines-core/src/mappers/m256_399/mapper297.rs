//! NES 2.0 mapper 297: 2-in-1 Uzi Lightgun, with MMC1 and Mapper 70 modes.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper297 {
    core: Nes2Mmc1Core,
    submapper: u8,
    mode: u8,
    latch: u8,
    /// MMC1 drives the bus until the first mode or latch write.
    boot_mapping: bool,
}

impl Mapper297 {
    pub fn new(cart: &mut CartData) -> Mapper297 {
        let mut board = Mapper297 {
            core: Nes2Mmc1Core::new(false, false),
            submapper: cart.submapper,
            mode: 0,
            latch: 0,
            boot_mapping: false,
        };
        board.sync(cart);
        board
    }

    fn sync_mirror(&self, cart: &mut CartData) {
        if self.submapper != 7 {
            self.core.sync_mirror(cart);
        }
    }

    fn sync_prg(&mut self, cart: &CartData) {
        let base = i32::from((self.mode & 1) << 3);

        let bank = i32::from(self.core.reg[3]);
        match self.core.reg[0] & 0x0C {
            0x0C => {
                self.core.set_prg16(cart, false, (bank & 0x07) + base);
                self.core.set_prg16(cart, true, (0x0F & 0x07) + base);
            }
            0x08 => {
                self.core.set_prg16(cart, true, (bank & 0x07) + base);
                self.core.set_prg16(cart, false, base);
            }
            _ => {
                let base2 = (bank & 6) | base;
                self.core.set_prg16(cart, false, base2);
                self.core.set_prg16(cart, true, base2 + 1);
            }
        }
    }

    fn sync_chr(&mut self, cart: &CartData) {
        let add = i32::from((self.mode & 1) << 5);
        if self.core.reg[0] & 0x10 != 0 {
            self.core
                .set_chr4(cart, false, (i32::from(self.core.reg[1]) & 0x1F) + add);
            self.core
                .set_chr4(cart, true, (i32::from(self.core.reg[2]) & 0x1F) + add);
        } else {
            self.core.set_chr8(
                cart,
                ((i32::from(self.core.reg[1]) >> 1) & 0x1F) + (add >> 1),
            );
        }
    }

    fn sync_mmc1(&mut self, cart: &mut CartData) {
        self.sync_mirror(cart);
        self.sync_chr(cart);
        self.sync_prg(cart);
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.chr_writable = true;
        if self.boot_mapping || self.mode & 1 != 0 {
            self.sync_mmc1(cart);
            return;
        }
        let base = i32::from((self.mode & 2) << 1);
        self.core
            .set_prg16(cart, false, base | i32::from((self.latch >> 4) & 3));
        self.core.set_prg16(cart, true, base | 3);
        self.core.set_chr8(cart, i32::from(self.latch & 0x0F));
        cart.mirroring = Mirroring::Vertical;
    }

    fn write_mmc1(&mut self, cart: &mut CartData, cycle: i64, addr: u16, value: u8) {
        if self.core.write(cycle, addr, value) {
            self.sync_mmc1(cart);
        }
    }
}

impl Mapper for Mapper297 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.mode = 0;
        self.latch = 0;
        self.boot_mapping = true;
        self.sync(cart);
    }

    fn reset(&mut self, _cart: &mut CartData) {}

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
        if self.mode & 1 != 0 {
            self.write_mmc1(cart, ctx.cpu_cycle, addr, value);
        } else {
            self.boot_mapping = false;
            self.latch = value;
            self.sync(cart);
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr == 0x4120 {
            self.boot_mapping = false;
            self.mode = value;
            self.sync(cart);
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
        w.write_u8(self.mode);
        w.write_u8(self.latch);
        if self.boot_mapping {
            w.write_bytes(b"B297");
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.mode = r.read_u8()?;
        self.latch = r.read_u8()?;
        self.boot_mapping = r.consume_prefix(b"B297");
        self.sync(cart);
        Ok(())
    }
}
