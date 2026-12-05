//! Media helpers: AVI recording, Study Box cassettes and NSF playback.

pub mod avi;
pub mod nsf;
pub mod studybox;

pub use avi::AviWriter;
pub use studybox::{StudyBoxPage, StudyBoxTape};
