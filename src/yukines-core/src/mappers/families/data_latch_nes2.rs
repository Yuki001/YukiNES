//! NES 2.0 data-latch multicarts — iNES mappers 271, 299, 336, 381, 415, 429,
//! 462, 477, 481, 517 and 538.
//!
//! Cartridge mapper family implementation.
//! write *data* is the register, and every latch write re-derives the PRG/CHR
//! windows and the mirroring (`Sync`).
//!
//! Details the verified cases pin down:
//!
//! * `336` (300 Ohm resistor) and `477` (resistors on the first 128 KiB chip)
//!   fight with the ROM byte the CPU bus reads back during the write, while
//!   `517` enables the same bus conflict only on NES 2.0 submapper 2.
//! * `415` and `538` map PRG ROM at `$6000`; the others leave the page table's
//!   power-on zero page there (reads return 0).
//! * `538` is an FDS conversion and carries the FDS wavetable/envelope chip on
//!   `$4040-$4092`, so it is the only data-latch board with expansion audio.
//!
//! The page-table, CHR-read and mirroring helpers below are declared privately
//! in this module so the board stands on its own; the address-latch family
//! Keeps its own copy of the same hardware primitives.

use crate::audio::fds::FdsAudio;
use crate::audio::AudioChannel;
use crate::error::EmuResult;
use crate::machine::Machine;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::{CartData, RomQuirk};
use crate::savestate::{StateReader, StateWriter};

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

/// Data-latch boards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataLatch2Kind {
    /// MGC-026.
    M271,
    /// TXC 11160.
    M299,
    /// K-3046.
    M336,
    /// KN-42.
    M381,
    /// 0353.
    M415,
    /// LIKO BBG-235-8-1B.
    M429,
    /// BMC-971107-00G.
    M462,
    /// 15-in-1.
    M477,
    /// 045N.
    M481,
    /// Kkachi-wa Nolae Chingu (UNROM with bus-conflict submapper).
    M517,
    /// 60-1064-16L (FDS conversion).
    M538,
}

impl DataLatch2Kind {
    fn write_window(self) -> (u16, u16) {
        match self {
            DataLatch2Kind::M538 => (0xC000, 0xDFFF),
            _ => (0x8000, 0xFFFF),
        }
    }

    fn low_window(self) -> LowWindow {
        match self {
            DataLatch2Kind::M415 | DataLatch2Kind::M538 => LowWindow::Prg,
            _ => LowWindow::Zero,
        }
    }

    fn has_fds_audio(self) -> bool {
        self == DataLatch2Kind::M538
    }
}

/// Alternate bank order of the early 60-1064-16L dump.
const M538_BANKS: [i32; 16] = [0, 1, 2, 1, 3, 1, 4, 1, 5, 5, 1, 1, 6, 6, 7, 7];

/// A data-latch multicart board.
pub struct MapperDataLatch2 {
    kind: DataLatch2Kind,
    submapper: u8,
    bus_conflict: bool,
    latche: u8,
    dip: u8,
    pages: PrgPages,
    chr_bank: i32,
    /// Mapper 462 outer register (`$A000-$BFFF`).
    outer: u8,
    /// Mapper 381 reset-driven game selector.
    reset_selector: u8,
    /// Mapper 538 FDS wavetable/envelope registers (`$4040-$4092`).
    fds: FdsAudio,
}

impl MapperDataLatch2 {
    /// Creates the board for one of the data-latch iNES ids.
    pub fn new(kind: DataLatch2Kind, cart: &mut CartData) -> MapperDataLatch2 {
        let mut board = MapperDataLatch2 {
            kind,
            submapper: cart.submapper,
            bus_conflict: kind == DataLatch2Kind::M517 && cart.nes2 && cart.submapper == 2,
            latche: 0,
            dip: cart.dip_switch,
            pages: PrgPages::EMPTY,
            chr_bank: 0,
            outer: 0,
            reset_selector: 0,
            fds: FdsAudio::new(),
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
            DataLatch2Kind::M271 => {
                self.set_chr8(cart, i32::from(latche & 0x0F));
                self.pages.set32(cart, 0x8000, i32::from(latche >> 4));
                cart.mirroring = vertical_when(latche & 0x20 != 0);
            }
            DataLatch2Kind::M299 => {
                let bank = i32::from((latche >> 4) & 7);
                self.pages.set32(cart, 0x8000, bank);
                self.set_chr8(cart, (bank << 2) | i32::from(latche & 3));
                cart.mirroring = vertical_when(latche & 0x80 != 0);
            }
            DataLatch2Kind::M336 => {
                self.pages.set16(cart, 0x8000, i32::from(latche));
                self.pages.set16(cart, 0xC000, i32::from(latche | 7));
                self.set_chr8(cart, 0);
                let bit = if self.submapper == 2 { 0x08 } else { 0x20 };
                cart.mirroring = horizontal_when(latche & bit != 0);
            }
            DataLatch2Kind::M381 => {
                let bank = i32::from(
                    ((latche & 0x10) >> 4)
                        | ((latche & 7) << 1)
                        | (self.reset_selector << 4),
                );
                self.pages.set16(cart, 0x8000, bank);
                self.pages
                    .set16(cart, 0xC000, i32::from(15 | (self.reset_selector << 4)));
                self.set_chr8(cart, 0);
            }
            DataLatch2Kind::M415 => {
                self.pages.set8(cart, 0x6000, i32::from(latche & 0x0F));
                self.pages.set32(cart, 0x8000, -1);
                self.set_chr8(cart, 0);
                cart.mirroring = vertical_when(latche & 0x10 == 0);
            }
            DataLatch2Kind::M429 => {
                self.pages.set32(cart, 0x8000, i32::from(latche >> 2));
                let bank = if self.submapper == 2 {
                    i32::from((latche & 3) | if latche & 0x0C == 0x0C { 4 } else { 0 })
                } else {
                    i32::from(latche)
                };
                self.set_chr8(cart, bank);
            }
            DataLatch2Kind::M462 => {
                if self.outer & 0x40 != 0 {
                    let bank = i32::from((latche & 7) | ((self.outer >> 3) & !7u8));
                    self.pages.set32(cart, 0x8000, bank);
                    cart.mirroring = if latche & 0x10 != 0 {
                        Mirroring::SingleHigh
                    } else {
                        Mirroring::SingleLow
                    };
                } else {
                    let outer = i32::from((self.outer >> 2) & !7u8);
                    self.pages.set16(cart, 0x8000, i32::from(latche & 7) | outer);
                    self.pages.set16(cart, 0xC000, 7 | outer);
                    cart.mirroring = if self.outer & 0x10 != 0 {
                        Mirroring::Vertical
                    } else {
                        Mirroring::Horizontal
                    };
                }
                self.set_chr8(cart, 0);
            }
            DataLatch2Kind::M477 => {
                if latche & 0x0E != 0 {
                    self.pages.set16(cart, 0x8000, 0xFF);
                    self.pages.set16(cart, 0xC000, i32::from(latche));
                } else {
                    self.pages.set32(cart, 0x8000, i32::from(latche >> 1));
                }
                self.set_chr8(cart, i32::from(latche));
            }
            DataLatch2Kind::M481 => {
                self.pages.set16(
                    cart,
                    0x8000,
                    i32::from(((latche >> 4) & !7u8) | (latche & 7)),
                );
                self.pages
                    .set16(cart, 0xC000, i32::from((latche >> 4) | 7));
                self.set_chr8(cart, 0);
            }
            DataLatch2Kind::M517 => {
                self.pages.set16(cart, 0x8000, i32::from(latche));
                self.pages.set16(cart, 0xC000, -1);
                self.set_chr8(cart, 0);
            }
            DataLatch2Kind::M538 => {
                if cart.quirk == RomQuirk::SoccerPrgOrder {
                    self.pages.set8(cart, 0x6000, i32::from((latche >> 1) | 8));
                    self.pages.set8(cart, 0x8000, M538_BANKS[(latche & 15) as usize]);
                    self.pages.set8(cart, 0xA000, 14);
                    self.pages.set8(cart, 0xC000, 7);
                } else {
                    let bank = if latche & 9 == 1 { 10 } else { latche & !1 };
                    self.pages.set8(cart, 0x6000, i32::from(latche | 1));
                    self.pages.set8(cart, 0x8000, i32::from(bank));
                    self.pages.set8(cart, 0xA000, 13);
                    self.pages.set8(cart, 0xC000, 14);
                }
                self.pages.set8(cart, 0xE000, 15);
                self.set_chr8(cart, 0);
                cart.mirroring = Mirroring::Vertical;
            }
        }
    }

    /// Reads the byte the latch write sees on the data bus (`CartBR(A)`).
    fn bus_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.pages.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for MapperDataLatch2 {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn has_exp_reads(&self) -> bool {
        self.kind.has_fds_audio()
    }

    fn wram_enabled(&self) -> bool {
        self.kind == DataLatch2Kind::M517
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.latche = 0;
        self.outer = 0;
        self.reset_selector = 0;
        if self.kind.has_fds_audio() {
            // `M538Power` calls `FDSSoundPower` before `LatchPower`.
            self.fds = FdsAudio::new();
        }
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        match self.kind {
            DataLatch2Kind::M336 | DataLatch2Kind::M477 => self.latche = 0,
            DataLatch2Kind::M381 => self.reset_selector ^= 1,
            DataLatch2Kind::M429 => self.latche = 4,
            DataLatch2Kind::M462 => self.outer = 0,
            _ => {}
        }
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.bus_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.bus_read(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if self.kind == DataLatch2Kind::M462 && (0xA000..=0xBFFF).contains(&addr) {
            self.outer = val;
            self.sync(cart);
            return;
        }
        let (low, high) = self.kind.write_window();
        if addr < low || addr > high {
            return;
        }
        let rom = self.bus_read(cart, addr);
        self.latche = match self.kind {
            // 300 Ohm resistor: ROM always wins D3.
            DataLatch2Kind::M336 if self.submapper == 1 => (rom & 0x08) | (val & rom & !0x08),
            // Resistors on the first 128 KiB chip: ROM always wins D0-D3 there.
            DataLatch2Kind::M477 => {
                if self.latche & 0x08 != 0 {
                    (rom & 0x0F) | (val & rom & !0x0F)
                } else {
                    rom & val
                }
            }
            _ if self.bus_conflict => rom & val,
            _ => val,
        };
        self.sync(cart);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        match self.kind.low_window() {
            LowWindow::Prg => self.pages.read(cart, addr).unwrap_or(0),
            LowWindow::Zero => 0,
        }
    }

    /// Mapper 538 carries the FDS sound chip; the other data-latch boards do
    /// not produce expansion audio.
    fn wants_audio_clock(&self) -> bool {
        self.kind.has_fds_audio()
    }

    fn audio_clock(&mut self, _machine: Machine) {
        if self.kind.has_fds_audio() {
            self.fds.clock();
        }
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        if self.kind.has_fds_audio() {
            self.fds.output()
        } else {
            0.0
        }
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        if self.kind.has_fds_audio() {
            AudioChannel::Fds
        } else {
            AudioChannel::Count
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x4040..=0x4097).contains(&addr) {
            self.fds.read(addr, ctx.open_bus)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if (0x4040..=0x408A).contains(&addr) {
            self.fds.write(addr, val);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr_read(cart, self.chr_bank, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let offset = self.chr_bank as usize * 8192 + (addr as usize & 0x1FFF);
        if offset < cart.chr.len() {
            cart.chr[offset] = val;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.latche);
        w.write_u8(self.dip);
        w.write_u8(self.outer);
        w.write_u8(self.reset_selector);
        self.pages.save(w);
        if self.kind.has_fds_audio() {
            self.fds.save_state(w);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latche = r.read_u8()?;
        self.dip = r.read_u8()?;
        self.outer = r.read_u8()?;
        self.reset_selector = r.read_u8()?;
        self.pages.load(r)?;
        if self.kind.has_fds_audio() {
            self.fds.load_state(r)?;
        }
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
