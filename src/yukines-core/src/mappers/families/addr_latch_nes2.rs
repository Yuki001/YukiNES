//! NES 2.0 address-latch multicarts — iNES mappers 261, 288, 290, 300, 338,
//! 349, 385, 402, 409, 435, 459, 464, 488 and 541.
//!
//! Cartridge mapper family implementation.
//! the write *address* is the register, and every latch write re-derives the
//! PRG/CHR windows and the mirroring (`Sync`).
//!
//! `$6000-$7FFF` is board specific: mapper 402 maps PRG ROM there, the others
//! leave it on the page table's power-on zero page (`CartBROB`/`CartBR`), which
//! reads back 0 rather than open bus.
//!
//! The page-table, CHR-read and mirroring helpers below are declared privately
//! in this module so the board stands on its own; the data-latch family keeps
//! Its own copy of the same hardware primitives.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// CPU RAM byte the reset button clears on some multicarts (`RAM[0x133] = 0`).
const RESET_RAM_POKES: [u16; 1] = [0x0133];

/// Map page selector for `$6000-$FFFF`, one entry per 8 KiB page.
#[derive(Clone, Copy, Debug)]
struct PrgPages {
    /// `$6000-$7FFF` window (only boards that decode ROM there set it).
    low: Option<u32>,
    /// `$8000`, `$A000`, `$C000`, `$E000`.
    win: [u32; 4],
}

impl PrgPages {
    const EMPTY: PrgPages = PrgPages {
        low: None,
        win: [0; 4],
    };

    fn slot(&mut self, addr: u16) -> &mut u32 {
        match addr {
            0x8000 => &mut self.win[0],
            0xA000 => &mut self.win[1],
            0xC000 => &mut self.win[2],
            _ => &mut self.win[3],
        }
    }

    fn set8(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let page = bank.rem_euclid(cart.prg_bank_count(8192) as i32) as u32;
        if addr == 0x6000 {
            self.low = Some(page);
        } else {
            *self.slot(addr) = page;
        }
    }

    fn set16(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let bank = bank.rem_euclid(cart.prg_bank_count(16384) as i32) as u32;
        let first = if addr == 0x8000 { 0 } else { 2 };
        self.win[first] = bank * 2;
        self.win[first + 1] = bank * 2 + 1;
    }

    fn set32(&mut self, cart: &CartData, addr: u16, bank: i32) {
        if addr != 0x8000 {
            return;
        }
        let bank = bank.rem_euclid(cart.prg_bank_count(32768) as i32) as u32;
        for (index, page) in self.win.iter_mut().enumerate() {
            *page = bank * 4 + index as u32;
        }
    }

    fn read(&self, cart: &CartData, addr: u16) -> Option<u8> {
        let page = if addr < 0x8000 {
            self.low?
        } else {
            self.win[((addr >> 13) - 4) as usize]
        };
        let offset = page as usize * 8192 + (addr as usize & 0x1FFF);
        cart.prg.get(offset).copied()
    }

    fn save(&self, w: &mut StateWriter) {
        w.write_bool(self.low.is_some());
        w.write_u32(self.low.unwrap_or(0));
        for page in self.win {
            w.write_u32(page);
        }
    }

    fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        let has_low = r.read_bool()?;
        let low = r.read_u32()?;
        self.low = has_low.then_some(low);
        for page in &mut self.win {
            *page = r.read_u32()?;
        }
        Ok(())
    }
}

/// 8 KiB CHR bank read.
fn chr_read(cart: &CartData, bank: i32, addr: u16) -> u8 {
    if cart.chr.is_empty() {
        return 0;
    }
    let offset = bank as usize * 8192 + (addr as usize & 0x1FFF);
    cart.chr[offset % cart.chr.len()]
}

/// Where `$6000-$7FFF` reads land when the board does not map ROM there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LowWindow {
    /// `CartBROB`/`CartBR` over the untouched page table: the shared zero
    /// buffer, i.e. the bus reads 0 rather than open bus.
    Zero,
    /// The board decodes PRG ROM at `$6000` (zero until a latch maps it).
    Prg,
}

/// Address-latch boards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddrLatch2Kind {
    /// BMC-810544-C-A1.
    M261,
    /// GKCX1.
    M288,
    /// NTD-03.
    M290,
    /// 190-in-1.
    M300,
    /// SA005-A.
    M338,
    /// G-146.
    M349,
    /// NTDEC 2779.
    M385,
    /// 831019C J-2282.
    M402,
    /// retroUSB DPCMcart.
    M409,
    /// F-1002.
    M435,
    /// 8-in-1.
    M459,
    /// NTDEC 9012.
    M464,
    /// HC001.
    M488,
    /// LittleCom 160-in-1.
    M541,
}

impl AddrLatch2Kind {
    fn write_window(self) -> (u16, u16) {
        match self {
            AddrLatch2Kind::M409 => (0xC000, 0xCFFF),
            AddrLatch2Kind::M541 => (0xC000, 0xFFFF),
            _ => (0x8000, 0xFFFF),
        }
    }

    fn low_window(self) -> LowWindow {
        match self {
            AddrLatch2Kind::M402 => LowWindow::Prg,
            _ => LowWindow::Zero,
        }
    }

    fn has_dip(self) -> bool {
        matches!(
            self,
            AddrLatch2Kind::M288 | AddrLatch2Kind::M435 | AddrLatch2Kind::M488
        )
    }

    fn clears_cpu_ram(self) -> bool {
        matches!(self, AddrLatch2Kind::M261 | AddrLatch2Kind::M464)
    }
}

/// An address-latch multicart board.
pub struct MapperAddrLatch2 {
    kind: AddrLatch2Kind,
    submapper: u8,
    latche: u16,
    dip: u8,
    pages: PrgPages,
    chr_bank: i32,
    chr_writable: bool,
}

impl MapperAddrLatch2 {
    /// Creates the board for one of the address-latch iNES ids.
    pub fn new(kind: AddrLatch2Kind, cart: &mut CartData) -> MapperAddrLatch2 {
        let mut board = MapperAddrLatch2 {
            kind,
            submapper: cart.submapper,
            latche: 0,
            dip: cart.dip_switch,
            pages: PrgPages::EMPTY,
            chr_bank: 0,
            chr_writable: true,
        };
        board.sync(cart);
        board
    }

    fn set_chr8(&mut self, cart: &CartData, bank: i32) {
        self.chr_bank = bank.rem_euclid(cart.chr_bank_count(8192) as i32);
    }

    /// Applies the current latch value.
    fn sync(&mut self, cart: &mut CartData) {
        let latche = self.latche;
        match self.kind {
            AddrLatch2Kind::M261 => {
                let bank = (latche >> 7) as i32;
                if latche & 0x40 != 0 {
                    self.pages.set32(cart, 0x8000, bank);
                } else {
                    let bank = (bank << 1) | i32::from((latche >> 5) & 1);
                    self.pages.set16(cart, 0x8000, bank);
                    self.pages.set16(cart, 0xC000, bank);
                }
                self.set_chr8(cart, i32::from(latche & 0x0F));
                cart.mirroring = vertical_when(latche & 0x10 == 0);
            }
            AddrLatch2Kind::M288 => {
                self.set_chr8(cart, i32::from(latche));
                self.pages.set32(cart, 0x8000, i32::from(latche >> 3));
                cart.mirroring = horizontal_when(latche & 0x20 != 0);
            }
            AddrLatch2Kind::M290 => {
                let prg = i32::from((latche >> 10) & 0x1E);
                let chr = i32::from(((latche & 0x0300) >> 5) | (latche & 0x07));
                if latche & 0x80 != 0 {
                    let bank = prg | i32::from((latche >> 6) & 1);
                    self.pages.set16(cart, 0x8000, bank);
                    self.pages.set16(cart, 0xC000, bank);
                } else {
                    self.pages.set32(cart, 0x8000, prg >> 1);
                }
                self.set_chr8(cart, chr);
                cart.mirroring = vertical_when(latche & 0x0400 == 0);
            }
            AddrLatch2Kind::M300 => {
                let bank = i32::from((latche >> 2) & 7);
                self.pages.set16(cart, 0x8000, bank);
                self.pages.set16(cart, 0xC000, bank);
                self.set_chr8(cart, bank);
                cart.mirroring = vertical_when(latche & 1 == 0);
            }
            AddrLatch2Kind::M338 => {
                let bank = i32::from(latche & 0x0F);
                self.pages.set16(cart, 0x8000, bank);
                self.pages.set16(cart, 0xC000, bank);
                self.set_chr8(cart, bank);
                cart.mirroring = vertical_when(latche & 0x08 != 0);
            }
            AddrLatch2Kind::M349 => {
                self.set_chr8(cart, 0);
                if latche & 0x800 != 0 {
                    let low = i32::from((latche & 0x1F) | (latche & ((latche & 0x40) >> 6)));
                    let high = i32::from((latche & 0x18) | 7);
                    self.pages.set16(cart, 0x8000, low);
                    self.pages.set16(cart, 0xC000, high);
                } else if latche & 0x40 != 0 {
                    let bank = i32::from(latche & 0x1F);
                    self.pages.set16(cart, 0x8000, bank);
                    self.pages.set16(cart, 0xC000, bank);
                } else {
                    self.pages.set32(cart, 0x8000, i32::from((latche >> 1) & 0x0F));
                }
                cart.mirroring = vertical_when(latche & 0x80 == 0);
            }
            AddrLatch2Kind::M385 => {
                let bank = i32::from((latche >> 1) & 7);
                self.pages.set16(cart, 0x8000, bank);
                self.pages.set16(cart, 0xC000, bank);
                self.set_chr8(cart, 0);
                cart.mirroring = vertical_when(latche & 1 == 0);
            }
            AddrLatch2Kind::M402 => {
                self.set_chr8(cart, 0);
                if latche & 0x40 != 0 {
                    let bank = i32::from(latche & 0x1F);
                    self.pages.set16(cart, 0x8000, bank);
                    self.pages.set16(cart, 0xC000, bank);
                } else {
                    if latche & 0x800 != 0 {
                        self.pages
                            .set8(cart, 0x6000, i32::from((latche << 1) & 0x3F | 3));
                    }
                    self.pages.set32(cart, 0x8000, i32::from((latche >> 1) & 0x1F));
                }
                cart.mirroring = horizontal_when(latche & 0x80 != 0);
            }
            AddrLatch2Kind::M409 => {
                self.pages.set16(cart, 0x8000, i32::from(latche));
                self.pages.set16(cart, 0xC000, -1);
                self.set_chr8(cart, 0);
            }
            AddrLatch2Kind::M435 => {
                let bank = i32::from(
                    ((latche >> 2) & 0x1F) | ((latche >> 3) & 0x20) | ((latche >> 4) & 0x40),
                );
                if latche & 0x200 != 0 {
                    if latche & 0x001 != 0 {
                        self.pages.set16(cart, 0x8000, bank);
                        self.pages.set16(cart, 0xC000, bank);
                    } else {
                        self.pages.set32(cart, 0x8000, bank >> 1);
                    }
                    self.chr_writable = false;
                } else {
                    self.pages.set16(cart, 0x8000, bank);
                    self.pages.set16(cart, 0xC000, bank | 7);
                    self.chr_writable = true;
                }
                self.set_chr8(cart, 0);
                cart.mirroring = horizontal_when(latche & 0x002 != 0);
            }
            AddrLatch2Kind::M459 => {
                let prg = i32::from(latche >> 5);
                let chr = i32::from(
                    (latche & 0x03) | ((latche >> 2) & 0x04) | ((latche >> 4) & 0x08),
                );
                if latche & 0x04 != 0 {
                    self.pages.set32(cart, 0x8000, prg);
                } else {
                    self.pages.set16(cart, 0x8000, prg << 1);
                    self.pages.set16(cart, 0xC000, (prg << 1) | 7);
                }
                let mask = if latche & 0x08 != 0 { 0x0F } else { 0x08 };
                self.set_chr8(cart, chr & mask);
                cart.mirroring = horizontal_when(latche & 0x100 != 0);
            }
            AddrLatch2Kind::M464 => {
                let prg = i32::from(latche >> 7);
                let chr = i32::from(latche & 0x1F);
                if latche & 0x40 != 0 {
                    self.pages.set32(cart, 0x8000, prg >> 1);
                } else {
                    self.pages.set16(cart, 0x8000, prg);
                    self.pages.set16(cart, 0xC000, prg);
                }
                self.set_chr8(cart, chr);
                cart.mirroring = horizontal_when(latche & 0x20 != 0);
            }
            AddrLatch2Kind::M488 => {
                self.set_chr8(cart, i32::from(latche));
                if latche & 0x04 != 0 {
                    self.pages.set32(cart, 0x8000, i32::from(latche));
                } else {
                    let bank = i32::from((latche << 1) | ((latche >> 4) & 1));
                    self.pages.set16(cart, 0x8000, bank);
                    self.pages.set16(cart, 0xC000, bank);
                }
            }
            AddrLatch2Kind::M541 => {
                if latche & 2 != 0 {
                    let bank = i32::from(latche >> 2);
                    self.pages.set16(cart, 0x8000, bank);
                    self.pages.set16(cart, 0xC000, bank);
                } else {
                    self.pages.set32(cart, 0x8000, i32::from(latche >> 3));
                }
                self.set_chr8(cart, 0);
                cart.mirroring = vertical_when(latche & 1 != 0);
            }
        }
    }

    fn read(&self, cart: &CartData, addr: u16, open_bus: u8) -> u8 {
        let addr = match self.kind {
            AddrLatch2Kind::M288 => {
                if self.latche & 0x120 != 0 && self.latche & 0x10 == 0 {
                    addr | u16::from(self.dip)
                } else {
                    addr
                }
            }
            AddrLatch2Kind::M488 => {
                if self.latche & 0x100 != 0 {
                    (addr & !0x000F) | u16::from(self.dip & 0x0F)
                } else {
                    addr
                }
            }
            _ => addr,
        };
        if self.kind == AddrLatch2Kind::M435 && self.open_bus_blocked() {
            return open_bus;
        }
        self.pages.read(cart, addr).unwrap_or(open_bus)
    }

    /// `Mapper435_interceptPRGRead_*`: the DIP switch pulls PRG reads
    /// onto the open bus while the board is in the mirrored 16 KiB / NROM
    /// window selected by A9/A0.
    fn open_bus_blocked(&self) -> bool {
        if self.dip & 1 == 0 || self.latche & 0x200 != 0 {
            return false;
        }
        if self.submapper == 1 {
            self.latche & 0x001 != 0
        } else {
            self.latche & 0x400 != 0
        }
    }
}

impl Mapper for MapperAddrLatch2 {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn reset_cpu_ram_pokes(&self) -> &'static [u16] {
        if self.kind.clears_cpu_ram() {
            &RESET_RAM_POKES
        } else {
            &[]
        }
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        if !self.kind.has_dip() {
            return false;
        }
        self.dip = value;
        self.sync(cart);
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        // $6000 can hold a page independently of the current address latch.
        self.pages = PrgPages::EMPTY;
        self.latche = 0;
        // `CartData::dip_switch` is the host-configured value; the live board
        // value moves on every reset (see `reset`).
        self.dip = cart.dip_switch;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        match self.kind {
            AddrLatch2Kind::M288 => {
                self.dip = self.dip.wrapping_add(1) & 0x0F;
                self.latche = 0;
            }
            AddrLatch2Kind::M435 | AddrLatch2Kind::M488 => {
                self.dip = self.dip.wrapping_add(1);
                self.latche = 0;
            }
            _ => self.latche = 0,
        }
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read(cart, addr, ctx.open_bus)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read(cart, addr, ctx.open_bus)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _val: u8, _ctx: &CpuBusCtx) {
        let (low, high) = self.kind.write_window();
        if addr < low || addr > high {
            return;
        }
        self.latche = addr;
        self.sync(cart);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        match self.kind.low_window() {
            LowWindow::Prg => self.pages.read(cart, addr).unwrap_or(0),
            LowWindow::Zero => 0,
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_read(cart, self.chr_bank, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram || !self.chr_writable {
            return;
        }
        let offset = self.chr_bank as usize * 8192 + (addr as usize & 0x1FFF);
        if offset < cart.chr.len() {
            cart.chr[offset] = val;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.latche);
        w.write_u8(self.dip);
        w.write_bool(self.chr_writable);
        self.pages.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latche = r.read_u16()?;
        self.dip = r.read_u8()?;
        let _chr_writable = r.read_bool()?;
        self.pages.load(r)?;
        self.sync(cart);
        Ok(())
    }
}

/// `setmirror(1)`/`setmirror(0)` as a `Mirroring`, spelled out at each call
/// Site so the hardware polarity stays readable.
#[inline]
fn vertical_when(vertical: bool) -> Mirroring {
    if vertical {
        Mirroring::Vertical
    } else {
        Mirroring::Horizontal
    }
}

#[inline]
fn horizontal_when(horizontal: bool) -> Mirroring {
    if horizontal {
        Mirroring::Horizontal
    } else {
        Mirroring::Vertical
    }
}
