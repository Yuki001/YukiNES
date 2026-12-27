//! Shared hardware cores, peripheral chip models, and bank/page helpers used
//! across mapper boards.

pub mod asic;
pub(crate) mod ax5202p;
pub(crate) mod chr_latch;
pub mod eeprom;
pub mod fds_regs;
pub mod flash;
pub(crate) mod flash_overlay;
pub mod floppy;
pub mod jy_core;
pub(crate) mod lpc10;
pub mod mmc3;
pub mod nes2_latch;
pub mod nes2_mmc1;
pub mod nes2_mmc3;
pub mod nes2_vrc24;
pub mod page_table;
pub mod pic16c54;
