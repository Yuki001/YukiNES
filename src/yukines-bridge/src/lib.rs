#![forbid(unsafe_code)]
//! Host-facing facade shared by the Desktop FFI and libretro connectors.

pub mod audio_profile;
pub mod config;
pub mod input;
pub mod media;
pub mod movie;
pub mod trace;
pub mod session;
pub mod tools;

pub use config::{BatteryMode, BiosConfig, BootConfig, LiveConfig, PortDevice};
pub use input::{FrameInput, PointerInput};
pub use media::{CartInfo, FdsStatus, MediaKind, NsfInfo};
pub use yukines_core::media::nsf::{NsfMetadata, NsfPlayback, NsfTrack};
pub use session::HostSession;
pub use yukines_core::input::{ControllerMode, ExpansionDevice, Key, KeyboardState, MouseKind, TapeFormat, TapeStatus};
pub use yukines_core::mappers::common::floppy::DriveUnit;
pub use yukines_core::rewind::RewindBuffer;
pub use yukines_core::rom::ConsoleKind;
pub use yukines_core::vt::{palette::Vt03PaletteStyle, Vt369SoundMode};
pub use yukines_core::{
    CompositeVideoMode, FrameView, Machine, VideoColorSettings, COMPOSITE_HEIGHT, COMPOSITE_WIDTH,
    FULL_PALETTE_LEN, FULL_PAL_FILE_LEN,
};
