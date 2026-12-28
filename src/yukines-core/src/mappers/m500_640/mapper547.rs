//! NES 2.0 mapper 547 — Konami QTa adapter, based on the VRC5 ASIC
//! (UNIF board name `KONAMI-QTAI`; `CAI Shogakko no Sansu`).
//!
//! Cartridge mapper implementation.
//!
//! The board has 8 KiB of battery-backed external cartridge RAM plus 8 KiB of
//! internal RAM, 8 KiB of CHR RAM, four 8 KiB PRG windows with a chip-select
//! bit, an incrementing CPU-cycle IRQ counter, and the QTa JIS X 0208 font
//! expansion: `$DC00`/`$DD00` return a tile number/bank byte pair computed
//! from the last two nametable (kanji) bytes fetched by the PPU.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// JIS X 0208 rows `$20-$4F` (`$20` is not a valid row) followed by rows
/// `$50-$7F` (`$7F` is not a valid row) -> font tileset page.
const PAGE_TABLE: [u8; 0x24] = [
    0x0, 0x0, 0x2, 0x2, 0x1, 0x1, 0x4, 0x5, 0x6, 0x7, 0x8, 0x9, 0xA, 0xB, 0xC, 0xD, 0xE, 0xF, 0x0,
    0x1, 0x2, 0x3, 0x4, 0x5, 0x6, 0x7, 0x8, 0x9, 0xA, 0xB, 0xC, 0xD, 0xE, 0xF, 0xD, 0xD,
];

/// CHR RAM size (two 4 KiB banks).
const CHR_RAM_SIZE: usize = 8192;

fn mirroring_from(reg: u8) -> Mirroring {
    if (reg & 0x02) != 0 {
        Mirroring::Horizontal
    } else {
        Mirroring::Vertical
    }
}

/// Mapper 547 (KONAMI-QTAI / VRC5).
pub struct Mapper547 {
    reg: [u8; 16],
    irq_after: bool,
    irq_enabled: bool,
    irq_pending: bool,
    irq_latch: u16,
    irq_count: u16,
    chr_ram: [u8; CHR_RAM_SIZE],
    ciram: [u8; 2048],
    qt_ram: [u8; 2048],
    qt_byte: u8,
}

impl Mapper547 {
    /// Creates the board, growing PRG RAM to 8 KiB external + 8 KiB internal.
    pub fn new(cart: &mut CartData) -> Mapper547 {
        if cart.wram.len() < 16384 {
            cart.wram.resize(16384, 0);
        }
        let board = Mapper547 {
            reg: [0; 16],
            irq_after: false,
            irq_enabled: false,
            irq_pending: false,
            irq_latch: 0,
            irq_count: 0,
            chr_ram: [0; CHR_RAM_SIZE],
            ciram: [0; 2048],
            qt_ram: [0; 2048],
            qt_byte: 0,
        };
        cart.mirroring = mirroring_from(board.reg[10]);
        board
    }

    /// 8 KiB PRG bank for a `$D2`-`$D4` register (`CBBBBBBB`: chip select
    /// selects the 512 KiB external PRG ROM instead of the 128 KiB internal one).
    fn prg_bank(value: u8) -> usize {
        if (value & 0x40) != 0 {
            0x10 + usize::from(value & 0x3F)
        } else {
            usize::from(value & 0x0F)
        }
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let bank = if addr < 0xA000 {
            Self::prg_bank(self.reg[2])
        } else if addr < 0xC000 {
            Self::prg_bank(self.reg[3])
        } else if addr < 0xE000 {
            Self::prg_bank(self.reg[4])
        } else {
            0x4F
        };
        let banks = usize::max(1, cart.prg.len() / 8192);
        let offset = ((bank % banks) * 8192) | usize::from(addr & 0x1FFF);
        cart.prg.get(offset).copied().unwrap_or(0)
    }

    /// PRG RAM offset: `reg[0]`/`reg[1]` select one of four 4 KiB halves of the
    /// 8 KiB external (battery) + 8 KiB internal RAM.
    fn wram_offset(&self, addr: u16) -> usize {
        let slot = usize::from(addr >= 0x7000);
        let bank = usize::from(((self.reg[slot] & 0x08) >> 2) | (self.reg[slot] & 0x01));
        (bank << 12) | usize::from(addr & 0x0FFF)
    }

    /// JIS X 0208 lookup for the QTa font expansion (`$DC00`/`$DD00`).
    fn read_font(&self, addr: u16) -> u8 {
        let row = u16::from(self.reg[13].wrapping_sub(0x20));
        let col = u16::from(self.reg[12].wrapping_sub(0x20));
        if row >= 0x60 || col >= 0x60 {
            return 0;
        }
        // "row" and "col" are the first and second 7-bit JIS X 0208 code byte,
        // respectively, each minus the $21 offset.
        let code = (col % 32) + (row % 16) * 32 + (col / 32) * 32 * 16 + (row / 16) * 32 * 16 * 3;
        let page = PAGE_TABLE.get(usize::from(code >> 8)).copied().unwrap_or(0);
        let glyph = (code & 0xFF) | (u16::from(page) << 8);
        let tile = u32::from(glyph) * 4; // four tiles per glyph
        if addr == 0xDC00 {
            // tile number
            (tile & 0xFF) as u8 | (self.reg[11] & 0x03)
        } else {
            // bank byte
            0x40 | ((self.reg[11] & 0x04) << 5) | ((tile >> 8) as u8)
        }
    }

    fn nametable_index(&self, addr: u16) -> usize {
        let bank = if (self.reg[10] & 0x02) != 0 {
            usize::from((addr & 0x0800) != 0)
        } else {
            usize::from((addr & 0x0400) != 0)
        };
        (bank << 10) | usize::from(addr & 0x03FF)
    }

    fn chr_ram_index(&self, addr: u16) -> usize {
        let bank = if addr < 0x1000 {
            usize::from(self.reg[5] & 0x01)
        } else {
            1
        };
        (bank << 12) | usize::from(addr & 0x0FFF)
    }
}

impl Mapper for Mapper547 {
    fn private_chr_ram(&self) -> Option<&[u8]> {
        Some(&self.chr_ram)
    }

    fn private_chr_ram_mut(&mut self) -> Option<&mut [u8]> {
        Some(&mut self.chr_ram)
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self {
            chr_ram: self.chr_ram,
            ..Self::new(cart)
        };
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq_pending
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn clear_irq_line(&mut self) {
        self.irq_pending = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        if addr == 0xDC00 || addr == 0xDD00 {
            return self.read_font(addr);
        }
        self.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            if (0x6000..0x8000).contains(&addr) {
                return cart.wram.get(self.wram_offset(addr)).copied().unwrap_or(0);
            }
            return ctx.open_bus;
        }
        if addr == 0xDC00 || addr == 0xDD00 {
            return self.read_font(addr);
        }
        self.read_prg(cart, addr)
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        cart.wram.get(self.wram_offset(addr)).copied().unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let offset = self.wram_offset(addr);
        if let Some(slot) = cart.wram.get_mut(offset) {
            *slot = value;
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !(0xD000..0xE000).contains(&addr) {
            return;
        }
        let index = usize::from((addr & 0x0F00) >> 8);
        self.reg[index] = value;
        match addr & 0xFF00 {
            0xD600 => {
                self.irq_latch = (self.irq_latch & 0xFF00) | u16::from(value);
            }
            0xD700 => {
                self.irq_latch = (self.irq_latch & 0x00FF) | (u16::from(value) << 8);
            }
            0xD800 => {
                self.irq_enabled = self.irq_after;
                self.irq_pending = false;
            }
            0xD900 => {
                self.irq_after = (value & 0x01) != 0;
                self.irq_enabled = (value & 0x02) != 0;
                if self.irq_enabled {
                    self.irq_count = self.irq_latch;
                }
                self.irq_pending = false;
            }
            0xDA00 => {
                cart.mirroring = mirroring_from(value);
            }
            _ => {}
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if !self.irq_enabled {
            return;
        }
        let (next, overflow) = self.irq_count.overflowing_add(1);
        if overflow {
            self.irq_count = self.irq_latch;
            self.irq_pending = true;
        } else {
            self.irq_count = next;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        if ctx.bg_fetch {
            if (self.qt_byte & 0x40) != 0 {
                if (addr & 0x0008) != 0 {
                    return if (self.qt_byte & 0x80) != 0 {
                        0xFF
                    } else {
                        0x00
                    };
                }
                let mut offset =
                    (usize::from(self.qt_byte & 0x3F) << 12) | usize::from(addr & 0x0FFF);
                if cart.chr.len() == 128 * 1024 {
                    offset =
                        ((offset & 0x07) << 1) | ((offset & 0x10) >> 4) | ((offset & 0x3FFE0) >> 1);
                }
                if cart.chr.is_empty() {
                    return 0;
                }
                return cart.chr.get(offset % cart.chr.len()).copied().unwrap_or(0);
            }
            return self.chr_ram
                [(usize::from(self.qt_byte & 0x01) << 12) | usize::from(addr & 0x0FFF)];
        }
        self.chr_ram[self.chr_ram_index(addr)]
    }

    fn ppu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let index = self.chr_ram_index(addr & 0x1FFF);
        self.chr_ram[index] = value;
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if (addr & 0x03FF) < 0x03C0 {
            let index = self.nametable_index(addr);
            self.qt_byte = self.qt_ram[index];
        }
        let index = self.nametable_index(addr);
        self.ciram[index]
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.ciram[self.nametable_index(addr)]
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        let index = self.nametable_index(addr);
        if (self.reg[10] & 0x01) != 0 {
            self.qt_ram[index] = value;
        } else {
            self.ciram[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        w.write_bool(self.irq_after);
        w.write_bool(self.irq_enabled);
        w.write_bool(self.irq_pending);
        w.write_u16(self.irq_latch);
        w.write_u16(self.irq_count);
        w.write_bytes(&self.chr_ram);
        w.write_bytes(&self.ciram);
        w.write_bytes(&self.qt_ram);
        w.write_u8(self.qt_byte);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.irq_after = r.read_bool()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_pending = r.read_bool()?;
        self.irq_latch = r.read_u16()?;
        self.irq_count = r.read_u16()?;
        r.read_into(&mut self.chr_ram)?;
        r.read_into(&mut self.ciram)?;
        r.read_into(&mut self.qt_ram)?;
        self.qt_byte = r.read_u8()?;
        cart.mirroring = mirroring_from(self.reg[10]);
        Ok(())
    }
}
