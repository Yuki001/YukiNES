//! Native H.264 compression for AVI. Each frame produces one Annex B access unit.
pub const AVAILABLE: bool = cfg!(target_os = "macos");

#[cfg(target_os = "macos")]
mod videotoolbox;
#[cfg(target_os = "macos")]
pub use videotoolbox::Encoder;

#[cfg(not(target_os = "macos"))]
pub enum Encoder {}

#[cfg(not(target_os = "macos"))]
impl Encoder {
    pub fn new(_: u32, _: u32, _: u32, _: u32) -> Result<Self, String> {
        Err("Native H.264 compression is unavailable on this platform".into())
    }

    pub fn encode(&mut self, _: &[u8]) -> Result<(&[u8], bool), String> {
        match *self {}
    }
}
