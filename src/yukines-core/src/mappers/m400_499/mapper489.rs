//! Mapper 489 — N-80 multicart (`asic_latch.c`, board-provided nametables).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the four nametable layouts
//! (including the asymmetric `setmirrorw(0,0,0,1)` one), the 2 KiB nametable
//! RAM and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Nametable layout (`setmirrorw(0,0,0,1)` and the standard modes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NtLayout {
    /// `$2000/$2400/$2800` share page 0, `$2C00` has its own page.
    Asymmetric,
    Vertical,
    Horizontal,
    SingleHigh,
}

impl NtLayout {
    fn index(self, addr: u16) -> usize {
        let offset = usize::from(addr & 0x0FFF);
        let page = offset >> 10;
        let within = offset & 0x03FF;
        match self {
            NtLayout::Asymmetric => {
                if page == 3 {
                    0x0400 | within
                } else {
                    within
                }
            }
            NtLayout::Vertical => {
                let physical = if page == 1 || page == 3 { 0x0400 } else { 0 };
                physical | within
            }
            NtLayout::Horizontal => {
                let physical = if page >= 2 { 0x0400 } else { 0 };
                physical | within
            }
            NtLayout::SingleHigh => 0x0400 | within,
        }
    }

    fn code(self) -> u8 {
        match self {
            NtLayout::Asymmetric => 0,
            NtLayout::Vertical => 1,
            NtLayout::Horizontal => 2,
            NtLayout::SingleHigh => 3,
        }
    }

    fn from_code(code: u8) -> NtLayout {
        match code {
            1 => NtLayout::Vertical,
            2 => NtLayout::Horizontal,
            3 => NtLayout::SingleHigh,
            _ => NtLayout::Asymmetric,
        }
    }
}

/// Mapper 489.
pub struct Mapper489 {
    /// `latch.data` / `Latch_data` (the address latch is never used).
    data: u8,
    prg: PrgMap,
    /// 8 KiB CHR bank (`setchr8`).
    chr8: i32,
    nt_ram: Vec<u8>,
    nt_layout: NtLayout,
}

impl Mapper489 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper489 {
        let mut board = Mapper489 {
            data: 0,
            prg: PrgMap::EMPTY,
            chr8: 0,
            nt_ram: vec![0u8; 2048],
            nt_layout: NtLayout::Asymmetric,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let d = i32::from(if cart.mapper_number == 740 {
            self.data & 0x1F
        } else {
            self.data
        });
        if self.data & 0x1F == 0x02 {
            self.prg.set32(cart, d >> 1);
        } else {
            self.prg.set16(cart, 0x8000, d);
            self.prg.set16(cart, 0xC000, d);
        }
        self.chr8 = d;
        self.nt_layout = match self.data >> 6 {
            0 => NtLayout::Asymmetric,
            1 => NtLayout::Vertical,
            2 => NtLayout::Horizontal,
            _ => NtLayout::SingleHigh,
        };
        cart.mirroring = match self.nt_layout {
            NtLayout::Asymmetric => Mirroring::SingleLow,
            NtLayout::Vertical => Mirroring::Vertical,
            NtLayout::Horizontal => Mirroring::Horizontal,
            NtLayout::SingleHigh => Mirroring::SingleHigh,
        };
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper489 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.nt_ram.fill(0);
        self.data = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.data = 0;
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

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, self.chr8, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, self.chr8, true, addr, value);
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_ram
            .get(self.nt_layout.index(addr))
            .copied()
            .unwrap_or(0)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        let index = self.nt_layout.index(addr);
        if let Some(slot) = self.nt_ram.get_mut(index) {
            *slot = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.data);
        w.write_i32(self.chr8);
        w.write_sized_bytes(&self.nt_ram);
        w.write_u8(self.nt_layout.code());
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.data = r.read_u8()?;
        self.chr8 = r.read_i32()?;
        self.nt_ram = r.read_sized_bytes()?.to_vec();
        self.nt_layout = NtLayout::from_code(r.read_u8()?);
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
