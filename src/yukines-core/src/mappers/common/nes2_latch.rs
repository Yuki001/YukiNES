//! Shared latch PRG/CHR window helpers for NES 2.0 discrete latch multicarts
//! (`boards/latch.c` and `boards/asic_latch.c`).

use crate::error::EmuResult;
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// `$6000-$FFFF` PRG windows (optional 8 KiB / 4 KiB low window + four 8 KiB upper windows).
#[derive(Clone, Copy, Debug)]
pub(crate) struct PrgMap {
    pub(crate) low8: Option<u32>,
    pub(crate) low4: Option<u32>,
    pub(crate) win: [u32; 4],
}

impl PrgMap {
    pub(crate) const EMPTY: PrgMap = PrgMap {
        low8: None,
        low4: None,
        win: [0; 4],
    };

    fn slot(addr: u16) -> usize {
        ((addr >> 13) - 4) as usize
    }

    pub(crate) fn set4(&mut self, cart: &CartData, bank: i32) {
        self.low4 = Some(bank.rem_euclid(cart.prg_bank_count(4096) as i32) as u32);
    }

    pub(crate) fn set8(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let page = bank.rem_euclid(cart.prg_bank_count(8192) as i32) as u32;
        if addr < 0x8000 {
            self.low8 = Some(page);
        } else {
            self.win[Self::slot(addr)] = page;
        }
    }

    pub(crate) fn set16(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let bank = bank.rem_euclid(cart.prg_bank_count(16384) as i32) as u32;
        let first = if addr == 0x8000 { 0 } else { 2 };
        self.win[first] = bank * 2;
        self.win[first + 1] = bank * 2 + 1;
    }

    pub(crate) fn set32(&mut self, cart: &CartData, bank: i32) {
        let bank = bank.rem_euclid(cart.prg_bank_count(32768) as i32) as u32;
        for (index, page) in self.win.iter_mut().enumerate() {
            *page = bank * 4 + index as u32;
        }
    }

    /// Reads one byte, or `None` when nothing is mapped at `addr`.
    pub(crate) fn read(&self, cart: &CartData, addr: u16) -> Option<u8> {
        if addr >= 0x8000 {
            let page = self.win[Self::slot(addr)] as usize;
            return cart
                .prg
                .get(page * 8192 + usize::from(addr & 0x1FFF))
                .copied();
        }
        if addr >= 0x7000 {
            if let Some(bank) = self.low4 {
                return cart
                    .prg
                    .get(bank as usize * 4096 + usize::from(addr & 0x0FFF))
                    .copied();
            }
        }
        self.low8.and_then(|page| {
            cart.prg
                .get(page as usize * 8192 + usize::from(addr & 0x1FFF))
                .copied()
        })
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        for value in [self.low8, self.low4] {
            w.write_bool(value.is_some());
            w.write_u32(value.unwrap_or(0));
        }
        for page in self.win {
            w.write_u32(page);
        }
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        let has_low8 = r.read_bool()?;
        let low8 = r.read_u32()?;
        self.low8 = has_low8.then_some(low8);
        let has_low4 = r.read_bool()?;
        let low4 = r.read_u32()?;
        self.low4 = has_low4.then_some(low4);
        for page in &mut self.win {
            *page = r.read_u32()?;
        }
        Ok(())
    }
}

/// 8 KiB CHR bank read on the main cartridge CHR array.
pub(crate) fn chr8_read(cart: &CartData, bank: i32, addr: u16) -> u8 {
    if cart.chr.is_empty() {
        return 0;
    }
    let banks = (cart.chr.len() / 8192).max(1) as i32;
    let index = bank.rem_euclid(banks) as usize * 8192 + usize::from(addr & 0x1FFF);
    cart.chr.get(index).copied().unwrap_or(0)
}

/// 8 KiB CHR bank write on the main cartridge CHR array (gated by `chr_is_ram` and `writable`).
pub(crate) fn chr8_write(cart: &mut CartData, bank: i32, writable: bool, addr: u16, value: u8) {
    if !cart.chr_is_ram || !writable || cart.chr.is_empty() {
        return;
    }
    let banks = (cart.chr.len() / 8192).max(1) as i32;
    let index = bank.rem_euclid(banks) as usize * 8192 + usize::from(addr & 0x1FFF);
    if let Some(cell) = cart.chr.get_mut(index) {
        *cell = value;
    }
}

/// Horizontal when `cond`, otherwise Vertical.
pub(crate) fn horizontal_when(cond: bool) -> Mirroring {
    if cond {
        Mirroring::Horizontal
    } else {
        Mirroring::Vertical
    }
}

/// Vertical when `cond`, otherwise Horizontal.
pub(crate) fn vertical_when(cond: bool) -> Mirroring {
    if cond {
        Mirroring::Vertical
    } else {
        Mirroring::Horizontal
    }
}

/// SingleHigh when `cond`, otherwise SingleLow.
pub(crate) fn single_high_when(cond: bool) -> Mirroring {
    if cond {
        Mirroring::SingleHigh
    } else {
        Mirroring::SingleLow
    }
}
