//! Expansion-audio chips and mixer channel definitions.
//!
//! `channel` covers the mixer plumbing (P0); the six expansion chips
//! (VRC6, VRC7/OPLL, N163, Sunsoft 5B, MMC5, FDS) land in P4 with their
//! mappers.

pub mod channel;
pub mod epsm;
pub mod fds;
pub mod mmc5;
pub mod n163;
pub mod opll;
pub mod sunsoft5b;
pub mod vrc6;
pub mod vrc7;
pub mod ymf288;

pub use channel::{calibration, AudioChannel};
