//! UNIF-only boards: the nine `NO_INES` board implementations
//! without an assigned iNES mapper number:
//!
//! | board | source | module |
//! |---|---|---|
//! | `LE05` | `le05.c` | [`le05`] |
//! | `PEC-586` | `pec-586.c` | [`pec586`] |
//! | `SSS-NROM-256` | `famicombox.c` | [`sss_nrom256`] |
//! | `T-227-1` | `t-227-1.c` | [`t2271`] |
//! | `Transformer` | `transformer.c` | [`transformer`] |
//! | `81-01-31-C` | `et-4320.c` | [`bmc_810131c`] |
//! | `RESETNROM-XIN1`, `KS106C` | `resetnromxin1.c` | [`reset_nrom`] |
//! | `KG256` | `KG256.c` | [`kg256`] |
//!
//! The registry dispatches on `CartData::unif_board`, so an iNES/NES 2.0 image
//! can never reach these boards.
//!
//! Two board families (`T-227-1`, `81-01-31-C`) carry an outer latch that
//! rewrites the MMC3 window layout on every register write, so they share the
//! [`BankMap`] helper below — an absolute-offset view of
//! `setprg*`/`setchr1` page table.

pub mod bmc_810131c;
pub mod kg256;
pub mod le05;
pub mod pec586;
pub mod reset_nrom;
pub mod sss_nrom256;
pub mod t2271;
pub mod transformer;

use crate::mappers::common::mmc3::{bank_mask, Mmc3Board};
use crate::mappers::Mapper;
use crate::ppu::Mirroring;
use crate::rom::CartData;

use bmc_810131c::Bmc810131c;
use kg256::Kg256;
use le05::Le05;
use pec586::Pec586;
use reset_nrom::ResetNrom;
use sss_nrom256::SssNrom256;
use t2271::T2271;
use transformer::Transformer;

/// The UNIF boards without an iNES mapper equivalent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnifCustomBoard {
    /// `LE05` FDS conversion card.
    Le05,
    /// `PEC-586` Subor study card.
    Pec586,
    /// `SSS-NROM-256` FamicomBox service board.
    SssNrom256,
    /// `T-227-1` MMC3 multicart.
    T2271,
    /// `Transformer` keyboard/tape adapter.
    Transformer,
    /// `81-01-31-C` ET-4320 board.
    Bmc810131c,
    /// `RESETNROM-XIN1` soft-reset multicart.
    ResetNromXin1,
    /// `KS106C` soft-reset multicart.
    Ks106c,
    /// `KG256`.
    Kg256,
}

/// Builds the board implementation for a UNIF-only board.
pub fn create(board: UnifCustomBoard, cart: &mut CartData) -> Box<dyn Mapper> {
    match board {
        UnifCustomBoard::Le05 => Box::new(Le05::new()),
        UnifCustomBoard::Pec586 => Box::new(Pec586::new(cart)),
        UnifCustomBoard::SssNrom256 => Box::new(SssNrom256::new()),
        UnifCustomBoard::T2271 => {
            let mut board = Mmc3Board::new(cart, T2271::new(cart));
            board.core_mut().is_rev_b = true;
            Box::new(board)
        }
        UnifCustomBoard::Transformer => Box::new(Transformer::new()),
        UnifCustomBoard::Bmc810131c => Box::new(Mmc3Board::new(cart, Bmc810131c::new(cart))),
        UnifCustomBoard::ResetNromXin1 => Box::new(ResetNrom::new(false)),
        UnifCustomBoard::Ks106c => Box::new(ResetNrom::new(true)),
        UnifCustomBoard::Kg256 => Box::new(Kg256::new()),
    }
}

/// PRG byte with zero-padding for short ROM reads.
pub(crate) fn prg_byte(cart: &CartData, index: usize) -> u8 {
    cart.prg.get(index).copied().unwrap_or(0)
}

/// CHR byte with zero-padding for short ROM reads.
pub(crate) fn chr_byte(cart: &CartData, index: usize) -> u8 {
    cart.chr.get(index).copied().unwrap_or(0)
}

/// Bank state produced by PRG/CHR mapping helpers, expressed as
/// absolute image offsets so the boards can re-derive it after a state load.
#[derive(Clone, Debug)]
pub(crate) struct BankMap {
    /// Absolute `$8000/$A000/$C000/$E000` image offsets.
    pub(crate) prg: [usize; 4],
    /// Absolute 1 KiB CHR image offsets for the eight pattern slots.
    pub(crate) chr: [usize; 8],
    prg_mask8: i32,
    prg_mask16: i32,
    prg_mask32: i32,
    chr_mask1: i32,
}

impl BankMap {
    pub(crate) fn new(cart: &CartData) -> BankMap {
        BankMap {
            prg: [0; 4],
            chr: [0; 8],
            prg_mask8: bank_mask(i32::max(1, cart.prg.len() as i32 / 8192)),
            prg_mask16: bank_mask(i32::max(1, cart.prg.len() as i32 / 16384)),
            prg_mask32: bank_mask(i32::max(1, cart.prg.len() as i32 / 32768)),
            chr_mask1: bank_mask(i32::max(1, cart.chr.len() as i32 / 1024)),
        }
    }

    pub(crate) fn set_prg8(&mut self, addr: u16, bank: i32) {
        let region = usize::from((addr >> 13) & 3);
        self.prg[region] = ((bank & self.prg_mask8) as usize) * 8192;
    }

    pub(crate) fn set_prg16(&mut self, addr: u16, bank: i32) {
        let region = usize::from((addr >> 13) & 3);
        let base = ((bank & self.prg_mask16) as usize) * 16384;
        self.prg[region] = base;
        self.prg[(region + 1) & 3] = base + 8192;
    }

    pub(crate) fn set_prg32(&mut self, addr: u16, bank: i32) {
        let region = usize::from((addr >> 13) & 3);
        let base = ((bank & self.prg_mask32) as usize) * 32768;
        for offset in 0..4 {
            self.prg[(region + offset) & 3] = base + offset * 8192;
        }
    }

    pub(crate) fn set_chr1(&mut self, addr: i32, bank: i32) {
        let slot = ((addr >> 10) & 7) as usize;
        self.chr[slot] = ((bank & self.chr_mask1) as usize) * 1024;
    }

    pub(crate) fn set_chr1_raw(&mut self, addr: i32, bank: i32, mask: i32) {
        let slot = ((addr >> 10) & 7) as usize;
        self.chr[slot] = ((bank & mask) as usize) * 1024;
    }

    pub(crate) fn prg_byte(&self, cart: &CartData, addr: u16) -> u8 {
        let region = usize::from((addr >> 13) & 3);
        prg_byte(cart, self.prg[region] + usize::from(addr & 0x1FFF))
    }
}

/// `$A000` mirroring write polarity.
pub(crate) fn cart_mirroring_from_a000(value: u8) -> Mirroring {
    if (value & 1) != 0 {
        Mirroring::Horizontal
    } else {
        Mirroring::Vertical
    }
}

/// CIRAM page selection (`0`/`1`) for the four nametable slots.
pub(crate) fn pages_from_mirroring(mirroring: Mirroring) -> [u8; 4] {
    let mut pages = [0u8; 4];
    for (slot, page) in pages.iter_mut().enumerate() {
        *page = (mirroring.ciram_index((slot as u16) << 10) / 1024) as u8;
    }
    pages
}
