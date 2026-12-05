//! Shared Konami VRC2/VRC4 ASIC core for NES 2.0 VRC2/4 derivatives
//! (`boards/asic_vrc2and4.c`).

use crate::error::EmuResult;
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Where one 1 KiB CHR page comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChrSlot {
    /// Main CHR ROM/RAM chip (bank in 1 KiB units).
    Chip(i32),
    /// Board-private CHR RAM (bank in 1 KiB units, `setchr1r(0x10, ...)`).
    Ram(i32),
    /// CIRAM page (`SetupCartCHRMapping(0x10, NTARAM + page * 0x400, ...)`).
    Ciram(u8),
}

/// Shared VRC2/VRC4 ASIC register file, pin decoder, VRC4 IRQ prescaler, and windows.
#[derive(Clone, Debug)]
pub(crate) struct Nes2Vrc24Core {
    pub(crate) is_vrc4: bool,
    pub(crate) use_repeat: bool,
    pub(crate) a0: u16,
    pub(crate) a1: u16,
    pub(crate) prg: [u8; 2],
    pub(crate) chr: [u16; 8],
    pub(crate) mirroring: u8,
    /// bit0 = WRAM enable, bit1 = PRG A14 swap.
    pub(crate) misc: u8,
    /// `VRC2_pins`: `$6000-$6FFF` Microwire pin latch.
    pub(crate) pins: u8,
    // ---- shared VRC4 IRQ ----
    pub(crate) irq_latch: u8,
    pub(crate) irq_mode: u8,
    pub(crate) irq_count: u8,
    pub(crate) irq_cycles: i16,
    pub(crate) irq_asserted: bool,
    // ---- windows ----
    pub(crate) prg8: [i32; 4],
    pub(crate) low_prg: Option<i32>,
    pub(crate) chr_slot: [ChrSlot; 8],
}

impl Nes2Vrc24Core {
    pub(crate) fn new(is_vrc4: bool, use_repeat: bool, a0: u16, a1: u16) -> Nes2Vrc24Core {
        Nes2Vrc24Core {
            is_vrc4,
            use_repeat,
            a0,
            a1,
            prg: [0; 2],
            chr: [0, 1, 2, 3, 4, 5, 6, 7],
            mirroring: 0,
            misc: 1,
            pins: 0,
            irq_latch: 0,
            irq_mode: 0,
            irq_count: 0,
            irq_cycles: 0,
            irq_asserted: false,
            prg8: [0; 4],
            low_prg: None,
            chr_slot: [ChrSlot::Chip(0); 8],
        }
    }

    pub(crate) fn clear(&mut self) {
        self.prg = [0; 2];
        self.chr = [0, 1, 2, 3, 4, 5, 6, 7];
        self.mirroring = 0;
        self.misc = 1;
        self.pins = 0;
        self.irq_latch = 0;
        self.irq_mode = 0;
        self.irq_count = 0;
        self.irq_cycles = 0;
        self.irq_asserted = false;
    }

    /// `VRC24_getPRGBank`.
    pub(crate) fn vrc_prg_bank(&self, bank: u8) -> i32 {
        let mut bank = i32::from(bank);
        if (bank & 1) == 0 && (self.misc & 2) != 0 {
            bank ^= 2;
        }
        if (bank & 2) != 0 {
            0xFE | (bank & 1)
        } else {
            i32::from(self.prg[(bank & 1) as usize])
        }
    }

    /// `VRC24_getCHRBank`.
    pub(crate) fn vrc_chr_bank(&self, bank: u8) -> i32 {
        i32::from(self.chr[usize::from(bank & 7)])
    }

    /// Decodes the two register-select pins from `addr`.
    pub(crate) fn decode_reg(&self, addr: u16) -> u16 {
        let bit0 = u16::from((addr & self.a0) != 0);
        let bit1 = u16::from((addr & self.a1) != 0);
        (addr & 0xF000) | (bit1 << 1) | bit0
    }

    /// `VRC24_writeReg`. Returns `true` when PRG/CHR/mirroring registers changed
    /// (caller should call `sync`).
    pub(crate) fn write_reg(&mut self, addr: u16, value: u8) -> bool {
        let decoded = self.decode_reg(addr);
        match decoded & 0xF003 {
            0x8000..=0x8003 => {
                self.prg[0] = value;
                true
            }
            0xA000..=0xA003 => {
                self.prg[1] = value;
                true
            }
            0x9000..=0x9003 => {
                if !self.is_vrc4 {
                    self.mirroring = value & 1;
                } else if (decoded & 2) == 0 {
                    self.mirroring = value & 3;
                } else {
                    self.misc = value;
                }
                true
            }
            0xB000..=0xE003 => {
                let index = usize::from((((decoded >> 12) - 0xB) << 1) | ((decoded >> 1) & 1));
                if (decoded & 1) == 0 {
                    self.chr[index] = (self.chr[index] & 0xFF0) | u16::from(value & 0x0F);
                } else {
                    self.chr[index] = (self.chr[index] & 0x00F) | (u16::from(value) << 4);
                }
                true
            }
            0xF000 if self.is_vrc4 => {
                self.irq_latch = (self.irq_latch & 0xF0) | (value & 0x0F);
                false
            }
            0xF001 if self.is_vrc4 => {
                self.irq_latch = (self.irq_latch & 0x0F) | (value << 4);
                false
            }
            0xF002 if self.is_vrc4 => {
                self.irq_mode = value;
                self.irq_asserted = false;
                if (value & 2) != 0 {
                    self.irq_count = self.irq_latch;
                    self.irq_cycles = 341;
                }
                false
            }
            0xF003 if self.is_vrc4 => {
                self.irq_asserted = false;
                if self.use_repeat {
                    let repeat = self.irq_mode & 1;
                    self.irq_mode = (self.irq_mode & !2) | (repeat << 1);
                }
                false
            }
            _ => false,
        }
    }

    /// `VRC4_cpuCycle` (1 CPU cycle).
    pub(crate) fn tick_vrc4_irq(&mut self) {
        if (self.irq_mode & 2) == 0 {
            return;
        }
        let clock = if (self.irq_mode & 4) != 0 {
            true
        } else {
            self.irq_cycles -= 3;
            if self.irq_cycles <= 0 {
                self.irq_cycles += 341;
                true
            } else {
                false
            }
        };
        if clock {
            if self.irq_count == 0xFF {
                self.irq_count = self.irq_latch;
                self.irq_asserted = true;
            } else {
                self.irq_count = self.irq_count.wrapping_add(1);
            }
        }
    }

    /// `VRC24_syncPRG(and, or)`.
    pub(crate) fn sync_prg(&mut self, and: i32, or: i32) {
        for slot in 0..4u8 {
            self.prg8[usize::from(slot)] = (self.vrc_prg_bank(slot) & and) | or;
        }
    }

    /// `VRC24_syncCHR(and, or)`.
    pub(crate) fn sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            self.chr_slot[usize::from(slot)] = ChrSlot::Chip((self.vrc_chr_bank(slot) & and) | or);
        }
    }

    /// `VRC24_syncMirror`.
    pub(crate) fn sync_mirror(&self, cart: &mut CartData) {
        let mask = if self.is_vrc4 { 3 } else { 1 };
        cart.mirroring = match self.mirroring & mask {
            0 => Mirroring::Vertical,
            1 => Mirroring::Horizontal,
            2 => Mirroring::SingleLow,
            _ => Mirroring::SingleHigh,
        };
    }

    pub(crate) fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let slot = ((addr >> 13) & 3) as usize;
        cart.read_prg_bank(self.prg8[slot], 8192, usize::from(addr & 0x1FFF))
    }

    pub(crate) fn read_chr(&self, cart: &CartData, chr_ram: &[u8], nt_ram: &[u8], addr: u16) -> u8 {
        let slot = self.chr_slot[((addr >> 10) & 7) as usize];
        let offset = usize::from(addr & 0x3FF);
        match slot {
            ChrSlot::Chip(bank) => cart.read_chr_bank(bank, 1024, offset),
            ChrSlot::Ram(bank) => {
                if chr_ram.is_empty() {
                    0
                } else {
                    let banks = (chr_ram.len() / 1024).max(1) as i32;
                    let idx = bank.rem_euclid(banks) as usize * 1024 + offset;
                    chr_ram.get(idx).copied().unwrap_or(0)
                }
            }
            ChrSlot::Ciram(page) => {
                let idx = (usize::from(page & 1) << 10) | offset;
                nt_ram.get(idx).copied().unwrap_or(0)
            }
        }
    }

    pub(crate) fn write_chr(
        &self,
        cart: &mut CartData,
        chr_ram: &mut [u8],
        nt_ram: &mut [u8],
        addr: u16,
        value: u8,
    ) {
        let slot = self.chr_slot[((addr >> 10) & 7) as usize];
        let offset = usize::from(addr & 0x3FF);
        match slot {
            ChrSlot::Chip(bank) => {
                if cart.chr_is_ram && !cart.chr.is_empty() {
                    let banks = (cart.chr.len() / 1024).max(1) as i32;
                    let idx = bank.rem_euclid(banks) as usize * 1024 + offset;
                    if let Some(cell) = cart.chr.get_mut(idx) {
                        *cell = value;
                    }
                }
            }
            ChrSlot::Ram(bank) => {
                if !chr_ram.is_empty() {
                    let banks = (chr_ram.len() / 1024).max(1) as i32;
                    let idx = bank.rem_euclid(banks) as usize * 1024 + offset;
                    if let Some(cell) = chr_ram.get_mut(idx) {
                        *cell = value;
                    }
                }
            }
            ChrSlot::Ciram(page) => {
                let idx = (usize::from(page & 1) << 10) | offset;
                if let Some(cell) = nt_ram.get_mut(idx) {
                    *cell = value;
                }
            }
        }
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_u16(self.a0);
        w.write_u16(self.a1);
        w.write_bytes(&self.prg);
        for c in self.chr {
            w.write_u16(c);
        }
        w.write_u8(self.mirroring);
        w.write_u8(self.misc);
        w.write_u8(self.pins);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_mode);
        w.write_u8(self.irq_count);
        w.write_i16(self.irq_cycles);
        w.write_bool(self.irq_asserted);
        for p in self.prg8 {
            w.write_i32(p);
        }
        w.write_bool(self.low_prg.is_some());
        w.write_i32(self.low_prg.unwrap_or(0));
        for s in self.chr_slot {
            match s {
                ChrSlot::Chip(b) => {
                    w.write_u8(0);
                    w.write_i32(b);
                }
                ChrSlot::Ram(b) => {
                    w.write_u8(1);
                    w.write_i32(b);
                }
                ChrSlot::Ciram(p) => {
                    w.write_u8(2);
                    w.write_i32(i32::from(p));
                }
            }
        }
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.a0 = r.read_u16()?;
        self.a1 = r.read_u16()?;
        r.read_into(&mut self.prg)?;
        for c in &mut self.chr {
            *c = r.read_u16()?;
        }
        self.mirroring = r.read_u8()?;
        self.misc = r.read_u8()?;
        self.pins = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_mode = r.read_u8()?;
        self.irq_count = r.read_u8()?;
        self.irq_cycles = r.read_i16()?;
        self.irq_asserted = r.read_bool()?;
        for p in &mut self.prg8 {
            *p = r.read_i32()?;
        }
        let has_low = r.read_bool()?;
        let low = r.read_i32()?;
        self.low_prg = has_low.then_some(low);
        for s in &mut self.chr_slot {
            let tag = r.read_u8()?;
            let val = r.read_i32()?;
            *s = match tag {
                1 => ChrSlot::Ram(val),
                2 => ChrSlot::Ciram(val as u8),
                _ => ChrSlot::Chip(val),
            };
        }
        Ok(())
    }
}
