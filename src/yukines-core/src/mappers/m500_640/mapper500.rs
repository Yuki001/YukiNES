//! Yhc multicarts. Submappers 0–2 share a 4 KiB menu window at $7000.
//! Submapper 3 uses a ROM menu and separate PRG/CHR group registers.

mod asic;
pub(crate) mod selection;
mod vrc;

pub(crate) use asic::YhcAsic;

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{
    chr8_read, chr8_write, single_high_when, vertical_when, PrgMap,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Discrete variants of mapper 500.
pub struct Mapper500 {
    small_games: bool,
    reset_latch: bool,
    data: u8,
    regs: [u8; 7],
    prg: PrgMap,
    chr: Option<i32>,
    chr_ram: Vec<u8>,
}

impl Mapper500 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper500 {
        let small_games = cart.submapper == 3;
        // The compact menu uploads its font from $8000 before the first
        // latch write. Only banks 0 and 7 are populated in the boot group.
        // Older Yhc-000 boards with a full group retain the inner latch.
        let reset_latch = matches!(cart.submapper, 1..=3)
            || (cart.prg.len() > 128 * 1024
                && cart.prg[0x4000..0x1C000].iter().all(|&b| b == 0xFF));
        let mut board = Mapper500 {
            small_games,
            reset_latch,
            data: 0,
            regs: [0; 7],
            prg: PrgMap::EMPTY,
            chr: Some(0),
            chr_ram: if small_games {
                vec![0; 8192]
            } else {
                Vec::new()
            },
        };
        board.reset(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        if self.small_games {
            self.sync_small_games(cart);
            return;
        }
        self.prg.set4(cart, 0);
        let outer = i32::from(self.regs[0]);
        let ctrl = self.regs[1];
        let data = i32::from(self.data);
        cart.mirroring = vertical_when(ctrl & 1 != 0);
        match cart.submapper {
            1 => {
                let bank = if ctrl & 2 != 0 {
                    ((outer & 31) << 4) | (data & 15)
                } else {
                    (outer << 2) + (data & 7)
                };
                self.prg.set32(cart, bank);
                cart.mirroring = single_high_when(if ctrl & 4 != 0 {
                    ctrl & 1 != 0
                } else {
                    data & 16 != 0
                });
            }
            2 => {
                let outer = outer | (i32::from(ctrl & 0x40) << 2);
                let mask = (8 << ((ctrl >> 4) & 3)) - 1;
                if ctrl & 6 != 0 {
                    self.prg.set32(cart, (outer << 2) + (data & (mask >> 1)));
                    if ctrl & 2 != 0 {
                        cart.mirroring = single_high_when(data & 16 != 0);
                    }
                } else {
                    self.prg.set16(cart, 0x8000, (outer << 3) + (data & mask));
                    self.prg.set16(cart, 0xC000, (outer << 3) + mask);
                }
            }
            _ => {
                let shift = match ctrl & 12 {
                    0 => 3,
                    4 => 4,
                    _ => 5,
                };
                let base = (outer << shift) & 0x7FF;
                let mask = (1 << shift) - 1;
                self.prg.set16(cart, 0x8000, base | (data & mask));
                self.prg.set16(cart, 0xC000, base | mask);
            }
        }
    }

    fn sync_small_games(&mut self, cart: &mut CartData) {
        let [pl, cl, ctrl, ph, ch, size, ram] = self.regs;
        let base = i32::from(pl) | (i32::from(ph) << 6);
        let mode = (ctrl >> 4) & 3;
        let data = i32::from(self.data);
        if mode == 0 {
            let pair = i32::from(ctrl & 4 != 0);
            self.prg.set16(cart, 0x8000, base & !pair);
            self.prg.set16(cart, 0xC000, base | pair);
        } else {
            let mask = (1 << size.min(4)) - 1;
            let inner = if mode == 1 { data >> 4 } else { data };
            self.prg.set32(cart, ((base >> 1) & !mask) | (inner & mask));
        }
        self.chr = if mode == 2 || (mode == 0 && ram & 1 != 0) {
            None
        } else {
            let base = i32::from(cl) | (i32::from(ch) << 7);
            let mask = (1 << (ctrl & 3)) - 1;
            let inner = if mode == 3 { data >> 4 } else { data };
            Some((base & !mask) | (inner & mask))
        };
        cart.mirroring = vertical_when(ctrl & 8 == 0);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper500 {
    crate::mappers::private_ram!(chr_ram);

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.data = 0;
        self.chr_ram.fill(0);
        self.reset(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.regs.fill(0);
        if self.small_games {
            self.regs[2] = 0x0C;
        }
        if self.reset_latch {
            self.data = 0;
        }
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.data = value;
        self.sync(cart);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        // `$7000-$7FFF` is a 4 KiB read-only PRG window.
        if !self.small_games && addr >= 0x7000 {
            self.mapped_read(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !self.small_games && addr < 0x7000 && self.regs[1] & 0x80 == 0 {
            self.regs[usize::from(addr & 1)] = value;
            self.sync(cart);
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        if !self.small_games || addr < 0x5000 || self.regs[2] & 0x80 != 0 {
            return;
        }
        let i = usize::from(addr & 7);
        let Some(mask) = [0x3F, 0x7F, 0xBF, 0x1F, 15, 7, 1].get(i) else {
            return;
        };
        self.regs[i] = value & mask;
        if i == 2 {
            self.data = 0;
        }
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        match self.chr {
            Some(bank) => chr8_read(cart, bank, addr),
            None => self.chr_ram[usize::from(addr & 0x1FFF)],
        }
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        match self.chr {
            Some(bank) => chr8_write(cart, bank, true, addr, value),
            None => self.chr_ram[usize::from(addr & 0x1FFF)] = value,
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.data);
        w.write_bytes(&self.regs[..if self.small_games { 7 } else { 2 }]);
        w.write_bytes(&self.chr_ram);
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.data = r.read_u8()?;
        r.read_into(&mut self.regs[..if self.small_games { 7 } else { 2 }])?;
        r.read_into(&mut self.chr_ram)?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
