//! Shared MMC1 serializer and window helpers for NES 2.0 MMC1 derivatives
//! (`boards/mmc1.c` and `boards/asic_mmc1.c`).

use crate::error::EmuResult;
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Shared MMC1 shift register, write filter, and PRG/CHR window table.
#[derive(Clone, Debug)]
pub(crate) struct Nes2Mmc1Core {
    pub(crate) uses_asic: bool,
    pub(crate) is_mmc1a: bool,
    pub(crate) reg: [u8; 4],
    pub(crate) buffer: u8,
    pub(crate) shift: u8,
    /// Legacy two-cycle filter: cycle of the last `$80` write.
    pub(crate) lreset: i64,
    /// Modern `asic_mmc1.c` filter countdown.
    pub(crate) filter: u8,
    /// Four 8 KiB PRG windows (`$8000`, `$A000`, `$C000`, `$E000`).
    pub(crate) prg8: [u32; 4],
    /// Eight 1 KiB CHR windows (`$0000..$1FFF`).
    pub(crate) chr1k: [u32; 8],
    pub(crate) chr_writable: bool,
}

impl Nes2Mmc1Core {
    pub(crate) fn new(uses_asic: bool, is_mmc1a: bool) -> Nes2Mmc1Core {
        Nes2Mmc1Core {
            uses_asic,
            is_mmc1a,
            reg: [0x0C, 0, 0, 0],
            buffer: 0,
            shift: 0,
            lreset: 0,
            filter: 0,
            prg8: [0; 4],
            chr1k: [0; 8],
            chr_writable: true,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.reg = [0x0C, 0, 0, 0];
        self.buffer = 0;
        self.shift = 0;
        self.filter = 0;
        self.lreset = 0;
    }

    /// Processes an MMC1 serial register write. Returns `true` when the board
    /// should re-sync its windows.
    pub(crate) fn write(&mut self, cycle: i64, addr: u16, value: u8) -> bool {
        if self.uses_asic {
            let mut changed = false;
            if value & 0x80 != 0 {
                self.reg[0] |= 0x0C;
                self.shift = 0;
                self.buffer = 0;
                changed = true;
            } else if self.filter == 0 {
                self.buffer |= (value & 1) << self.shift;
                self.shift += 1;
                if self.shift == 5 {
                    self.reg[usize::from((addr >> 13) & 3)] = self.buffer;
                    self.shift = 0;
                    self.buffer = 0;
                    changed = true;
                }
            }
            self.filter = 2;
            return changed;
        }
        if cycle < self.lreset + 2 {
            return false;
        }
        if value & 0x80 != 0 {
            self.reg[0] |= 0x0C;
            self.shift = 0;
            self.buffer = 0;
            self.lreset = cycle;
            return true;
        }
        self.buffer |= (value & 1) << self.shift;
        self.shift += 1;
        if self.shift == 5 {
            self.reg[usize::from((addr >> 13) & 3)] = self.buffer;
            self.shift = 0;
            self.buffer = 0;
            return true;
        }
        false
    }

    /// Decrements the modern ASIC two-cycle write filter (call from `cpu_tick`).
    pub(crate) fn cpu_tick(&mut self) {
        if self.filter > 0 {
            self.filter -= 1;
        }
    }

    /// `MMC1_getCHRBank`.
    pub(crate) fn chr_bank(&self, bank: u8) -> i32 {
        if self.reg[0] & 0x10 != 0 {
            i32::from(self.reg[1 + usize::from(bank)])
        } else {
            i32::from((self.reg[1] & !1) | bank)
        }
    }

    /// `MMC1_getPRGBank`.
    pub(crate) fn prg_bank(&self, bank: u8) -> i32 {
        let result = if self.reg[0] & 0x08 != 0 {
            if self.reg[0] & 0x04 != 0 {
                i32::from(self.reg[3]) | (i32::from(bank) * 0x0F)
            } else {
                i32::from(self.reg[3]) & (i32::from(bank) * 0x0F)
            }
        } else {
            i32::from(self.reg[3] & !1) | i32::from(bank)
        };
        if self.reg[3] & 0x10 != 0 && self.is_mmc1a {
            (result & 0x07) | i32::from(self.reg[3] & 0x08)
        } else {
            result & 0x0F
        }
    }

    /// Whether WRAM is enabled by `$E000` bit 4 (or always on MMC1A).
    pub(crate) fn wram_enabled(&self) -> bool {
        self.is_mmc1a || self.reg[3] & 0x10 == 0
    }

    /// Applies standard MMC1 `$8000` bits 0..1 mirroring.
    pub(crate) fn sync_mirror(&self, cart: &mut CartData) {
        cart.mirroring = match self.reg[0] & 3 {
            0 => Mirroring::SingleLow,
            1 => Mirroring::SingleHigh,
            2 => Mirroring::Vertical,
            _ => Mirroring::Horizontal,
        };
    }

    pub(crate) fn set_prg16(&mut self, cart: &CartData, upper: bool, bank: i32) {
        let count = cart.prg_bank_count(16384) as i32;
        let bank = bank.rem_euclid(count) as u32;
        let first = if upper { 2 } else { 0 };
        self.prg8[first] = bank * 2;
        self.prg8[first + 1] = bank * 2 + 1;
    }

    pub(crate) fn set_prg32(&mut self, cart: &CartData, bank: i32) {
        let count = cart.prg_bank_count(32768) as i32;
        let bank = bank.rem_euclid(count) as u32;
        for (i, slot) in self.prg8.iter_mut().enumerate() {
            *slot = bank * 4 + i as u32;
        }
    }

    pub(crate) fn set_chr4(&mut self, cart: &CartData, upper: bool, bank: i32) {
        let count = (cart.chr.len() / 4096).max(1) as i32;
        let bank = bank.rem_euclid(count) as u32;
        let first = if upper { 4 } else { 0 };
        for i in 0..4 {
            self.chr1k[first + i] = bank * 4 + i as u32;
        }
    }

    pub(crate) fn set_chr8(&mut self, cart: &CartData, bank: i32) {
        let count = (cart.chr.len() / 8192).max(1) as i32;
        let bank = bank.rem_euclid(count) as u32;
        for (i, slot) in self.chr1k.iter_mut().enumerate() {
            *slot = bank * 8 + i as u32;
        }
    }

    /// Standard `MMC1_syncPRG(and, or)` using `prg_bank`.
    pub(crate) fn sync_prg(&mut self, cart: &CartData, and: i32, or: i32) {
        let lo = (self.prg_bank(0) & and) | or;
        let hi = (self.prg_bank(1) & and) | or;
        self.set_prg16(cart, false, lo);
        self.set_prg16(cart, true, hi);
    }

    /// Standard `MMC1_syncCHR(and, or)` using `chr_bank`.
    pub(crate) fn sync_chr(&mut self, cart: &CartData, and: i32, or: i32) {
        let lo = (self.chr_bank(0) & and) | or;
        let hi = (self.chr_bank(1) & and) | or;
        self.set_chr4(cart, false, lo);
        self.set_chr4(cart, true, hi);
    }

    pub(crate) fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let page = self.prg8[((addr >> 13) & 3) as usize] as usize;
        cart.prg
            .get(page * 8192 + usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        if cart.chr.is_empty() {
            return 0;
        }
        let page = self.chr1k[((addr >> 10) & 7) as usize] as usize;
        let index = (page * 1024 + usize::from(addr & 0x3FF)) % cart.chr.len();
        cart.chr[index]
    }

    pub(crate) fn write_chr(&self, cart: &mut CartData, addr: u16, value: u8) {
        if !cart.chr_is_ram || !self.chr_writable || cart.chr.is_empty() {
            return;
        }
        let page = self.chr1k[((addr >> 10) & 7) as usize] as usize;
        let index = (page * 1024 + usize::from(addr & 0x3FF)) % cart.chr.len();
        cart.chr[index] = value;
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        w.write_u8(self.buffer);
        w.write_u8(self.shift);
        w.write_i64(self.lreset);
        w.write_u8(self.filter);
        for p in self.prg8 {
            w.write_u32(p);
        }
        for c in self.chr1k {
            w.write_u32(c);
        }
        w.write_bool(self.chr_writable);
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.buffer = r.read_u8()?;
        self.shift = r.read_u8()?;
        self.lreset = r.read_i64()?;
        self.filter = r.read_u8()?;
        for p in &mut self.prg8 {
            *p = r.read_u32()?;
        }
        for c in &mut self.chr1k {
            *c = r.read_u32()?;
        }
        self.chr_writable = r.read_bool()?;
        Ok(())
    }
}
