//! Video for Windows compression. Only the selected settings cross threads.
use crate::host::WindowId;

pub const AVAILABLE: bool = cfg!(windows);

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::Encoder;

/// Per-recording settings, reused when opening a new AVI volume.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    handler: [u8; 4],
    #[cfg(windows)]
    settings: windows::Settings,
}

impl Config {
    /// Show the system compressor dialog on the UI thread. Cancel returns `None`.
    pub fn choose(owner: WindowId, width: u32, height: u32) -> Result<Option<Self>, String> {
        #[cfg(windows)]
        {
            windows::choose(owner, width, height)
        }
        #[cfg(not(windows))]
        {
            let _ = (owner, width, height);
            Err(UNAVAILABLE.into())
        }
    }

    /// Use the installed encoder's defaults without showing the chooser.
    pub fn from_fourcc(handler: [u8; 4]) -> Self {
        Self {
            handler,
            #[cfg(windows)]
            settings: windows::Settings::default(),
        }
    }

    /// The chooser also offers raw DIB, which can use the normal RGB24 path.
    pub fn is_uncompressed(&self) -> bool {
        self.handler == [0; 4] || self.handler.eq_ignore_ascii_case(b"DIB ")
    }
}

#[cfg(not(windows))]
const UNAVAILABLE: &str = "Video for Windows is unavailable on this platform";

#[cfg(not(windows))]
pub enum Encoder {}

#[cfg(not(windows))]
impl Encoder {
    pub fn new(_: &Config, _: u32, _: u32, _: u32, _: u32) -> Result<Self, String> {
        Err(UNAVAILABLE.into())
    }

    pub fn handler(&self) -> [u8; 4] {
        match *self {}
    }

    pub fn format(&self) -> &[u8] {
        match *self {}
    }

    pub fn max_frame_bytes(&self) -> u32 {
        match *self {}
    }

    pub fn encode(&mut self, _: &[u8]) -> Result<(&[u8], bool), String> {
        match *self {}
    }
}
