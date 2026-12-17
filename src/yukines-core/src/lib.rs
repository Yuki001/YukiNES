#![forbid(unsafe_code)]
//! `yukines-core` — NES/Famicom emulator core.
//!
//! High-accuracy pure-Rust NES / Famicom / VT01-VT369 emulation core.
//! It provides cycle-level CPU/APU and dot-level PPU accuracy, and satisfies
//! the borrow checker through strict tree ownership: components never hold
//! references to their parents or siblings, and all cross-component access
//! happens through disjoint field borrowing or small `Copy` context values
//! (`CpuBusCtx`, `PpuBusCtx`).
//!
//! Architectural invariants:
//! * no shared-ownership or interior-mutability wrappers, no global mutable
//!   statics;
//! * no unsafe code anywhere (enforced by the attribute above);
//! * no process-global mutable state — the palette lives inside `Ppu`.

pub mod apu;
pub mod audio;
pub mod bus;
pub mod cpu;
pub mod emulator;
pub mod error;
pub mod input;
pub mod machine;
pub mod machine_core;
pub mod mappers;
pub mod media;
pub mod ppu;
pub mod rewind;
pub mod rom;
pub mod savestate;
mod vs_dual;
pub mod vt;

pub use bus::Bus;
pub use emulator::{Emulator, EmulatorConfig, FrameView};
pub use error::EmuError;
pub use machine::Machine;
pub use machine_core::MachineCore;
pub use rom::Cartridge;
pub use savestate::{StateReader, StateWriter};

pub use ppu::{
    CompositeVideoMode, VideoColorSettings, COMPOSITE_HEIGHT, COMPOSITE_WIDTH, FULL_PALETTE_LEN,
    FULL_PAL_FILE_LEN,
};
pub use vt::Vt369SoundMode;
