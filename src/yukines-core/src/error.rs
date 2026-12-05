//! Unified emulator error type.
//!
//! Every fallible runtime path (damaged ROM/patch/save state/cassette/FDS/NSF
//! input) returns [`EmuError`]; runtime paths never `unwrap()` on external data.

use std::fmt;

/// Errors produced by ROM loading, patching, save-state handling and media I/O.
#[derive(Debug)]
pub enum EmuError {
    /// Underlying I/O failure.
    Io(std::io::Error),
    /// Container/header is malformed (iNES, NES 2.0, UNIF, NSF, STBX, AVI, ...).
    InvalidRom(String),
    /// Save state container is malformed.
    CorruptState(String),
    /// Save state version outside the supported v5..=v14 range.
    UnsupportedSaveState(i32),
    /// Mapper ID has no implementation registered.
    UnsupportedMapper(u16),
    /// UNIF board name (or NES 2.0 submapper) is unknown.
    UnsupportedBoard(String),
    /// IPS/UPS/BPS patch is malformed or does not apply.
    InvalidPatch(String),
    /// Required firmware (FDS BIOS, StudyBox BIOS, Game Genie BIOS) is missing.
    MissingBios(String),
    /// Feature exists in the format but is not supported by this core.
    Unsupported(String),
}

impl EmuError {
    /// Convenience constructor for malformed ROM data.
    pub fn invalid_rom(msg: impl Into<String>) -> Self {
        EmuError::InvalidRom(msg.into())
    }

    /// Convenience constructor for malformed save-state data.
    pub fn corrupt_state(msg: impl Into<String>) -> Self {
        EmuError::CorruptState(msg.into())
    }

    /// Convenience constructor for malformed patches.
    pub fn invalid_patch(msg: impl Into<String>) -> Self {
        EmuError::InvalidPatch(msg.into())
    }

    /// Convenience constructor for unsupported boards.
    pub fn unsupported_board(msg: impl Into<String>) -> Self {
        EmuError::UnsupportedBoard(msg.into())
    }
}

impl fmt::Display for EmuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EmuError::Io(e) => write!(f, "I/O error: {e}"),
            EmuError::InvalidRom(m) => write!(f, "invalid ROM: {m}"),
            EmuError::CorruptState(m) => write!(f, "corrupt save state: {m}"),
            EmuError::UnsupportedSaveState(v) => write!(f, "unsupported save state version {v}"),
            EmuError::UnsupportedMapper(id) => write!(f, "unsupported mapper {id}"),
            EmuError::UnsupportedBoard(b) => write!(f, "unsupported board: {b}"),
            EmuError::InvalidPatch(m) => write!(f, "invalid patch: {m}"),
            EmuError::MissingBios(m) => write!(f, "missing BIOS: {m}"),
            EmuError::Unsupported(m) => write!(f, "unsupported: {m}"),
        }
    }
}

impl std::error::Error for EmuError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            EmuError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for EmuError {
    fn from(e: std::io::Error) -> Self {
        EmuError::Io(e)
    }
}

/// Crate-wide result alias.
pub type EmuResult<T> = Result<T, EmuError>;
