//! Boards built from discrete latches with a fixed pattern window.
use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{
    chr8_read, chr8_write, horizontal_when, single_high_when, PrgMap,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Board {
    Fc40,
    Et82,
    ProActionRocky,
    B5068,
    B43236,
}

pub struct Discrete {
    board: Board,
    addr: u16,
    data: u8,
    // The first FC-40 write locks the outer lines. On Rocky this bit
    // instead stores the previous level of the serial clock.
    latched: bool,
    prg: PrgMap,
}

impl Discrete {
    pub fn new(board: Board, cart: &mut CartData) -> Self {
        let mut mapper = Self {
            board,
            addr: 0,
            data: 0,
            latched: false,
            prg: PrgMap::EMPTY,
        };
        mapper.sync(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        let a = i32::from(self.addr);
        let d = i32::from(self.data);
        match self.board {
            Board::Fc40 => {
                if a & 0x60 == 0 {
                    self.prg.set32(cart, ((a >> 2) & !3) | (a & 3));
                    cart.mirroring = Mirroring::Vertical;
                } else {
                    let mask = if a & 0x40 != 0 { 7 } else { 3 };
                    self.prg.set32(cart, ((a >> 2) & !7) | (d & mask));
                    cart.mirroring = single_high_when(d & 0x10 != 0);
                }
            }
            Board::Et82 => {
                let page = ((a >> 1) & 0x20) | (a & 0x1F);
                if a & 0x20 == 0 {
                    self.prg.set16(cart, 0x8000, page | d);
                    self.prg.set16(cart, 0xC000, page | 7);
                } else if a & 1 == 0 {
                    self.prg.set32(cart, page >> 1);
                } else {
                    self.prg.set16(cart, 0x8000, page);
                    self.prg.set16(cart, 0xC000, page);
                }
                cart.mirroring = horizontal_when(a & 0x80 != 0);
            }
            Board::ProActionRocky => {
                self.prg.set16(cart, 0x8000, d);
                self.prg.set16(cart, 0xC000, 0xFF);
            }
            Board::B5068 => {
                self.prg.set16(cart, 0x8000, d);
                self.prg.set16(cart, 0xC000, d | 7 | ((d >> 1) & 8));
            }
            Board::B43236 => {
                if d & 0x40 != 0 {
                    self.prg.set32(cart, d >> 1);
                } else {
                    self.prg.set16(cart, 0x8000, d);
                    self.prg.set16(cart, 0xC000, d | 7);
                }
                cart.mirroring = horizontal_when(d & 0x20 != 0);
            }
        }
    }
}

impl Mapper for Discrete {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.board, cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.addr = 0;
        self.data = 0;
        if self.board != Board::ProActionRocky {
            self.latched = false;
        }
        self.sync(cart);
    }

    fn wram_enabled(&self) -> bool {
        self.board == Board::ProActionRocky
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.board == Board::B5068 && self.data & 0x80 != 0 {
            return ctx.open_bus;
        }
        self.prg.read(cart, addr).unwrap_or(ctx.open_bus)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        match self.board {
            Board::Fc40 => {
                let mask = if !self.latched {
                    0xFFF
                } else if self.addr & 0x40 != 0 {
                    7
                } else {
                    3
                };
                self.addr = (self.addr & !mask) | (addr & mask);
                self.latched = true;
                self.data = value;
            }
            Board::Et82 => {
                // A6-A7 change only as the board leaves the protected mode.
                self.addr = if self.addr & 0x20 != 0 && addr & 0x20 == 0 {
                    addr & 0xFF
                } else {
                    (self.addr & 0xC0) | (addr & 0x3F)
                };
                self.data = value;
            }
            Board::ProActionRocky => {
                if addr != 0xC000 {
                    return;
                }
                let high = value & 4 != 0;
                if high && !self.latched {
                    self.data = (self.data >> 1) | ((value & 1) << 2);
                }
                self.latched = high;
            }
            Board::B5068 => {
                self.data = match addr {
                    0xFE00..=0xFEFF => self.data | 0x80,
                    0xFF00..=0xFFFF => (self.data & 15) | ((addr as u8 & 3) << 3),
                    _ => (self.data & 0x18) | (value & 15),
                };
            }
            Board::B43236 => self.data = value,
        }
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        let writable = self.board != Board::Et82 || self.addr & 0x20 == 0;
        chr8_write(cart, 0, writable, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.addr);
        w.write_u8(self.data);
        w.write_bool(self.latched);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _: i32,
    ) -> EmuResult<()> {
        self.addr = r.read_u16()?;
        self.data = r.read_u8()?;
        self.latched = r.read_bool()?;
        self.sync(cart);
        Ok(())
    }
}
