//! Mapper 618 — FC 4-in-1 NS32 MMC3 multicart (`618.c`).
//!
//! Submapper 2 uses a second, address-derived latch (`exp2`) alongside the data
//! latch, including its single-screen mirroring mode.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{
    mirror_from_code, Nes2Mmc3Core, MMC3_TYPE_SHARP,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper618 {
    submapper: u8,
    reg: u8,
    exp2: u8,
    core: Nes2Mmc3Core,
    kick_master: bool,
}

impl Mapper618 {
    pub fn new(cart: &mut CartData) -> Mapper618 {
        let mut board = Mapper618 {
            submapper: cart.submapper,
            reg: 0,
            exp2: 0,
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn initial_reg(&self) -> u8 {
        match self.submapper {
            2 => 0x00,
            1 => 0xC3,
            _ => 0xC2,
        }
    }

    fn chr_bank(&self, slot: u8) -> i32 {
        if self.submapper < 2 && self.reg & 0x80 != 0 {
            (self.core.chr_bank(slot & 4 | ((slot >> 1) & 1)) << 1) | i32::from(slot & 1)
        } else {
            self.core.chr_bank(slot)
        }
    }

    fn sync_prg(&mut self, cart: &CartData, and: i32, or: i32) {
        self.core.sync_prg(and, or);
        self.update_kick_master(cart);
    }

    fn sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            let bank = (self.chr_bank(slot) & and) | or;
            self.core.set_chr1(u16::from(slot) << 10, bank);
        }
    }

    fn update_kick_master(&mut self, cart: &CartData) {
        self.kick_master = self.core.read_prg(cart, 0xF885) == 0xA2
            && self.core.read_prg(cart, 0xF886) == 0x08
            && self.core.read_prg(cart, 0xF887) == 0xCA
            && self.core.read_prg(cart, 0xF888) == 0xD0
            && self.core.read_prg(cart, 0xF894) == 0x20
            && self.core.read_prg(cart, 0xF895) == 0xA7
            && self.core.read_prg(cart, 0xF896) == 0xFA
            && self.core.read_prg(cart, 0xF897) == 0xAD;
    }

    fn sync(&mut self, cart: &mut CartData) {
        let r0 = self.reg;
        match self.submapper {
            2 => {
                let r1 = self.exp2;
                let chr_and = if r1 & 0x04 != 0 {
                    0xFF
                } else if r0 & 0x80 != 0 {
                    0x3F
                } else {
                    0x7F
                };
                let chr_or = ((i32::from(r0) << 5) & 0x100)
                    | ((i32::from(r0) << 1) & 0x80)
                    | ((i32::from(r0) >> 1) & 0x40);
                let prg_or = (i32::from(r0) << 3) & 0x30;
                if r1 & 0x04 != 0 {
                    self.core.set_prg32(
                        (prg_or >> 2)
                            | (i32::from(r0 >> 4) & 0x01)
                            | ((i32::from(r0) << 1) & 0x02),
                    );
                } else {
                    self.sync_prg(cart, 0x0F, prg_or);
                }
                self.sync_chr(chr_and, chr_or & !chr_and);
                if r1 & 0x08 != 0 {
                    let code = if self.core.chr_bank(0) & 0x80 != 0 { 3 } else { 2 };
                    self.core.set_mirror(cart, mirror_from_code(code));
                } else {
                    self.core.sync_mirror(cart);
                }
            }
            1 => {
                self.sync_prg(cart, 0x0F, i32::from(r0) << 4);
                if r0 & 0x80 != 0 {
                    self.sync_chr(0x1FF, 0x200);
                } else {
                    self.sync_chr(0x0FF, (i32::from(r0) << 7) & 0x100);
                }
                self.core.sync_mirror(cart);
            }
            _ => {
                if r0 & 0x02 != 0 {
                    self.sync_prg(
                        cart,
                        0x0F,
                        ((i32::from(r0) >> 1) & 0x20) | ((i32::from(r0) << 2) & 0x10),
                    );
                } else {
                    self.core.set_prg32(
                        ((i32::from(r0) >> 3) & 0x08)
                            | (i32::from(r0) & 0x04)
                            | (i32::from(r0 >> 4) & 0x01)
                            | ((i32::from(r0) << 1) & 0x02),
                    );
                }
                if r0 & 0x80 != 0 {
                    self.sync_chr(0x1FF, 0x200);
                } else {
                    self.sync_chr(0x0FF, (i32::from(r0) << 6) & 0x100);
                }
                self.core.sync_mirror(cart);
            }
        }
    }

    fn read_low(&self, addr: u16) -> u8 {
        if self.core.asic_wram_readable() {
            0
        } else {
            (addr >> 8) as u8
        }
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.core.asic_wram_writable() {
            self.reg = value;
            self.exp2 = (addr & 0xFF) as u8;
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper618 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = self.initial_reg();
        self.exp2 = 0x01;
        self.core.reset_regs();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.power_on(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            ctx.open_bus
        } else if addr < 0x8000 {
            self.read_low(addr)
        } else {
            self.core.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.write_low(cart, addr, value);
        } else if self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            if self.kick_master && ctx.scanline == 238 {
                self.core.clock_irq_counter();
            }
            self.core.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.reg);
        w.write_u8(self.exp2);
        w.write_bool(self.kick_master);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.reg = r.read_u8()?;
        self.exp2 = r.read_u8()?;
        self.kick_master = r.read_bool()?;
        Ok(())
    }
}
