#![forbid(unsafe_code)]
//! Host-facing facade shared by the Desktop FFI and libretro connectors.

pub mod config;
pub mod input;
pub mod media;
pub mod session;
pub mod tools;

pub use config::{BatteryMode, BiosConfig, BootConfig, LiveConfig, PortDevice};
pub use input::FrameInput;
pub use media::{CartInfo, FdsStatus, MediaKind, NsfInfo};
pub use session::HostSession;
pub use yukines_core::input::ControllerMode;
pub use yukines_core::vt::{palette::Vt03PaletteStyle, Vt369SoundMode};
pub use yukines_core::FrameView;
