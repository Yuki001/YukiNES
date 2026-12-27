//! Mapper 164 — Dongda PEC-9588 / Yancheng cy2000-3.
//!
//! Writes to `$5000-$57FF` update
//! one of eight registers that select the UNROM-512 / UNROM-128 / BNROM PRG
//! layout, the mirroring and the EEPROM control lines; `$5400-$57FF` reads
//! return the inverted 93C66 data bit on D2.

use crate::error::EmuResult;
use crate::mappers::common::chr_latch::NametableLatch;
use crate::mappers::common::eeprom::Eeprom93c6;
use crate::mappers::families::yancheng;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 164.
pub struct Mapper164 {
    reg: [u8; 8],
    latch: NametableLatch,
    eeprom: Eeprom93c6,
    have_eeprom: bool,
    prg16_lo: i32,
    prg16_hi: i32,
}

impl Mapper164 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper164 {
        let mut board = Mapper164 {
            reg: [0; 8],
            latch: NametableLatch::default(),
            eeprom: Eeprom93c6::c66(),
            have_eeprom: !cart.nes2 || cart.prg_ram_save_size == 512,
            prg16_lo: 0,
            prg16_hi: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let prg_low = i32::from((self.reg[0] & 0x0F) | ((self.reg[0] >> 1) & 0x10));
        let prg_high = i32::from(self.reg[1] << 5);
        match i32::from(((self.reg[0] >> 5) & 2) | ((self.reg[0] >> 4) & 1)) {
            0 => {
                // UNROM-512
                self.prg16_lo = prg_high | prg_low;
                self.prg16_hi = prg_high | 0x1F;
            }
            1 => {
                // Open bus on Yancheng cy2000-3, expansion cartridge on the
                // Dongda PEC-9588: hardware changes nothing here.
            }
            2 => {
                // UNROM-448+64 (LOGO program on the Dongda PEC-9588)
                self.prg16_lo = prg_high | prg_low;
                self.prg16_hi = prg_high | if prg_low >= 0x1C { 0x1C } else { 0x1E };
            }
            _ => {
                // UNROM-128 or BNROM
                if (prg_low & 0x10) != 0 {
                    self.prg16_lo =
                        prg_high | ((prg_low << 1) & 0x10) | (prg_low & 0x0F);
                    self.prg16_hi =
                        prg_high | ((prg_low << 1) & 0x10) | 0x0F;
                } else {
                    let bank = (prg_high >> 1) | prg_low;
                    self.prg16_lo = bank * 2;
                    self.prg16_hi = bank * 2 + 1;
                }
            }
        }

        cart.mirroring = if (self.reg[0] & 0x10) != 0 && (self.reg[3] & 0x80) == 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }
}

impl Mapper for Mapper164 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.eeprom.power_on();
        self.reset(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg.fill(0);
        self.latch = NametableLatch::default();
        self.eeprom.write(false, false, false);
        self.sync(cart);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn load_trainer(&mut self, cart: &mut CartData, trainer: &[u8]) {
        yancheng::load_trainer(cart, trainer);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        yancheng::read_ram(cart, addr, ctx.open_bus)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        yancheng::write_ram(cart, addr, value);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            self.prg16_lo
        } else {
            self.prg16_hi
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            self.prg16_lo
        } else {
            self.prg16_hi
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if !(0x5400..=0x57ff).contains(&addr) {
            ctx.open_bus
        } else if self.have_eeprom {
            u8::from(!self.eeprom.read()) << 2
        } else {
            self.reg[2] & 4
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // hardware write handler covers $5000-$57FF only
        if (0x5000..=0x57FF).contains(&addr) {
            let index = usize::from((addr >> 8) & 7);
            self.reg[index] = value;
            if index == 2 && self.have_eeprom {
                self.eeprom
                    .write(value & 0x10 != 0, value & 0x04 != 0, value & 0x01 != 0);
            }
            self.sync(cart);
        }
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, addr: u16, ctx: &PpuBusCtx) {
        if !ctx.display_only {
            self.latch.clock(addr);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, mut addr: u16, ctx: &PpuBusCtx) -> u8 {
        if !ctx.display_only {
            self.latch.clock(addr);
        }
        if self.reg[0] & 0x80 != 0 {
            addr = self.latch.pattern(addr, 0x1008);
        }
        cart.read_chr_bank(0, 8192, usize::from(addr))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.latch.clock(addr);
        cart.write_chr_bank(0, 8192, usize::from(addr), value);
    }

    // battery .sav: the 93C66 EEPROM contents
    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        if self.have_eeprom {
            vec![self.eeprom.storage().to_vec()]
        } else {
            Vec::new()
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if self.have_eeprom {
            if let Some(block) = blocks.first() {
                self.eeprom.set_storage(block);
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        // Preserve the fixed snapshot layout even for the unpopulated socket.
        self.eeprom.save_164(w);
        self.latch.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.eeprom.load_164(r)?;
        self.latch.load(r, false)?;
        self.sync(cart);
        Ok(())
    }
}
