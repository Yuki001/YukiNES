//! Small system services shared by the frontend, tools and native hosts.
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

pub use crate::backend::frame_deadline::{
    FrameDeadlineWaiter, VideoSignal, VideoWaiter, WaitBackend,
};
pub use crate::backend::platform::{open_folder, prevent_sleep};
pub use crate::backend::{measure_text_width, set_clipboard_text};

/// Only GUI-subsystem binaries need to reconnect to the parent terminal.
pub fn prepare_console() {
    #[cfg(windows)]
    crate::backend::platform::attach_parent_console_if_needed();
}

pub fn background_command(program: &str) -> Command {
    let command = Command::new(program);
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        let mut hidden = command;
        hidden.creation_flags(CREATE_NO_WINDOW);
        hidden
    };
    command
}

pub fn set_control_labels(ok: &str, cancel: &str, key: &str, pad: &str, default: &str, none: &str) {
    // The system supplies the localized caption of standard message box buttons on Win32.
    #[cfg(target_os = "macos")]
    crate::backend::platform::set_alert_labels(ok, cancel);
    #[cfg(windows)]
    let _ = (ok, cancel);
    crate::backend::controls::set_key_capture_labels(key, pad, default, none);
}

/// Existing dictionaries use the unsuffixed entries for portable Windows executables.
pub fn toolkit_label(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("{key}_macos")
    } else {
        key.to_owned()
    }
}

pub fn fullscreen_and_preferences_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌃⌘F / ⌘,"
    } else {
        "Alt+Enter / F12"
    }
}

/// Match saved keys without changing their on-disk spelling across upgrades.
pub fn path_key(path: &Path) -> String {
    if cfg!(windows) {
        path.to_string_lossy().replace('\\', "/").to_lowercase()
    } else {
        path.to_string_lossy().into_owned()
    }
}

pub fn component_eq(a: &Component<'_>, b: &Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    } else {
        a == b
    }
}

/// Publish the fully flushed file in one same-directory replacement.
pub fn atomic_write(path: &Path, data: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut temp_name = path.file_name().unwrap_or_default().to_os_string();
    temp_name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let temp = path.with_file_name(temp_name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        #[cfg(windows)]
        return crate::backend::platform::replace_file(&temp, path);
        #[cfg(not(windows))]
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
