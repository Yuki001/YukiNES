//! The MMC5 and hybrid boards stage a game descriptor at $4800. A write
//! to $4806 commits the entire selection or leaves the running game intact.

use crate::error::{EmuError, EmuResult};
use crate::rom::{header_db, patcher, CartData};
use crate::savestate::{StateReader, StateWriter};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Unrom,
    Cnrom,
    Mmc1,
    Mmc3,
    Txsrom,
    Tqrom,
    Mapper74,
    Vrc1,
    Vrc2,
    Vrc3,
    Vrc4,
    Vrc6,
    Vrc7,
    Nrom,
    Mmc5,
}

use Kind::*;

const HYBRID: [Kind; 14] = [
    Unrom, Cnrom, Mmc1, Mmc3, Txsrom, Tqrom, Mapper74, Vrc1, Vrc2, Vrc3, Vrc4, Vrc6, Vrc7, Nrom,
];

/// Outer pages in 8 KiB PRG and 1 KiB CHR units.
#[derive(Clone, Copy)]
pub(crate) struct Group {
    pub(crate) prg: i32,
    pub(crate) prg_mask: i32,
    pub(crate) chr: i32,
    pub(crate) chr_mask: i32,
    pub(crate) chr_ram: bool,
    pub(crate) wram_kib: usize,
    pub(super) kind: Kind,
    pub(super) profile: u8,
    pub(super) pins: u8,
    pub(super) conflict: bool,
}

impl Group {
    /// MMC1 and MMC3 boards decode the outer switches continuously.
    /// PRG/CHR groups are naturally aligned, including the small PRG modes.
    pub(super) fn fixed(mmc1: bool, r: &[u8; 8]) -> Self {
        let ctrl = r[2];
        let pc = (ctrl >> 4) & 3;
        let small = ctrl & 8 != 0;
        let prg_count = if mmc1 {
            if small && pc < 2 {
                4 << pc
            } else {
                16 << pc.min(2)
            }
        } else if r[7] & 8 != 0 {
            128
        } else if pc == 3 {
            if small {
                4
            } else {
                8
            }
        } else {
            16 << pc
        };
        let kind = if mmc1 {
            Mmc1
        } else {
            [Mmc3, Txsrom, Tqrom, Mapper74][usize::from(r[6] & 3)]
        };
        let chr_bits = match kind {
            Mmc1 | Txsrom => 4,
            Tqrom => 3,
            _ => 5,
        };
        let chr_count = 8 << (ctrl & 7).min(chr_bits);
        let prg = i32::from(r[0]) | (i32::from(r[3]) << 6) | (i32::from(r[7] & 1) << 11);
        let chr = i32::from(r[1]) | (i32::from(r[4]) << 7) | (i32::from(r[7] & 6) << 10);
        Self {
            prg: (prg * 2) & !(prg_count - 1),
            prg_mask: prg_count - 1,
            chr: (chr * 8) & !(chr_count - 1),
            chr_mask: chr_count - 1,
            chr_ram: ctrl & 0x40 != 0 && matches!(kind, Mmc1 | Mmc3),
            ..Self::menu(kind)
        }
    }

    pub(super) fn menu(kind: Kind) -> Self {
        Self {
            prg: 0,
            prg_mask: 15,
            chr: 0,
            chr_mask: 127,
            chr_ram: false,
            wram_kib: 8,
            kind,
            profile: 0,
            pins: 0xFF,
            conflict: false,
        }
    }

    fn valid_pins(self) -> bool {
        let a = self.pins & 15;
        let b = self.pins >> 4;
        match self.kind {
            Vrc2 | Vrc4 | Vrc6 => a < 8 && b < 8 && a != b,
            Vrc7 => a < 8,
            _ => true,
        }
    }

    fn hybrid_menu([code, pins]: [u8; 2]) -> Option<Self> {
        let kind = *HYBRID.get(usize::from(code >> 4))?;
        let profile = code & 15;
        let group = Self {
            profile,
            pins,
            ..Self::menu(kind)
        };
        let supported = match kind {
            Mmc3 | Vrc7 => profile <= 1,
            Vrc6 => profile == 0,
            _ => false,
        };
        (supported && group.valid_pins()).then_some(group)
    }

    fn valid_game(self) -> bool {
        let p = self.prg_mask + 1;
        let c = self.chr_mask + 1;
        let f = self.profile;
        let ram = self.chr_ram;
        if (p < 4 && !matches!(self.kind, Cnrom | Nrom))
            || (self.conflict && !matches!(self.kind, Unrom | Cnrom))
            || (self.wram_kib == 2 && self.kind != Vrc4)
            || !self.valid_pins()
        {
            return false;
        }
        match self.kind {
            Mmc5 => true,
            Unrom => ram && f <= 2 && p == 16 << f,
            Cnrom => f == 0 && (ram || c <= 32),
            Nrom => matches!((f, p), (0, 4) | (1, 2)) && (ram || c == 8),
            Mmc1 => f <= 2 && (ram || c <= 128) && (p < 64 || (p == 64 && f == 2 && ram)),
            Mmc3 => f <= 1 && (ram || c <= 256),
            Txsrom => f == 0 && !ram && c <= 128,
            Tqrom => f == 0 && !ram && c <= 64,
            Mapper74 => f == 0 && !ram && c <= 256,
            Vrc1 => f == 0 && c <= 128,
            Vrc2 => f <= 1 && c <= 128 << f,
            Vrc3 => f == 0 && ram && c == 8,
            Vrc4 => f <= 1 && c <= 256,
            Vrc6 => f == 0 && c <= 256,
            Vrc7 => f <= 2 && c <= 256,
        }
    }

    fn game(cart: &CartData, r: &[u8; 9]) -> Option<Self> {
        let hybrid = cart.submapper == 7;
        let pc = r[4] >> 4;
        let cc = r[4] & 15;
        if pc > 5 + u8::from(hybrid) || cc > 7 {
            return None;
        }
        let prg = i32::from(u16::from_le_bytes([r[0], r[1] & 15])) * 2;
        let chr = i32::from(u16::from_le_bytes([r[2], r[3] & 31])) * 8;
        let prg_count = if pc == 6 { 2 } else { 4 << pc };
        let chr_count = 8 << cc;
        let chr_ram = r[5] & 0x40 != 0;
        // The first 128 KiB of each chip belong to the boot menu.
        if prg < 16
            || prg & (prg_count - 1) != 0
            || (prg + prg_count) as usize > cart.prg_bank_count(8192)
            || ((!chr_ram || !hybrid) && chr & (chr_count - 1) != 0)
            || (!chr_ram && (chr < 128 || (chr + chr_count) as usize > cart.chr_rom_size / 1024))
        {
            return None;
        }
        let wc = usize::from((r[5] >> 3) & 7);
        let (kind, wram_kib) = if hybrid {
            (*HYBRID.get(usize::from(r[7] >> 4))?, *[0, 8, 2].get(wc)?)
        } else {
            (Mmc5, *[0, 8, 16, 32, 64].get(wc)?)
        };
        let mut group = Self {
            prg,
            prg_mask: prg_count - 1,
            chr,
            chr_mask: chr_count - 1,
            chr_ram,
            wram_kib,
            kind,
            profile: r[7] & 15,
            pins: r[8],
            conflict: r[5] & 1 != 0,
        };
        if !group.valid_game() {
            return None;
        }
        if kind == Vrc3 {
            group.vrc3_wiring(cart);
        }
        Some(group)
    }

    fn vrc3_wiring(&mut self, cart: &CartData) {
        // The VRC3 descriptor has no mirror bit. A headerless game can
        // also lose its volatile RAM declaration during packing. Recover
        // the original wiring only for an exact, unpadded PRG-only match.
        self.pins = 1; // Horizontal on the generic hybrid board.
        if self.prg_mask != 15 {
            return;
        }
        let start = self.prg as usize * 8192;
        let payload = &cart.prg[start..start + 128 * 1024];
        let Some(h) = header_db::lookup_header(patcher::crc32(&[payload])) else {
            return;
        };
        let mapper = (h[6] >> 4) | (h[7] & 0xF0);
        if mapper == 73 && h[8] & 15 == 0 && h[4] == 8 && h[5] == 0 && h[9] == 0 {
            self.pins = (h[6] & 1) ^ 1;
            if h[10] & 15 == 7 {
                self.wram_kib = 8;
            }
        }
    }
}

pub(crate) struct Selector {
    regs: [u8; 9],
    // The staged registers can change again while an unlocked game runs.
    latched: [u8; 9],
    menu: [u8; 2],
    error: bool,
    pub(crate) active: Group,
}

impl Selector {
    pub(crate) fn new(hybrid: bool) -> Self {
        let mut selector = Self {
            regs: [0; 9],
            latched: [0; 9],
            menu: [0x30, 0xFF],
            error: false,
            active: Group::menu(if hybrid { Mmc3 } else { Mmc5 }),
        };
        selector.reset();
        selector
    }

    pub(super) fn reset(&mut self) {
        self.regs = [0; 9];
        self.regs[4] = 0x24;
        self.regs[5] = 8;
        if self.active.kind != Mmc5 {
            self.regs[7..].copy_from_slice(&self.menu);
            self.active = Group::hybrid_menu(self.menu).unwrap_or(Group::menu(Mmc3));
        } else {
            self.active = Group::menu(Mmc5);
        }
        self.latched = self.regs;
        self.error = false;
    }

    pub(crate) fn read(&self, addr: u16) -> u8 {
        let i = usize::from(addr - 0x4800);
        if i == 6 {
            let ok = if self.error { 0x80 } else { 1 };
            let locked = (self.latched[5] & 0x80) >> 6;
            let game = self.active.kind != Mmc5 && self.active.prg != 0;
            ok | locked | (u8::from(game) << 2)
        } else {
            self.regs[i]
        }
    }

    /// Returns the RAM clear flags only after a successful chip switch.
    pub(crate) fn write(&mut self, cart: &CartData, addr: u16, value: u8) -> Option<u8> {
        if self.latched[5] & 0x80 != 0 {
            return None;
        }
        let hybrid = cart.submapper == 7;
        let i = usize::from(addr - 0x4800);
        if i != 6 {
            let masks = [
                0xFF,
                15,
                0xFF,
                31,
                0xFF,
                if hybrid { 0xF9 } else { 0xF8 },
                0,
                0xFF,
                0xFF,
            ];
            self.regs[i] = value & masks[i];
            return None;
        }
        if hybrid && value & 0x10 != 0 {
            let menu = [self.regs[7], self.regs[8]];
            let Some(group) = Group::hybrid_menu(menu) else {
                self.error = true;
                return None;
            };
            self.menu = menu;
            self.active = group;
            self.latched.fill(0);
            self.error = false;
            return Some(0);
        }
        if value & 1 == 0 {
            return None;
        }
        let Some(group) = Group::game(cart, &self.regs) else {
            self.error = true;
            return None;
        };
        self.active = group;
        self.latched = self.regs;
        self.error = false;
        Some(value & 6)
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        w.write_bytes(&self.latched);
        w.write_bytes(&self.menu);
        w.write_bool(self.error);
    }

    pub(crate) fn load(&mut self, cart: &CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        r.read_into(&mut self.latched)?;
        r.read_into(&mut self.menu)?;
        self.error = r.read_bool()?;
        let menu = if cart.submapper == 7 {
            Group::hybrid_menu(self.menu)
                .ok_or_else(|| EmuError::corrupt_state("Invalid Yhc menu"))?
        } else {
            Group::menu(Mmc5)
        };
        self.active = if self.latched[0] == 0 && self.latched[1] == 0 {
            menu
        } else {
            Group::game(cart, &self.latched)
                .ok_or_else(|| EmuError::corrupt_state("Invalid Yhc game"))?
        };
        Ok(())
    }
}
