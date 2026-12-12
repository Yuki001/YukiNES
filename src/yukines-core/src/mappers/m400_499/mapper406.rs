//! Mapper 406 — Impact Soft C-IM2 (`boards/406.c`).
//!
//! Legacy `GenMMC3_*` board whose PRG chip is an SST style flash ROM: every
//! `$8000-$FFFF` write first feeds the flash command state machine with the
//! physical offset the current window maps to, then drives the MMC3 register
//! file. Submapper 1 shifts the register decode by one address bit so the MMC3
//! registers sit at even addresses; the PRG layout itself is the stock
//! `GENPWRAP`/`GENCWRAP` pair (`$8000` bank selectable, `$E000` fixed last).

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 406.
pub struct Mapper406 {
    mmc3: Nes2Mmc3Core,
    /// Cartridge submapper (1 = the shifted MMC3 register decode).
    submapper: u8,
    /// Writable copy of the PRG image the flash chip lives in.
    flash: Vec<u8>,
    /// `flashrom_manufacturer` (`$90` autoselect readback).
    flash_manufacturer: u8,
    /// `flashrom_model` (`$90` autoselect readback).
    flash_model: u8,
    /// `flashrom_state`: the command sequence state.
    flash_state: u8,
    /// Erase sector size (`flashrom_sectorSize`).
    flash_sector: u32,
    /// First unlock address (`flashrom_magic1`).
    flash_magic1: u32,
    /// Second unlock address (`flashrom_magic2`).
    flash_magic2: u32,
    /// Mask applied to the command address (`flashrom_magicMask`).
    flash_magic_mask: u32,
    /// Remaining busy cycles (`flashrom_timeOut`).
    flash_timeout: i32,
}

impl Mapper406 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper406 {
        cart.battery = true;
        let mut board = Mapper406 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            submapper: cart.submapper,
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
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        let manufacturer = if self.submapper == 1 { 0x01 } else { 0xC2 };
        self.flash_setup(manufacturer, 0xA4, 0x10000, 0x5555, 0x2AAA, 0x7FFF);
        self.flash_state = 0;
        self.flash_timeout = 0;
        self.mmc3.reset_regs();
        self.sync(cart);
    }

    /// `MMC3RegReset` plus the `X6502_Reset` IRQ-latch clear. `$A000`/`$A001`
    /// survive a reset.
    fn reset_regs(&mut self) {
        let a000b = self.mmc3.a000b;
        let a001b = self.mmc3.a001b;
        self.mmc3.reset_regs();
        self.mmc3.a000b = a000b;
        self.mmc3.a001b = a001b;
    }

    /// `flashrom_init`.
    fn flash_setup(
        &mut self,
        manufacturer: u8,
        model: u8,
        sector: u32,
        magic1: u32,
        magic2: u32,
        mask: u32,
    ) {
        self.flash_manufacturer = manufacturer;
        self.flash_model = model;
        self.flash_sector = sector;
        self.flash_magic1 = magic1;
        self.flash_magic2 = magic2;
        self.flash_magic_mask = mask;
    }

    /// `FixMMC3CHR` with the stock `GENCWRAP`.
    fn stock_chr(&mut self) {
        let base = if (self.mmc3.cmd & 0x80) != 0 {
            4usize
        } else {
            0
        };
        let reg = self.mmc3.regs;
        self.mmc3.chr1k[base] = ChrSrc::Chip(i32::from(reg[0] & !1));
        self.mmc3.chr1k[base ^ 1] = ChrSrc::Chip(i32::from(reg[0] | 1));
        self.mmc3.chr1k[base ^ 2] = ChrSrc::Chip(i32::from(reg[1] & !1));
        self.mmc3.chr1k[base ^ 3] = ChrSrc::Chip(i32::from(reg[1] | 1));
        self.mmc3.chr1k[base ^ 4] = ChrSrc::Chip(i32::from(reg[2]));
        self.mmc3.chr1k[base ^ 5] = ChrSrc::Chip(i32::from(reg[3]));
        self.mmc3.chr1k[base ^ 6] = ChrSrc::Chip(i32::from(reg[4]));
        self.mmc3.chr1k[base ^ 7] = ChrSrc::Chip(i32::from(reg[5]));
    }

    /// `FixMMC3PRG`/`FixMMC3CHR` with the stock `GENPWRAP`/`GENCWRAP`.
    fn stock_windows(&mut self) {
        let mut prg = [0i32; 4];
        if (self.mmc3.cmd & 0x40) != 0 {
            prg[2] = i32::from(self.mmc3.regs[6]);
            prg[0] = 0x7E;
        } else {
            prg[0] = i32::from(self.mmc3.regs[6]);
            prg[2] = 0x7E;
        }
        prg[1] = i32::from(self.mmc3.regs[7]);
        prg[3] = 0x7F;
        for (slot, bank) in prg.iter().enumerate() {
            self.mmc3.prg8[slot] = bank & 0x7F;
        }
        self.stock_chr();
    }

    /// `406.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        self.stock_windows();
        self.mmc3.sync_mirror(cart);
    }

    /// `Page[A >> 11] + A - PRGptr[0]`: the ROM offset the current window maps
    /// `addr` to.
    fn flash_offset(&self, addr: u16) -> u32 {
        let slot = ((addr >> 13) & 3) as usize;
        let banks = (self.flash.len() / 8192).max(1) as i32;
        let bank = self.mmc3.prg8[slot].rem_euclid(banks) as u32;
        (bank << 13) | u32::from(addr & 0x1FFF)
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let slot = ((addr >> 13) & 3) as usize;
        let bank = self.mmc3.prg8[slot];
        let offset = usize::from(addr & 0x1FFF);
        if !self.flash.is_empty() {
            let banks = (self.flash.len() / 8192).max(1) as i32;
            let index = bank.rem_euclid(banks) as usize;
            return self.flash.get(index * 8192 + offset).copied().unwrap_or(0);
        }
        cart.read_prg_bank(bank, 8192, offset)
    }

    /// `flashrom_read`.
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

    /// `flashrom_write`.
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
                    for byte in &mut self.flash[full as usize..end] {
                        *byte = 0xFF;
                    }
                    self.flash_timeout = self.flash_sector as i32;
                } else if value == 0x10 && compare == self.flash_magic1 {
                    for byte in &mut self.flash {
                        *byte = 0xFF;
                    }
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

    /// `flashrom_cpuCycle`.
    fn flash_tick(&mut self) {
        if self.flash_timeout != 0 {
            self.flash_timeout -= 1;
            if self.flash_timeout == 0 {
                self.flash_state = 0;
            }
        }
    }

    /// `$8000-$FFFF` write: the flash command byte first, then the MMC3
    /// register decode of the (submapper-shifted) address.
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let offset = self.flash_offset(addr);
        self.flash_write(offset, value);
        let effective = if self.submapper == 1 {
            if !(0xA000..0xE000).contains(&addr) {
                addr ^ 0x6000
            } else {
                addr
            }
        } else {
            (addr & 0xE000) | ((addr >> 1) & 0x0001)
        };
        if (effective & 0x4000) != 0 {
            self.mmc3.write_irq(effective, value);
        } else {
            self.mmc3.write_cmd(effective, value);
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper406 {
    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        self.flash_timeout != 0
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.mmc3.irq_asserted = false;
        self.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return 0;
        }
        self.flash_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return 0;
        }
        self.flash_read(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        // `$6000-$7FFF` has no handler on this board.
        if addr >= 0x8000 {
            self.write_rom(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.flash_tick();
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.mmc3.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.mmc3.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if !ctx.rendered_hblank() {
            return;
        }
        self.mmc3.clock_irq_counter();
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
        self.mmc3.save(w);
        w.write_u8(self.submapper);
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
        self.mmc3.load(cart, r)?;
        self.submapper = r.read_u8()?;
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
