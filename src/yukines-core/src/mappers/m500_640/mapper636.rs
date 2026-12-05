//! Mapper 636 — Top Star discrete latch multicart with a 24C02 I2C EEPROM.
//!
//! (`asic_latch.c` plus
//! `eeprom_24C0x.c`): the write data is the 32 KiB PRG bank, `$6000-$7FFF`
//! answers with the EEPROM output bit and the same window's writes clock the
//! chip with D2 = SCL and D0 = SDA. The EEPROM array is a battery block and
//! part of the save state, while the protocol state is only reset at power-on.

use crate::error::EmuResult;
use crate::mappers::common::eeprom::Eeprom24C02;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 636 (Top Star).
pub struct Mapper636 {
    /// `Latch_data`.
    data: u8,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
    /// The board's 24C02 EEPROM.
    eeprom: Eeprom24C02,
    /// Mirroring from the iNES header.
    header_mirroring: Mirroring,
}

impl Mapper636 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper636 {
        let mut board = Mapper636 {
            data: 0,
            prg: PrgMap::EMPTY,
            eeprom: Eeprom24C02::new(),
            header_mirroring: cart.mirroring,
        };
        board.sync(cart);
        board
    }

    /// Applies the latched data.
    fn sync(&mut self, cart: &mut CartData) {
        let data = self.data;
        let bank = i32::from(data >> 1 & 0x0F) | i32::from(data >> 3 & 0x10);
        self.prg.set32(cart, bank);
        cart.mirroring = self.header_mirroring;
    }
}

impl Mapper for Mapper636 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.data = 0;
        // `M636Power` calls `x24c02_init`: protocol state only, the array comes
        // from the battery image.
        self.eeprom.init();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.data = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.data = value;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.eeprom.out
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let scl = (value >> 2) & 1;
        let sda = value & 1;
        self.eeprom.write(scl, sda);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr & 0x1FFF)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, 0, true, addr & 0x1FFF, value);
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        vec![self.eeprom.data.to_vec()]
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if let Some(block) = blocks.first() {
            let len = block.len().min(256);
            self.eeprom.data[..len].copy_from_slice(&block[..len]);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.data);
        self.prg.save(w);
        self.eeprom.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.data = r.read_u8()?;
        self.prg.load(r)?;
        self.eeprom.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
