//! ROM containers, cartridge data, patches and cheat devices.

pub mod cartridge;
pub mod cheats;
pub mod fds;
pub mod game_genie;
pub mod header_db;
pub mod loader;
pub mod md5;
pub mod patcher;
pub mod plug_through;
pub mod quirks;
pub(crate) mod repair;
pub mod sha256;
mod storage;
pub mod unif;

pub use cartridge::{CartData, Cartridge, ConsoleKind, SAV_MAGIC};
pub use cheats::{Cheat, CheatFile, CheatPatcher, GameGenie, ProActionRocky};
pub use game_genie::GameGenieBios;
pub use quirks::RomQuirk;
