//! 810706 multicart. The 128 KiB mirrored bank group follows the two
//! switchable groups on 589 and precedes them on 762.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, horizontal_when, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 589 (810706).
pub struct Mapper589 {
    /// `Latch_address`.
    addr: u16,
    /// `Latch_data`.
    data: u8,
    /// 8 KiB PRG pages for `$8000-$FFFF`.
    prg: PrgMap,
}

impl Mapper589 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper589 {
        let mut board = Mapper589 {
            addr: 0,
            data: 0,
            prg: PrgMap::EMPTY,
        };
        board.sync(cart);
        board
    }

    /// Applies the latches.
    fn sync(&mut self, cart: &mut CartData) {
        let addr = self.addr;
        let data = self.data;
        let (switched, mirrored) = if cart.mapper_number == 762 {
            (8, 0)
        } else {
            (0, 16)
        };
        if addr & 0x20 != 0 {
            let base = switched + i32::from(addr >> 1 & 0x08);
            self.prg.set16(cart, 0x8000, base | i32::from(data & 0x07));
            self.prg.set16(cart, 0xC000, base | 0x07);
        } else {
            let base = mirrored | i32::from(addr >> 1 & 0x07);
            self.prg.set16(cart, 0x8000, base);
            self.prg.set16(cart, 0xC000, base);
        }
        cart.mirroring = horizontal_when(addr & 0x01 != 0);
    }
}

impl Mapper for Mapper589 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.addr = 0;
        self.data = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.addr = 0;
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
        // Address latched on a falling edge of data bit 3 only.
        if self.data & 0x08 != 0 && value & 0x08 == 0 {
            self.addr = addr;
        }
        self.data = value;
        self.sync(cart);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr & 0x1FFF)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, 0, true, addr & 0x1FFF, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.addr);
        w.write_u8(self.data);
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.addr = r.read_u16()?;
        self.data = r.read_u8()?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
