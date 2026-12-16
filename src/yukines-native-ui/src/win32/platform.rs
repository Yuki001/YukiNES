use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};
use windows_sys::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};

/// Re-attaches stdout/stderr to the parent console when the process was started
/// from a terminal **without** redirection.
///
/// The desktop binary uses the `windows` subsystem (no console window when
/// launched from Explorer). Probe/CLI modes call this first so their output
/// still lands in the calling cmd/PowerShell window. When stdout is already a
/// pipe/file (e.g. the orchestrator captures output) nothing is changed.
pub fn attach_parent_console_if_needed() {
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetFileType, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_UNKNOWN,
        OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Console::{
        AttachConsole, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };
    unsafe {
        let current = windows_sys::Win32::System::Console::GetStdHandle(STD_OUTPUT_HANDLE);
        let kind = if current.is_null() || current == INVALID_HANDLE_VALUE {
            FILE_TYPE_UNKNOWN
        } else {
            GetFileType(current)
        };
        if kind != FILE_TYPE_UNKNOWN {
            return;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        let name = crate::win32::to_wide_null("CONOUT$");
        let console = CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if !console.is_null() && console != INVALID_HANDLE_VALUE {
            SetStdHandle(STD_OUTPUT_HANDLE, console);
            SetStdHandle(STD_ERROR_HANDLE, console);
        }
    }
}

pub fn replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let mut result: Vec<_> = path.as_os_str().encode_wide().collect();
        if result.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path contains NUL",
            ));
        }
        result.push(0);
        Ok(result)
    }

    let source = wide(source)?;
    let destination = wide(destination)?;
    let result = unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Call both transitions on the emulation thread.
pub fn prevent_sleep(active: bool) {
    let flags = ES_CONTINUOUS
        | if active {
            ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
        } else {
            0
        };
    unsafe { SetThreadExecutionState(flags) };
}

/// Shell folder picker. Keep the initial selection alive through the synchronous callback.
pub fn choose_folder(
    owner: isize,
    title: &str,
    initial: &Path,
) -> Result<Option<std::path::PathBuf>, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
    };
    use windows_sys::Win32::UI::Shell::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

    unsafe extern "system" fn select(hwnd: HWND, message: u32, _: isize, path: isize) -> i32 {
        if message == BFFM_INITIALIZED && path != 0 {
            unsafe { SendMessageW(hwnd, BFFM_SETSELECTIONW, 1, path) };
        }
        0
    }

    let title = super::to_wide_null(title);
    let initial: Vec<u16> = initial.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut name = [0u16; 260];
    let mut path = vec![0u16; 32768];
    unsafe {
        let sta = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0;
        let spec = BROWSEINFOW {
            hwndOwner: super::hwnd_from_isize(owner),
            pidlRoot: std::ptr::null_mut(),
            pszDisplayName: name.as_mut_ptr(),
            lpszTitle: title.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_EDITBOX | if sta { BIF_NEWDIALOGSTYLE } else { 0 },
            lpfn: Some(select),
            lParam: initial.as_ptr() as isize,
            iImage: 0,
        };
        let item = SHBrowseForFolderW(&spec);
        let result = if item.is_null() {
            Ok(None)
        } else {
            let valid = SHGetPathFromIDListEx(item, path.as_mut_ptr(), path.len() as u32, 0);
            CoTaskMemFree(item.cast());
            if valid == 0 {
                Err(io::Error::last_os_error().to_string())
            } else {
                let end = path.iter().position(|&ch| ch == 0).unwrap_or(path.len());
                Ok(Some(std::ffi::OsString::from_wide(&path[..end]).into()))
            }
        };
        if sta {
            CoUninitialize();
        }
        result
    }
}

pub fn choose_file(
    owner: isize,
    title: &str,
    label: &str,
    patterns: &str,
    save: bool,
) -> Result<Option<std::path::PathBuf>, String> {
    choose_file_with_all_label(owner, title, label, patterns, "All files", save)
}

pub fn choose_file_with_all_label(
    owner: isize,
    title: &str,
    label: &str,
    patterns: &str,
    all_files_label: &str,
    save: bool,
) -> Result<Option<std::path::PathBuf>, String> {
    choose_file_in(owner, title, label, patterns, all_files_label, save, None)
}

pub fn choose_file_in(
    owner: isize,
    title: &str,
    label: &str,
    patterns: &str,
    all_files_label: &str,
    save: bool,
    directory: Option<&Path>,
) -> Result<Option<std::path::PathBuf>, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let filter: Vec<_> = format!("{label}\0{patterns}\0{all_files_label}\0*.*\0\0")
        .encode_utf16()
        .collect();
    let title = super::to_wide_null(title);
    let mut path = vec![0u16; 32768];
    let mut spec: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    spec.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    spec.hwndOwner = super::hwnd_from_isize(owner);
    spec.lpstrFilter = filter.as_ptr();
    spec.nFilterIndex = 1;
    spec.lpstrFile = path.as_mut_ptr();
    spec.nMaxFile = path.len() as u32;
    spec.lpstrTitle = title.as_ptr();
    let initial = directory.map(|dir| {
        dir.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<_>>()
    });
    if let Some(dir) = &initial {
        spec.lpstrInitialDir = dir.as_ptr();
    }
    let default_ext = patterns
        .split(';')
        .next()
        .and_then(|pattern| pattern.strip_prefix("*."))
        .filter(|ext| !ext.contains(['*', '?']))
        .map(super::to_wide_null);
    if let Some(ext) = &default_ext {
        spec.lpstrDefExt = ext.as_ptr();
    }
    spec.Flags = OFN_EXPLORER
        | OFN_NOCHANGEDIR
        | OFN_PATHMUSTEXIST
        | if save {
            OFN_OVERWRITEPROMPT
        } else {
            OFN_FILEMUSTEXIST
        };
    unsafe {
        let selected = if save {
            GetSaveFileNameW(&mut spec)
        } else {
            GetOpenFileNameW(&mut spec)
        };
        if selected != 0 {
            let end = path
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(path.len());
            return Ok(Some(std::ffi::OsString::from_wide(&path[..end]).into()));
        }
        let error = CommDlgExtendedError();
        if error == 0 {
            Ok(None)
        } else {
            Err(format!("File chooser failed (0x{error:04x})"))
        }
    }
}

pub fn confirm(owner: isize, title: &str, message: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO,
    };
    let title = super::to_wide_null(title);
    let message = super::to_wide_null(message);
    unsafe {
        MessageBoxW(
            super::hwnd_from_isize(owner),
            message.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) == IDYES
    }
}

pub fn client_to_screen(hwnd: isize, x: i32, y: i32) -> (i32, i32) {
    let mut point = windows_sys::Win32::Foundation::POINT { x, y };
    unsafe {
        windows_sys::Win32::Graphics::Gdi::ClientToScreen(super::hwnd_from_isize(hwnd), &mut point)
    };
    (point.x, point.y)
}

pub fn has_foreground(hwnd: isize) -> bool {
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow()
            == super::hwnd_from_isize(hwnd)
    }
}
pub fn show_notice(owner: isize, title: &str, message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK};
    let title = super::to_wide_null(title);
    let message = super::to_wide_null(message);
    unsafe {
        MessageBoxW(
            super::hwnd_from_isize(owner),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONWARNING,
        )
    };
}

thread_local! {
    static AIM_WINDOW: std::cell::Cell<Option<isize>> = const { std::cell::Cell::new(None) };
}

/// Only replace the game child cursor. Menus, dialogs and other applications
/// retain their own cursors, with no changes to the system ShowCursor count.
pub fn set_game_cursor_hidden(target: Option<isize>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, LoadCursorW, SetCursor, WindowFromPoint, IDC_ARROW,
    };
    let previous = AIM_WINDOW.replace(target);
    if previous == target {
        return;
    }
    let mut pt = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    unsafe {
        if GetCursorPos(&mut pt) != 0 && Some(WindowFromPoint(pt) as isize) == target.or(previous) {
            let arrow = if target.is_none() {
                LoadCursorW(std::ptr::null_mut(), IDC_ARROW)
            } else {
                std::ptr::null_mut()
            };
            SetCursor(arrow);
        }
    }
}

pub(super) fn game_cursor_hidden(hwnd: isize) -> bool {
    if AIM_WINDOW.get() == Some(hwnd) {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::SetCursor(std::ptr::null_mut()) };
        return true;
    }
    false
}

pub fn pointer_client(hwnd: isize) -> Option<((i32, i32), bool)> {
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    unsafe {
        if GetCursorPos(&mut point) == 0
            || ScreenToClient(super::hwnd_from_isize(hwnd), &mut point) == 0
        {
            return None;
        }
        Some((
            (point.x, point.y),
            GetAsyncKeyState(i32::from(VK_LBUTTON)) < 0,
        ))
    }
}

pub fn mouse_buttons() -> (bool, bool) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    unsafe {
        (GetAsyncKeyState(i32::from(VK_LBUTTON)) < 0, GetAsyncKeyState(i32::from(VK_RBUTTON)) < 0)
    }
}
