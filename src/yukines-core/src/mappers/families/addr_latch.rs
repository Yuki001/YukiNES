//! Address-latch discrete-logic mappers — iNES 58/59/61/63/92/200/201/202/
//! 204/212/214/217/227/229/231 and HC004 LV103 (739).
//!
//! Cartridge mapper family implementation.
//! Address-latch multicart boards implemented via shared latch state
//! composes the shared [`AddrLatchCore`] with an [`AddrLatchKind`] tag.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Which address-latch board this instance emulates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddrLatchKind {
    M54,
    M58,
    M59,
    M61,
    M63,
    M92,
    M200,
    M201,
    M202,
    M204,
    M212,
    M214,
    M217,
    M227,
    M229,
    M231,
    Hc004,
}

impl AddrLatchKind {
    fn latch_init(self) -> u16 {
        match self {
            AddrLatchKind::M92 => 0x80B0,
            AddrLatchKind::M204 => 0xFFFF,
            _ => 0,
        }
    }
}

/// Shared latch/bank state.
#[derive(Clone, Debug)]
pub struct AddrLatchCore {
    pub latche: u16,
    pub dipswitch: u8,
    pub chr_writable: bool,
    pub prg_lo16: i32,
    pub prg_hi16: i32,
    pub chr8: i32,
    pub open_bus: bool,
}

impl AddrLatchCore {
    fn new(kind: AddrLatchKind) -> AddrLatchCore {
        AddrLatchCore {
            latche: kind.latch_init(),
            dipswitch: 0,
            chr_writable: true,
            prg_lo16: 0,
            prg_hi16: 0,
            chr8: 0,
            open_bus: false,
        }
    }

    fn set_prg16(&mut self, addr: u16, bank: i32) {
        if addr < 0xC000 {
            self.prg_lo16 = bank;
        } else {
            self.prg_hi16 = bank;
        }
    }

    fn set_prg32(&mut self, bank: i32) {
        self.prg_lo16 = bank * 2;
        self.prg_hi16 = bank * 2 + 1;
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            self.prg_lo16
        } else {
            self.prg_hi16
        };
        let index = (bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF);
        cart.prg.get(index).copied().unwrap_or(0)
    }
}

/// An address-latch board (mapper 58/59/61/63/92/200/201/202/204/212/214/217/
/// 227/229/231).
pub struct MapperAddrLatch {
    core: AddrLatchCore,
    kind: AddrLatchKind,
    submapper: u8,
    has_wram: bool,
}

impl MapperAddrLatch {
    /// Creates the board for one of the address-latch iNES ids.
    pub fn new(kind: AddrLatchKind, cart: &mut CartData) -> MapperAddrLatch {
        let mut board = MapperAddrLatch {
            core: AddrLatchCore::new(kind),
            kind,
            submapper: if cart.mapper_number == 763 { 1 } else { cart.submapper },
            has_wram: kind == AddrLatchKind::M227 && cart.battery,
        };
        board.sync(cart);
        board
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        self.core.read_prg(cart, addr)
    }

    // These menus run from CPU RAM while testing the selection pads. Ordinary
    // bank writes can also set A2/A3 and must leave opcode fetches alone.
    fn read_menu(&self, cart: &CartData, addr: u16, open_bus: u8) -> u8 {
        let select = self.core.latche & 0xFF0F;
        let pad = self.core.dipswitch;
        if cart.prg.len() <= 64 * 1024 {
            if (select == 0xF004 && pad & 1 != 0) || (select == 0xF008 && pad & 2 != 0) {
                return open_bus;
            }
        } else if select == 0xF008 {
            if addr & 0x0F == 0 {
                // Table reads substitute the five low address lines.
                return self.read_prg(cart, (addr & !0x1F) | u16::from(pad & 0x1F));
            }
            if pad & 1 != 0 {
                return open_bus;
            }
        }
        self.read_prg(cart, addr)
    }

    /// Applies the current latch value.
    fn sync(&mut self, cart: &mut CartData) {
        let latche = self.core.latche;
        let submapper = self.submapper;
        let cart_len = cart.prg.len();
        let core = &mut self.core;
        match self.kind {
            AddrLatchKind::Hc004 => {
                // A8 selects NROM instead of pinning the upper PRG window to
                // page 7. A0 then selects 16 KiB mirroring or a 32 KiB pair.
                let a = i32::from(latche);
                let prg = (a >> 2) & 7;
                if a & 0x100 != 0 {
                    let pair = i32::from(a & 1 == 0);
                    core.set_prg16(0x8000, prg & !pair);
                    core.set_prg16(0xC000, prg | pair);
                    core.chr8 = ((a >> 1) & 12) | ((a >> 5) & 3);
                } else {
                    core.set_prg16(0x8000, prg);
                    core.set_prg16(0xC000, 7);
                    core.chr8 = ((a >> 1) & 8) | ((a >> 5) & 7);
                }
                cart.mirroring = if a & 2 == 0 {
                    Mirroring::Vertical
                } else {
                    Mirroring::Horizontal
                };
            }
            AddrLatchKind::M54 => {
                core.set_prg32(i32::from(latche & 3));
                core.chr8 = i32::from(latche & 7);
            }
            AddrLatchKind::M58 => {
                if (latche & 0x40) != 0 {
                    core.set_prg16(0x8000, i32::from(latche & 7));
                    core.set_prg16(0xC000, i32::from(latche & 7));
                } else {
                    core.set_prg32(i32::from((latche >> 1) & 3));
                }
                core.chr8 = i32::from((latche >> 3) & 7);
                cart.mirroring = if ((latche & 0x80) >> 7) ^ 1 == 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
            }
            AddrLatchKind::M59 => {
                if (latche & 0x80) != 0 {
                    core.set_prg16(0x8000, i32::from((latche & 0x70) >> 4));
                    core.set_prg16(0xC000, i32::from((latche & 0x70) >> 4));
                } else {
                    core.set_prg32(i32::from((latche & 0x60) >> 5));
                }
                core.chr8 = i32::from(latche & 7);
                cart.mirroring = if ((latche & 8) >> 3) ^ 1 == 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
            }
            AddrLatchKind::M61 => {
                if (latche & 0x10) != 0 {
                    let bank = i32::from((latche << 1 & 0x1E) | (latche >> 5 & 0x01));
                    core.set_prg16(0x8000, bank);
                    core.set_prg16(0xC000, bank);
                } else {
                    core.set_prg32(i32::from(latche & 0xF));
                }
                core.chr8 = if submapper == 1 {
                    i32::from((latche >> 7 & !1) | (latche >> 6 & 1))
                } else {
                    i32::from(latche >> 8)
                };
                cart.mirroring = if ((latche >> 7) & 1) ^ 1 == 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
            }
            AddrLatchKind::M63 => {
                let mask = if submapper == 1 { 0x7F } else { 0xFF };
                let prg = i32::from((latche >> 2) & mask);
                if (latche & 2) != 0 {
                    core.set_prg32(prg >> 1);
                } else {
                    core.set_prg16(0x8000, prg);
                    core.set_prg16(0xC000, prg);
                }
                core.open_bus = prg >= cart_len as i32 / 16384;
                core.chr_writable = (latche & if submapper == 1 { 0x200 } else { 0x400 }) == 0;
                core.chr8 = 0;
                cart.mirroring = if (latche & 1) != 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
            }
            AddrLatchKind::M92 => {
                let reg = latche & 0xF0;
                core.set_prg16(0x8000, 0);
                if latche >= 0x9000 {
                    match reg {
                        0xD0 => core.set_prg16(0xC000, i32::from(latche & 15)),
                        0xE0 => core.chr8 = i32::from(latche & 15),
                        _ => {}
                    }
                } else {
                    match reg {
                        0xB0 => core.set_prg16(0xC000, i32::from(latche & 15)),
                        0x70 => core.chr8 = i32::from(latche & 15),
                        _ => {}
                    }
                }
            }
            AddrLatchKind::M200 => {
                core.set_prg16(0x8000, i32::from(latche));
                core.set_prg16(0xC000, i32::from(latche));
                core.chr8 = i32::from(latche);
                let bit = if submapper == 1 { 4u16 } else { 8u16 };
                cart.mirroring = if (latche & bit) != 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
            }
            AddrLatchKind::M201 => {
                core.set_prg32(i32::from(latche));
                core.chr8 = i32::from(latche);
            }
            AddrLatchKind::M202 => {
                let mirror = i32::from(latche & 1);
                let bank = i32::from((latche >> 1) & 0x7);
                let select = mirror & (bank >> 2);
                core.set_prg16(
                    0x8000,
                    if select != 0 { bank & 6 } else { bank },
                );
                core.set_prg16(
                    0xC000,
                    if select != 0 { (bank & 6) | 1 } else { bank },
                );
                cart.mirroring = if mirror ^ 1 == 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
                core.chr8 = bank;
            }
            AddrLatchKind::M204 => {
                let tmp2 = i32::from(latche & 0x6);
                let tmp1 = tmp2 + if tmp2 == 0x6 { 0 } else { i32::from(latche & 1) };
                core.set_prg16(0x8000, tmp1);
                core.set_prg16(
                    0xC000,
                    tmp2 + if tmp2 == 0x6 { 1 } else { i32::from(latche & 1) },
                );
                core.chr8 = tmp1;
                cart.mirroring = if ((latche >> 4) & 1) ^ 1 == 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
            }
            AddrLatchKind::M212 => {
                if (latche & 0x4000) != 0 {
                    core.set_prg32(i32::from((latche >> 1) & 3));
                } else {
                    core.set_prg16(0x8000, i32::from(latche & 7));
                    core.set_prg16(0xC000, i32::from(latche & 7));
                }
                core.chr8 = i32::from(latche & 7);
                cart.mirroring = if ((latche >> 3) & 1) ^ 1 == 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
            }
            AddrLatchKind::M214 => {
                core.set_prg16(0x8000, i32::from((latche >> 2) & 3));
                core.set_prg16(0xC000, i32::from((latche >> 2) & 3));
                core.chr8 = i32::from(latche & 3);
            }
            AddrLatchKind::M217 => {
                core.set_prg32(i32::from((latche >> 2) & 0x03));
                core.chr8 = i32::from(latche & 0x0F);
            }
            AddrLatchKind::M227 => {
                let s = latche & 1;
                let p = i32::from(((latche >> 2) & 0x1F) + ((latche & 0x100) >> 3));
                let l = (latche >> 9) & 1;
                if ((latche >> 7) & 1) != 0 {
                    if s != 0 {
                        core.set_prg32(p >> 1);
                    } else {
                        core.set_prg16(0x8000, p);
                        core.set_prg16(0xC000, p);
                    }
                } else if s != 0 {
                    if l != 0 {
                        core.set_prg16(0x8000, p & 0x3E);
                        core.set_prg16(0xC000, p | 7);
                    } else {
                        core.set_prg16(0x8000, p & 0x3E);
                        core.set_prg16(0xC000, p & 0x38);
                    }
                } else if l != 0 {
                    core.set_prg16(0x8000, p);
                    core.set_prg16(0xC000, p | 7);
                } else {
                    core.set_prg16(0x8000, p);
                    core.set_prg16(
                        0xC000,
                        if submapper == 2 { p & 0x20 } else { p & 0x38 },
                    );
                }
                core.chr_writable = !((latche & 0x80) != 0 && submapper > 0);
                cart.mirroring = if ((latche >> 1) & 1) ^ 1 == 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
                core.chr8 = 0;
            }
            AddrLatchKind::M229 => {
                core.chr8 = i32::from(latche);
                if (latche & 0x1E) == 0 {
                    core.set_prg32(0);
                } else {
                    core.set_prg16(0x8000, i32::from(latche & 0x1F));
                    core.set_prg16(0xC000, i32::from(latche & 0x1F));
                }
                cart.mirroring = if ((latche >> 5) & 1) ^ 1 == 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
            }
            AddrLatchKind::M231 => {
                core.chr8 = 0;
                if (latche & 0x20) != 0 {
                    core.set_prg32(i32::from((latche >> 1) & 0x0F));
                } else {
                    core.set_prg16(0x8000, i32::from(latche & 0x1E));
                    core.set_prg16(0xC000, i32::from(latche & 0x1E));
                }
                cart.mirroring = if ((latche >> 7) & 1) ^ 1 == 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
            }
        }
    }
}

impl Mapper for MapperAddrLatch {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn wram_enabled(&self) -> bool {
        // Matches MapperAddrLatchBase: mapper 227 exposes WRAM on battery
        // cartridges; the other address-latch boards remain WRAM-less.
        self.has_wram
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core = AddrLatchCore::new(self.kind);
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        match self.kind {
            AddrLatchKind::M54 => {}
            AddrLatchKind::M59 | AddrLatchKind::M227 => {
                self.core.dipswitch = self.core.dipswitch.wrapping_add(1) & 0x0F;
                self.core.latche = 0;
                self.sync(cart);
            }
            AddrLatchKind::M200 | AddrLatchKind::M204 => {
                self.core.dipswitch = self.core.dipswitch.wrapping_add(1) & 0x1F;
                self.core.latche = self.kind.latch_init();
                self.sync(cart);
            }
            AddrLatchKind::M61 => {
                self.core.latche = 0;
                self.sync(cart);
            }
            _ => {
                self.core.latche = self.kind.latch_init();
                self.sync(cart);
            }
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match self.kind {
            AddrLatchKind::M59 => {
                if (self.core.latche & 0x100) != 0 {
                    self.core.dipswitch
                } else {
                    self.read_prg(cart, addr)
                }
            }
            AddrLatchKind::M63 if self.core.open_bus => ctx.open_bus,
            AddrLatchKind::M200 | AddrLatchKind::M204 => self.read_menu(cart, addr, ctx.open_bus),
            AddrLatchKind::M227 => {
                let mut addr = addr;
                if (self.core.latche & 0x0400) != 0 && self.submapper == 1 {
                    addr |= u16::from(self.core.dipswitch);
                }
                self.read_prg(cart, addr)
            }
            _ => self.read_prg(cart, addr),
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        // only recognize the latch write if the lock bit has not been set
        // (needed for NT-234 "Road Fighter")
        if self.kind == AddrLatchKind::M59 && (self.core.latche & 0x200) != 0 {
            return;
        }
        self.core.latche = addr;
        self.sync(cart);
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.kind == AddrLatchKind::Hc004 {
            ctx.open_bus
        } else if self.kind == AddrLatchKind::M212 {
            // A4 low pulls D7 high. All other lines float.
            ctx.open_bus | if addr & 0x10 == 0 { 0x80 } else { 0 }
        } else {
            0xFF
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        let index = (self.core.chr8.rem_euclid(banks) * 8192) as usize
            | usize::from(addr & 0x1FFF);
        cart.chr.get(index).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram && self.core.chr_writable {
            let banks = i32::max(1, cart.chr.len() as i32 / 8192);
            let index = (self.core.chr8.rem_euclid(banks) * 8192) as usize
                | usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.core.latche);
        w.write_u8(self.core.dipswitch);
        w.write_bool(self.core.chr_writable);
        if self.kind == AddrLatchKind::M63 {
            w.write_bool(self.core.open_bus);
        } else if self.kind == AddrLatchKind::M92 {
            // Separate commands clock the CPU and PPU latches. The last
            // command alone cannot reconstruct both windows.
            w.write_bytes(b"J092");
            w.write_u8(self.core.prg_hi16 as u8);
            w.write_u8(self.core.chr8 as u8);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.latche = r.read_u16()?;
        self.core.dipswitch = r.read_u8()?;
        self.core.chr_writable = r.read_bool()?;
        if self.kind == AddrLatchKind::M63 {
            self.core.open_bus = r.read_bool()?;
        } else if self.kind == AddrLatchKind::M92 {
            self.core.prg_hi16 = 0;
            self.core.chr8 = 0;
            if r.consume_prefix(b"J092") {
                self.core.prg_hi16 = i32::from(r.read_u8()? & 15);
                self.core.chr8 = i32::from(r.read_u8()? & 15);
            }
        }
        self.sync(cart);
        Ok(())
    }
}
