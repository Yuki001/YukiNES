//! Mapper 1: MMC1.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 1: MMC1 (SLROM and friends).
pub struct MapperMmc1 {
    shift: i32,
    shift_count: i32,
    control: i32,
    chr_bank0: i32,
    chr_bank1: i32,
    prg_bank: i32,
    banked_wram: bool,
    /// False for UNIF PCBs without a `$6000-$7FFF` WRAM chip.
    has_wram: bool,
}

impl MapperMmc1 {
    /// Creates an MMC1 board.
    ///
    /// SOROM/SXROM banked WRAM: >16KB -> CHR reg0 bits 2-3
    /// select among 4 pages; >8KB -> bit 3 selects among 2 pages. With the
    /// default 8KB the bus fast path handles `$6000-$7FFF` directly, so the
    /// decision is made once here and exposed through `wram_enabled()`.
    pub fn new(cart: &CartData) -> Self {
        MapperMmc1 {
            shift: 0,
            shift_count: 0,
            control: 0x0C,
            chr_bank0: 0,
            chr_bank1: 0,
            prg_bank: 0,
            banked_wram: cart.wram.len() > 8192,
            has_wram: !cart.from_unif || cart.prg_ram_size > 0,
        }
    }

    fn wram_bank(&self, cart: &CartData) -> usize {
        if cart.wram.len() > 16384 {
            ((self.chr_bank0 >> 2) & 3) as usize
        } else {
            ((self.chr_bank0 >> 3) & 1) as usize
        }
    }

    fn prg_mode(&self) -> i32 {
        (self.control >> 2) & 3
    }

    fn chr_mode(&self) -> i32 {
        (self.control >> 4) & 1
    }

    fn prg_at(&self, cart: &CartData, index: usize) -> u8 {
        if cart.prg.is_empty() {
            0
        } else {
            cart.prg[index % cart.prg.len()]
        }
    }

    fn chr_at(&self, cart: &CartData, index: usize) -> u8 {
        if cart.chr.is_empty() {
            0
        } else {
            cart.chr[index % cart.chr.len()]
        }
    }

    fn chr_bank_at(&self, cart: &CartData, addr: usize) -> usize {
        let chr_banks = (cart.chr.len() / 4096).max(1) as i32;
        if addr < 0x1000 {
            if self.chr_mode() == 0 {
                ((self.chr_bank0 & !1) & (chr_banks - 1)) as usize
            } else {
                (self.chr_bank0 & (chr_banks - 1)) as usize
            }
        } else if self.chr_mode() == 0 {
            (((self.chr_bank0 & !1) + 1) & (chr_banks - 1)) as usize
        } else {
            (self.chr_bank1 & (chr_banks - 1)) as usize
        }
    }
}

impl Default for MapperMmc1 {
    fn default() -> Self {
        MapperMmc1 {
            shift: 0,
            shift_count: 0,
            control: 0x0C,
            chr_bank0: 0,
            chr_bank1: 0,
            prg_bank: 0,
            banked_wram: false,
            has_wram: true,
        }
    }
}

impl Mapper for MapperMmc1 {
    fn wram_enabled(&self) -> bool {
        // UNIF MMC1 boards whose PCB has no WRAM chip (`SLROM`, `SGROM`, ...)
        // leave `$6000-$7FFF` floating.
        self.has_wram && !self.banked_wram
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if !self.has_wram {
            return ctx.open_bus;
        }
        let index = self.wram_bank(cart) * 8192 + (addr & 0x1FFF) as usize;
        if cart.wram.is_empty() {
            0
        } else {
            cart.wram[index % cart.wram.len()]
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let index = self.wram_bank(cart) * 8192 + (addr & 0x1FFF) as usize;
        let len = cart.wram.len();
        if len > 0 {
            cart.wram[index % len] = value;
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let prg_banks = (cart.prg.len() / 16384).max(1) as i32;
        // SUROM/SXROM: CHR reg 0 bit 4 supplies PRG A18
        let offs = self.chr_bank0 & 0x10;
        match self.prg_mode() {
            0 | 1 => {
                let bank = ((self.prg_bank & !1) + offs).rem_euclid(prg_banks);
                self.prg_at(cart, (addr & 0x7FFF) as usize + bank as usize * 16384)
            }
            2 => {
                if addr < 0xC000 {
                    let bank = offs.rem_euclid(prg_banks);
                    self.prg_at(cart, (addr & 0x3FFF) as usize + bank as usize * 16384)
                } else {
                    let bank = (self.prg_bank + offs).rem_euclid(prg_banks);
                    self.prg_at(cart, (addr & 0x3FFF) as usize + bank as usize * 16384)
                }
            }
            _ => {
                if addr < 0xC000 {
                    let bank = (self.prg_bank + offs).rem_euclid(prg_banks);
                    self.prg_at(cart, (addr & 0x3FFF) as usize + bank as usize * 16384)
                } else {
                    let bank = (0xF + offs).rem_euclid(prg_banks);
                    self.prg_at(cart, (addr & 0x3FFF) as usize + bank as usize * 16384)
                }
            }
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        // Register state is untouched by reads, so the shared read path is safe.
        let mut clone = MapperMmc1 {
            shift: self.shift,
            shift_count: self.shift_count,
            control: self.control,
            chr_bank0: self.chr_bank0,
            chr_bank1: self.chr_bank1,
            prg_bank: self.prg_bank,
            banked_wram: self.banked_wram,
            has_wram: self.has_wram,
        };
        clone.cpu_read(cart, addr, ctx)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            let len = cart.wram.len();
            if len > 0 {
                cart.wram[(addr & 0x1FFF) as usize % len] = value;
            }
            return;
        }

        // Note: the real MMC1 ignores writes on consecutive CPU cycles (used by
        // some games' init routines); not emulated here.

        if (value & 0x80) != 0 {
            self.shift = 0;
            self.shift_count = 0;
            self.control |= 0x0C;
            return;
        }

        self.shift |= ((value & 1) as i32) << self.shift_count;
        self.shift_count += 1;
        if self.shift_count < 5 {
            return;
        }
        self.shift_count = 0;

        let reg = (addr >> 13) & 3;
        match reg {
            0 => {
                self.control = self.shift;
                cart.mirroring = match self.control & 3 {
                    0 => Mirroring::SingleLow,
                    1 => Mirroring::SingleHigh,
                    2 => Mirroring::Vertical,
                    _ => Mirroring::Horizontal,
                };
            }
            1 => self.chr_bank0 = self.shift,
            2 => self.chr_bank1 = self.shift,
            _ => self.prg_bank = self.shift,
        }
        self.shift = 0;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = (addr & 0x1FFF) as usize;
        let bank = self.chr_bank_at(cart, addr);
        self.chr_at(cart, (bank * 4096) | (addr & 0x0FFF))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        // banked write so CHR RAM larger than 8KB stays reachable
        if cart.chr_is_ram {
            let addr = (addr & 0x1FFF) as usize;
            let bank = self.chr_bank_at(cart, addr);
            let len = cart.chr.len();
            if len > 0 {
                cart.chr[((bank * 4096) | (addr & 0x0FFF)) % len] = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_i32(self.shift);
        w.write_i32(self.shift_count);
        w.write_i32(self.control);
        w.write_i32(self.chr_bank0);
        w.write_i32(self.chr_bank1);
        w.write_i32(self.prg_bank);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.shift = r.read_i32()?;
        self.shift_count = r.read_i32()?;
        self.control = r.read_i32()?;
        self.chr_bank0 = r.read_i32()?;
        self.chr_bank1 = r.read_i32()?;
        self.prg_bank = r.read_i32()?;
        // The control register owns the mirroring: re-apply it so a restored
        // machine reports the same nametable layout as the saved one.
        cart.mirroring = match self.control & 3 {
            0 => Mirroring::SingleLow,
            1 => Mirroring::SingleHigh,
            2 => Mirroring::Vertical,
            _ => Mirroring::Horizontal,
        };
        Ok(())
    }
}
