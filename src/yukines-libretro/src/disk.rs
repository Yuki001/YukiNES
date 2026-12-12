use std::ffi::{c_char, c_void, CString};

use crate::core::LibretroCore;
use crate::sys::*;
use crate::{retro_guard, with_core};

pub static DISK_INTERFACE: retro_disk_control_ext_callback = retro_disk_control_ext_callback {
    set_eject_state: Some(set_eject_state),
    get_eject_state: Some(get_eject_state),
    get_image_index: Some(get_image_index),
    set_image_index: Some(set_image_index),
    get_num_images: Some(get_num_images),
    replace_image_index: Some(replace_image_index),
    add_image_index: Some(add_image_index),
    set_initial_image: Some(set_initial_image),
    get_image_path: Some(get_image_path),
    get_image_label: Some(get_image_label),
};

pub(crate) fn is_ejected(core: &LibretroCore) -> bool {
    if let Some(drive) = core.session.floppy() {
        !drive.inserted()
    } else if let Some(status) = core.session.fds_status() {
        core.disk_ejected || (status.current_side < 0 && status.pending_side < 0)
    } else {
        core.disk_ejected
    }
}

pub(crate) fn sync_after_load_state(core: &mut LibretroCore) {
    if let Some(drive) = core.session.floppy() {
        core.selected_disk = (!drive.image().is_empty()).then_some(0);
        core.disk_ejected = !drive.inserted();
        return;
    }
    if let Some(status) = core.session.fds_status() {
        let side = status.pending_side.max(status.current_side);
        // With no current or pending side, loading denotes an automatic insertion timer.
        core.disk_ejected = side < 0 && !core.session.is_fds_loading();
        if side >= 0 {
            core.selected_disk = Some(side as u32);
        }
    }
}

pub(crate) fn apply_eject_state(core: &mut LibretroCore, ejected: bool) -> bool {
    if !core.loaded {
        return false;
    }
    if core.session.floppy().is_some() {
        let insert = !ejected && core.selected_disk == Some(0);
        if core.session.insert_floppy(insert).is_err() {
            return false;
        }
        core.disk_ejected = ejected;
        return true;
    }
    let Some(status) = core.session.fds_status() else {
        return false;
    };
    let result = if ejected {
        // Keep the frontend's selected side synced with any automatic side swap
        // that occurred while the drive was closed.
        let active = if status.pending_side >= 0 {
            Some(status.pending_side as u32)
        } else if status.current_side >= 0 {
            Some(status.current_side as u32)
        } else {
            core.selected_disk
        };
        core.selected_disk = active;
        core.session.fds_eject_disk()
    } else if let Some(side) = core.selected_disk {
        core.session.fds_insert_disk(side as i32)
    } else {
        core.session.fds_eject_disk()
    };
    if result.is_err() {
        return false;
    }
    core.disk_ejected = ejected;
    true
}

unsafe extern "C" fn set_eject_state(ejected: bool) -> bool {
    retro_guard!(false, {
        with_core(false, |core| apply_eject_state(core, ejected))
    })
}

unsafe extern "C" fn get_eject_state() -> bool {
    retro_guard!(false, { with_core(false, |core| is_ejected(core)) })
}

unsafe extern "C" fn set_image_index(index: u32) -> bool {
    retro_guard!(false, {
        with_core(false, |core| {
            if let Some(drive) = core.session.floppy() {
                if drive.inserted() {
                    return false;
                }
                core.selected_disk = (index == 0 && !drive.image().is_empty()).then_some(0);
                return true;
            }
            let Some(status) = core.session.fds_status() else {
                return false;
            };
            if !is_ejected(core) {
                return false;
            }
            // If the drive is currently ejected due to an automatic swap timer,
            // cancel the pending auto-insert so the frontend's selection sticks.
            if !core.disk_ejected {
                let _ = core.session.fds_eject_disk();
                core.disk_ejected = true;
            }
            // Per libretro.h, an index >= get_num_images() selects "no disk".
            if index as usize >= status.side_count {
                core.selected_disk = None;
            } else {
                core.selected_disk = Some(index);
            }
            true
        })
    })
}

unsafe extern "C" fn get_image_index() -> u32 {
    retro_guard!(u32::MAX, {
        with_core(u32::MAX, |core| {
            if core.disk_ejected || core.session.floppy().is_some() {
                core.selected_disk.unwrap_or(u32::MAX)
            } else {
                core.session
                    .fds_status()
                    .map(|status| {
                        if status.pending_side >= 0 {
                            status.pending_side as u32
                        } else if status.current_side >= 0 {
                            status.current_side as u32
                        } else {
                            u32::MAX
                        }
                    })
                    .unwrap_or(u32::MAX)
            }
        })
    })
}

unsafe extern "C" fn get_num_images() -> u32 {
    retro_guard!(0, {
        with_core(0, |core| {
            if let Some(drive) = core.session.floppy() {
                return u32::from(!drive.image().is_empty());
            }
            core.session
                .fds_status()
                .map(|status| status.side_count as u32)
                .unwrap_or(0)
        })
    })
}

unsafe extern "C" fn replace_image_index(index: u32, info: *const retro_game_info) -> bool {
    retro_guard!(false, {
        if index != 0 || info.is_null() {
            return false;
        }
        with_core(false, |core| {
            if !core.loaded || core.session.floppy().is_none_or(|d| d.inserted()) {
                return false;
            }
            let info = unsafe { &*info };
            let owned;
            let image = if !info.data.is_null() && info.size > 0 {
                unsafe { std::slice::from_raw_parts(info.data.cast::<u8>(), info.size) }
            } else if !info.path.is_null() {
                let path = unsafe { std::ffi::CStr::from_ptr(info.path) }.to_string_lossy();
                let Ok(bytes) = std::fs::read(path.as_ref()) else {
                    return false;
                };
                owned = bytes;
                &owned
            } else {
                return false;
            };
            if core.session.mount_floppy(image, true).is_err() {
                return false;
            }
            core.floppy_path = if info.path.is_null() {
                None
            } else {
                Some(
                    unsafe { std::ffi::CStr::from_ptr(info.path) }
                        .to_string_lossy()
                        .into_owned(),
                )
            };
            core.selected_disk = Some(0);
            core.session.insert_floppy(false).is_ok()
        })
    })
}

unsafe extern "C" fn add_image_index() -> bool {
    false
}

unsafe extern "C" fn set_initial_image(index: u32, path: *const c_char) -> bool {
    retro_guard!(false, {
        let path_str = if path.is_null() {
            None
        } else {
            let s = unsafe { std::ffi::CStr::from_ptr(path) }
                .to_string_lossy()
                .into_owned();
            if s.is_empty() {
                None
            } else {
                Some(s)
            }
        };
        with_core(false, |core| {
            // Per libretro.h, set_initial_image() is called *before* retro_load_game().
            core.initial_disk = Some((index, path_str));
            true
        })
    })
}

unsafe extern "C" fn get_image_path(index: u32, path: *mut c_char, len: usize) -> bool {
    retro_guard!(false, {
        with_core(false, |core| {
            let rom_path = if core.session.floppy().is_some() && index == 0 {
                core.floppy_path.as_deref()
            } else {
                core.session
                    .fds_status()
                    .filter(|s| (index as usize) < s.side_count)
                    .and_then(|_| core.session.rom_path())
            }
            .unwrap_or("");
            if path.is_null() || rom_path.is_empty() {
                return false;
            }
            let Ok(c_path) = CString::new(rom_path) else {
                return false;
            };
            let bytes = c_path.as_bytes_with_nul();
            if len < bytes.len() {
                return false;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), path, bytes.len());
            }
            true
        })
    })
}

unsafe extern "C" fn get_image_label(index: u32, path: *mut c_char, len: usize) -> bool {
    retro_guard!(false, {
        with_core(false, |core| {
            let floppy = core.session.floppy();
            let count = floppy
                .map(|d| usize::from(!d.image().is_empty()))
                .or_else(|| core.session.fds_status().map(|s| s.side_count))
                .unwrap_or(0);
            if path.is_null() || index as usize >= count {
                return false;
            }
            let label = if floppy.is_some() {
                CString::new("SB-2000 B:").unwrap()
            } else {
                CString::new(format!(
                    "Disk {} Side {}",
                    index / 2 + 1,
                    if index % 2 == 0 { "A" } else { "B" }
                ))
                .unwrap_or_default()
            };
            let bytes = label.as_bytes_with_nul();
            if len < bytes.len() {
                return false;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), path, bytes.len());
            }
            true
        })
    })
}

pub fn register(environment: retro_environment_t) {
    if let Some(environment) = environment {
        unsafe {
            environment(
                RETRO_ENVIRONMENT_SET_DISK_CONTROL_EXT_INTERFACE,
                (&DISK_INTERFACE as *const retro_disk_control_ext_callback)
                    .cast_mut()
                    .cast::<c_void>(),
            );
        }
    }
}
