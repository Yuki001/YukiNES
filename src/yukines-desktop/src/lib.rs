#![forbid(unsafe_code)]

extern crate self as yukines_desktop;

pub use yukines_native_ui as native_ui;

pub mod audio;
pub mod audio_effects;
pub mod emu_thread;
pub mod config;
pub mod i18n;
pub use yukines_native_ui::installation;
pub mod input;
pub mod history;
pub mod movie;
pub mod probe_report;
pub mod video_frame;

pub mod app_session;
#[path = "output/avi_recorder.rs"]
pub mod avi_recorder;
#[path = "output/wav_writer.rs"]
pub mod wav_writer;

pub mod skin;
pub mod ui;

#[path = "video/layout.rs"]
pub mod video_layout;
#[path = "video/nsf_screen.rs"]
pub mod nsf_screen;
#[path = "video/osd.rs"]
pub mod osd;
pub mod rta;
