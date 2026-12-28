//! Mapper 480 — `480.c` multicart variants.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{
    mirror_from_a000, ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper480 {
    core: Nes2Mmc3Core,
    submapper: u8,
    exp: [u8; 2],
    wram: Vec<u8>,
    chr_ram: Vec<u8>,
}

impl Mapper480 {
    pub fn new(cart: &mut CartData) -> Mapper480 {
        let wram_bytes = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            0
        };
        let chr_ram_bytes = if cart.submapper == 1 { 8192 } else { 0 };
        let mut board = Mapper480 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            submapper: cart.submapper,
            exp: [0; 2],
            wram: vec![0; wram_bytes],
            chr_ram: vec![0; chr_ram_bytes],
        };
        board.core.chr_writable = cart.chr_is_ram;
        board.power_on(cart);
        board
    }

    fn reset_regs(&mut self) {
        let a000b = self.core.a000b;
        let a001b = self.core.a001b;
        self.core.reset_regs();
        self.core.a000b = a000b;
        self.core.a001b = a001b;
    }

    fn sync(&mut self, cart: &mut CartData) {
        let exp0 = i32::from(self.exp[0]);
        let prg_and = match self.submapper {
            1 => {
                if (exp0 & 0x1F) == 0x1F {
                    0x1F
                } else {
                    0x0F
                }
            }
            2 => {
                if (exp0 & 0x0E) == 0x0E {
                    0x1F
                } else {
                    0x0F
                }
            }
            _ => {
                if (exp0 & 0x20) != 0 {
                    0x1F
                } else {
                    0x0F
                }
            }
        };
        for slot in 0..4u8 {
            let value = self.core.prg_bank(slot);
            self.core.prg8[usize::from(slot)] =
                (value & prg_and) | ((exp0 << 4) & !prg_and);
        }
        if self.submapper == 2 && (exp0 & 0x20) != 0 {
            self.core
                .set_prg32((i32::from(self.exp[1]) & 3) | ((exp0 << 2) & !3));
        }
        match self.submapper {
            1 if (exp0 & 0x20) != 0 => {
                for (offset, slot) in self.core.chr1k.iter_mut().enumerate() {
                    *slot = ChrSrc::Ram(offset as i32 & 7);
                }
            }
            2 if (exp0 & 0x10) != 0 => {
                self.core
                    .set_chr2(0x0000, (i32::from(self.core.regs[0]) & 0xFE) | 0x400);
                self.core.set_chr2(
                    0x0800,
                    i32::from(self.core.regs[1]) | 0x01 | 0x400,
                );
                self.core
                    .set_chr2(0x1000, i32::from(self.core.regs[2]) | 0x400);
                self.core
                    .set_chr2(0x1800, i32::from(self.core.regs[5]) | 0x400);
            }
            _ => {
                let chr_and = match self.submapper {
                    1 => {
                        if (exp0 & 0x1F) == 0x19 {
                            0xFF
                        } else {
                            0x7F
                        }
                    }
                    2 => {
                        if (exp0 & 0x0F) == 0x03 || (exp0 & 0x0F) == 0x0F {
                            0xFF
                        } else {
                            0x7F
                        }
                    }
                    _ => {
                        if (exp0 & 0x20) != 0 {
                            0xFF
                        } else {
                            0x7F
                        }
                    }
                };
                for slot in 0..8u8 {
                    let value = self.core.chr_bank(slot);
                    let bank = (value & chr_and) | ((exp0 << 7) & !chr_and);
                    self.core.set_chr1(u16::from(slot) << 10, bank);
                }
            }
        }
        self.core.set_mirror(cart, mirror_from_a000(self.core.a000b));
    }

    fn write_irq(&mut self, addr: u16, value: u8) {
        match addr & 0xE001 {
            0xC000 => self.core.irq_latch = value,
            0xC001 => self.core.irq_reload = true,
            0xE000 => {
                self.core.irq_asserted = false;
                self.core.irq_enabled = false;
            }
            0xE001 => self.core.irq_enabled = true,
            _ => {}
        }
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr < 0xC000 {
            self.core.write_cmd(addr, value);
            self.sync(cart);
        } else {
            self.write_irq(addr, value);
        }
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.submapper == 2 && (self.exp[0] & 0x30) != 0 {
            self.exp[1] = if (addr & 0x100) != 0 {
                (addr >> 4) as u8
            } else {
                ((value << 1) & 2) | ((value >> 4) & 1)
            };
        } else {
            self.exp[0] = (addr & 0xFF) as u8;
        }
        self.sync(cart);
    }

    fn wram_read(&self, addr: u16) -> u8 {
        if self.wram.is_empty() {
            0
        } else {
            self.wram[usize::from(addr & 0x1FFF) % self.wram.len()]
        }
    }
}

impl Mapper for Mapper480 {
    crate::mappers::private_ram!(aux_chr_ram);

    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.exp = [0, 3];
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.reset_regs();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.irq_asserted = false;
        self.exp = [0, 3];
        self.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x5FFF => ctx.open_bus,
            0x6000..=0x7FFF => self.wram_read(addr),
            _ => self.core.read_prg(cart, addr),
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x5FFF => ctx.open_bus,
            0x6000..=0x7FFF => self.wram_read(addr),
            _ => self.core.read_prg(cart, addr),
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x6000..=0x7FFF => self.write_low(cart, addr, value),
            0x8000..=0xFFFF => self.write_rom(cart, addr, value),
            _ => {}
        }
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.wram_read(addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &self.chr_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut self.chr_ram, addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            self.core.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_bytes(&self.exp);
        w.write_sized_bytes(&self.wram);
        w.write_sized_bytes(&self.chr_ram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        r.read_into(&mut self.exp)?;
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        let chr_ram = r.read_sized_bytes()?.to_vec();
        if !self.chr_ram.is_empty() {
            self.chr_ram = chr_ram;
        }
        Ok(())
    }
}
