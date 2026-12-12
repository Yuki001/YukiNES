//! Mapper 451 — Impact Soft C-IM2-BASE (`451.c`) with flash ROM.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper451 {
    core: Nes2Mmc3Core,
    flash: Vec<u8>,
    flash_manufacturer: u8,
    flash_model: u8,
    flash_state: u8,
    flash_sector: u32,
    flash_magic1: u32,
    flash_magic2: u32,
    flash_magic_mask: u32,
    flash_timeout: i32,
}

impl Mapper451 {
    pub fn new(cart: &mut CartData) -> Mapper451 {
        cart.battery = true;
        let mut board = Mapper451 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            flash: cart.prg.clone(),
            flash_manufacturer: 0,
            flash_model: 0,
            flash_state: 0,
            flash_sector: 0,
            flash_magic1: 0,
            flash_magic2: 0,
            flash_magic_mask: 0,
            flash_timeout: 0,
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
        self.core.prg8[0] = 0;
        self.core.prg8[1] = i32::from(self.core.regs[7]);
        self.core.prg8[2] = if (self.core.cmd & 0x40) != 0 {
            i32::from(self.core.regs[6])
        } else {
            0xFE
        };
        self.core.prg8[3] = 0x30;
        self.core.sync_chr(0xFF, 0);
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

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        if self.flash.is_empty() {
            return self.core.read_prg(cart, addr);
        }
        let slot = usize::from((addr >> 13) & 3);
        let banks = (self.flash.len() / 8192).max(1) as i32;
        let bank = self.core.prg8[slot].rem_euclid(banks) as usize;
        self.flash
            .get(bank * 8192 + usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    fn flash_offset(&self, addr: u16) -> u32 {
        let slot = usize::from((addr >> 13) & 3);
        let banks = (self.flash.len() / 8192).max(1) as i32;
        let bank = self.core.prg8[slot].rem_euclid(banks) as u32;
        (bank << 13) | u32::from(addr & 0x1FFF)
    }

    fn flash_read(&self, cart: &CartData, addr: u16) -> u8 {
        if self.flash_state == 0x90 {
            return if (addr & 1) != 0 {
                self.flash_model
            } else {
                self.flash_manufacturer
            };
        }
        let base = self.read_prg(cart, addr);
        if self.flash_timeout != 0 {
            let toggle = if (self.flash_timeout & 1) != 0 {
                0x40
            } else {
                0x00
            };
            (base ^ toggle) & !0x88
        } else {
            base
        }
    }

    fn flash_write(&mut self, full_address: u32, value: u8) {
        let compare = full_address & self.flash_magic_mask;
        if self.flash.is_empty() {
            return;
        }
        let size = self.flash.len() as u32;
        let mut full = full_address & (size - 1);
        match self.flash_state {
            0x00 => {
                if compare == self.flash_magic1 && value == 0xAA {
                    self.flash_state = 0x01;
                }
            }
            0x01 => {
                if compare == self.flash_magic2 && value == 0x55 {
                    self.flash_state = 0x02;
                }
            }
            0x02 => {
                if compare == self.flash_magic1 {
                    self.flash_state = value;
                }
            }
            0x80 => {
                if compare == self.flash_magic1 && value == 0xAA {
                    self.flash_state = 0x81;
                }
            }
            0x81 => {
                if compare == self.flash_magic2 && value == 0x55 {
                    self.flash_state = 0x82;
                }
            }
            0x82 => {
                if value == 0x30 {
                    full &= !(self.flash_sector - 1);
                    let end = (full + self.flash_sector).min(size) as usize;
                    self.flash[full as usize..end].fill(0xFF);
                    self.flash_timeout = self.flash_sector as i32;
                } else if value == 0x10 && compare == self.flash_magic1 {
                    self.flash.fill(0xFF);
                    self.flash_timeout = size as i32;
                } else if value == 0xF0 {
                    self.flash_state = 0;
                }
            }
            0x90 => {
                if value == 0xF0 {
                    self.flash_state = 0;
                }
            }
            0xA0 => {
                if let Some(cell) = self.flash.get_mut(full as usize) {
                    *cell = value;
                }
                self.flash_state = 0;
            }
            _ => {}
        }
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let offset = self.flash_offset(addr);
        self.flash_write(offset, value);
        match addr & 0xE000 {
            0xA000 => {
                let arg = (addr & 1) as u8;
                self.core.write_cmd(0xA000, arg);
                self.sync(cart);
            }
            0xC000 => {
                let low = (addr & 0xFF) as u8;
                self.write_irq(0xC000, low.wrapping_sub(1));
                self.write_irq(0xC001, 0);
                let target = if (addr & 0xFF) == 0xFF {
                    0xE000
                } else {
                    0xE001
                };
                self.write_irq(target, 0);
            }
            0xE000 => {
                let value = (((addr << 2) & 8) | (addr & 1)) as u8;
                let banks = [
                    value << 3,
                    (value << 3) | 2,
                    (value << 3) | 4,
                    (value << 3) | 5,
                    (value << 3) | 6,
                    (value << 3) | 7,
                    value | 0x20,
                    value | 0x10,
                ];
                for (slot, bank) in banks.iter().enumerate() {
                    self.core.write_cmd(0x8000, 0x40 | slot as u8);
                    self.core.write_cmd(0x8001, *bank);
                }
                self.sync(cart);
            }
            _ => {}
        }
    }
}

impl Mapper for Mapper451 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn wants_cpu_tick(&self) -> bool {
        self.flash_timeout != 0
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.flash_manufacturer = 0x37;
        self.flash_model = 0x86;
        self.flash_sector = 0x10000;
        self.flash_magic1 = 0x555;
        self.flash_magic2 = 0x2AA;
        self.flash_magic_mask = 0x0FFF;
        self.flash_state = 0;
        self.flash_timeout = 0;
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.reset_regs();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.irq_asserted = false;
        self.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x5FFF => ctx.open_bus,
            0x6000..=0x7FFF => 0,
            _ => self.flash_read(cart, addr),
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x0000..=0x5FFF => ctx.open_bus,
            0x6000..=0x7FFF => 0,
            _ => self.flash_read(cart, addr),
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_rom(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.flash_timeout != 0 {
            self.flash_timeout -= 1;
            if self.flash_timeout == 0 {
                self.flash_state = 0;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            self.core.clock_irq_counter();
        }
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        vec![self.flash.clone()]
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if let Some(image) = blocks.first().filter(|image| image.len() == self.flash.len()) {
            self.flash.copy_from_slice(image);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_sized_bytes(&self.flash);
        w.write_u8(self.flash_manufacturer);
        w.write_u8(self.flash_model);
        w.write_u8(self.flash_state);
        w.write_u32(self.flash_sector);
        w.write_u32(self.flash_magic1);
        w.write_u32(self.flash_magic2);
        w.write_u32(self.flash_magic_mask);
        w.write_i32(self.flash_timeout);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        let flash = r.read_sized_bytes()?.to_vec();
        if !self.flash.is_empty() {
            self.flash = flash;
        }
        self.flash_manufacturer = r.read_u8()?;
        self.flash_model = r.read_u8()?;
        self.flash_state = r.read_u8()?;
        self.flash_sector = r.read_u32()?;
        self.flash_magic1 = r.read_u32()?;
        self.flash_magic2 = r.read_u32()?;
        self.flash_magic_mask = r.read_u32()?;
        self.flash_timeout = r.read_i32()?;
        Ok(())
    }
}
