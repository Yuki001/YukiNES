//! Mapper 68 — Sunsoft-4.
//!
//! The board drives
//! nametables itself (CHR-ROM NTROM mode or a private 2 KiB NT RAM), so the
//! standard mirroring field is not used.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 68.
pub struct Mapper068 {
    chr_reg: [u8; 4], // 2 KiB CHR banks
    nt1: u8,
    nt2: u8,
    mirr: u8,
    prg_reg: u8,
    kogame: u8,
    count: i32, // dual-chip read counter
    force_chip0: bool,
    nt_ram: Vec<u8>,
}

impl Mapper068 {
    /// Creates the board (power-on: `prg_reg = 0`, `kogame = 0`).
    pub fn new(_cart: &mut CartData) -> Mapper068 {
        Mapper068 {
            chr_reg: [0; 4],
            nt1: 0,
            nt2: 0,
            mirr: 0,
            prg_reg: 0,
            kogame: 0,
            count: 0,
            force_chip0: false,
            nt_ram: vec![0u8; 2048],
        }
    }

    fn prg_banks16(cart: &CartData) -> i32 {
        i32::max(1, cart.prg.len() as i32 / 16384)
    }

    fn chr_banks1(cart: &CartData) -> i32 {
        i32::max(1, cart.chr.len() as i32 / 1024)
    }

    fn chr_banks2(cart: &CartData) -> i32 {
        i32::max(1, cart.chr.len() as i32 / 2048)
    }

    /// NTROM mode: nametables sourced from CHR ROM (`mirr` bit 4, no CHR RAM).
    fn ntrom_mode(&self, cart: &CartData) -> bool {
        !cart.chr_is_ram && (self.mirr & 0x10) != 0
    }

    /// 1 KiB CHR ROM page serving nametable slot (0..3) in NTROM mode.
    fn nt_rom_page(&self, cart: &CartData, slot: u16) -> i32 {
        let use_nt2 = match self.mirr & 3 {
            0 => (slot & 1) != 0, // vertical: slots 0,2 = nt1; slots 1,3 = nt2
            1 => slot >= 2,       // horizontal: slots 0,1 = nt1; slots 2,3 = nt2
            2 => false,           // single: all nt1
            _ => true,            // single: all nt2
        };
        // high 128 KiB of CHR ROM
        let v = i32::from(if use_nt2 { self.nt2 } else { self.nt1 } | 0x80);
        v % Self::chr_banks1(cart)
    }

    /// Offset into the private 2 KiB NT RAM for the standard mirroring modes.
    fn nt_ram_offset(&self, addr: u16) -> usize {
        let addr = usize::from(addr & 0xFFF);
        match self.mirr & 3 {
            0 => addr & 0x7FF,                           // vertical
            1 => ((addr >> 1) & 0x400) | (addr & 0x3FF), // horizontal
            2 => addr & 0x3FF,                           // single low
            _ => 0x400 | (addr & 0x3FF),                 // single high
        }
    }

    fn has_second_chip(cart: &CartData) -> bool {
        cart.prg.len() > 128 * 1024
    }
}

impl Mapper for Mapper068 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn read_nt(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0xFFF;
        if self.ntrom_mode(cart) {
            let page = self.nt_rom_page(cart, (addr >> 10) & 3);
            return cart
                .chr
                .get((page * 1024) as usize | usize::from(addr & 0x3FF))
                .copied()
                .unwrap_or(0);
        }
        let index = self.nt_ram_offset(addr);
        self.nt_ram[index]
    }

    fn peek_nt(&self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0xFFF;
        if self.ntrom_mode(cart) {
            let page = self.nt_rom_page(cart, (addr >> 10) & 3);
            return cart
                .chr
                .get((page * 1024) as usize | usize::from(addr & 0x3FF))
                .copied()
                .unwrap_or(0);
        }
        self.nt_ram[self.nt_ram_offset(addr)]
    }

    fn write_nt(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let addr = addr & 0xFFF;
        if self.ntrom_mode(cart) {
            return; // CHR ROM nametables are read-only
        }
        let index = self.nt_ram_offset(addr);
        self.nt_ram[index] = value;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0xC000 {
            // M68Read: 1784 reads while kogame bit 3 is clear force chip 0
            // (After Burner protection)
            if (self.kogame & 8) == 0 {
                self.count += 1;
                if self.count == 1784 {
                    self.force_chip0 = true;
                }
            }
            let chip = if self.force_chip0 || !Self::has_second_chip(cart) {
                0
            } else {
                i32::from(self.kogame)
            };
            let banks = Self::prg_banks16(cart);
            let b = (chip * 8 + i32::from(self.prg_reg & 7)) % banks;
            return cart
                .prg
                .get((b * 16384) as usize | usize::from(addr & 0x3FFF))
                .copied()
                .unwrap_or(0);
        }
        // $C000-$FFFF: fixed 16 KiB bank 7
        let banks = Self::prg_banks16(cart);
        let last = 7 % banks;
        cart.prg
            .get((last * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0xC000 {
            let chip = if self.force_chip0 || !Self::has_second_chip(cart) {
                0
            } else {
                i32::from(self.kogame)
            };
            let banks = Self::prg_banks16(cart);
            let b = (chip * 8 + i32::from(self.prg_reg & 7)) % banks;
            return cart
                .prg
                .get((b * 16384) as usize | usize::from(addr & 0x3FFF))
                .copied()
                .unwrap_or(0);
        }
        let banks = Self::prg_banks16(cart);
        let last = 7 % banks;
        cart.prg
            .get((last * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    // WRAM itself is gated by $F000 bit 4.
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if (self.prg_reg & 0x10) != 0 {
            cart.wram[usize::from(addr & 0x1FFF)]
        } else {
            0xFF
        }
    }

    /// `$6000` write with value 0 resets the dual-chip read counter and
    /// Re-syncs.
    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr == 0x6000 && value == 0 {
            self.count = 0;
            self.force_chip0 = false;
        }
        if (self.prg_reg & 0x10) != 0 {
            let index = usize::from(addr & 0x1FFF);
            cart.wram[index] = value;
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.force_chip0 = false; // every register write re-syncs
        match addr & 0xF000 {
            0x8000 | 0x9000 | 0xA000 | 0xB000 => {
                self.chr_reg[usize::from((addr >> 12) & 3)] = value;
            }
            0xC000 => self.nt1 = value,
            0xD000 => self.nt2 = value,
            0xE000 => self.mirr = value,
            _ => {
                self.prg_reg = value; // bit 4 = WRAM chip enable
                self.kogame = ((value >> 3) & 1) ^ 1;
                let _ = &cart;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = Self::chr_banks2(cart);
        let b = i32::from(self.chr_reg[usize::from(addr >> 11)]).rem_euclid(banks);
        cart.chr
            .get((b * 2048) as usize | usize::from(addr & 0x7FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let addr = addr & 0x1FFF;
        let banks = Self::chr_banks2(cart);
        let b = i32::from(self.chr_reg[usize::from(addr >> 11)]).rem_euclid(banks);
        let index = (b * 2048) as usize | usize::from(addr & 0x7FF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.nt1);
        w.write_u8(self.nt2);
        w.write_u8(self.mirr);
        w.write_u8(self.prg_reg);
        w.write_u8(self.kogame);
        w.write_i32(self.count);
        w.write_bool(self.force_chip0);
        w.write_bytes(&self.chr_reg);
        w.write_bytes(&self.nt_ram);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.nt1 = r.read_u8()?;
        self.nt2 = r.read_u8()?;
        self.mirr = r.read_u8()?;
        self.prg_reg = r.read_u8()?;
        self.kogame = r.read_u8()?;
        self.count = r.read_i32()?;
        self.force_chip0 = r.read_bool()?;
        r.read_into(&mut self.chr_reg)?;
        r.read_into(&mut self.nt_ram)?;
        Ok(())
    }
}
