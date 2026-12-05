//! Mapper 257 — `PEC-586` Subor study card (`257.c`).
//!
//! The mapper is the `PEC-586` board itself: the iNES number and the UNIF
//! `PEC-586` name select byte-for-byte the same hardware (`257.c` is a thin
//! wrapper over `pec-586.c`, and both share `PEC586Hack`). Keeping one
//! implementation guarantees the two entry points cannot drift.

/// Mapper 257 (`PEC-586`).
pub type Mapper257 = crate::mappers::unif::pec586::Pec586;
