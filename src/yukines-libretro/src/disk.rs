use std::ffi::{c_char, c_void, CString};
use yukines_core::mappers::common::floppy::{DriveUnit, MAX_IMAGE};
use yukines_core::rom::RomQuirk;

use crate::core::LibretroCore;
use crate::sys::*;
use crate::{retro_guard, with_core};

// Disk Control maintains a list while the emulated machine has one physical
// drive. The active image lives in the save state. Ejection keeps edits in
// the frontend's list for subsequent swaps without writing to host files.
#[derive(Default)]
pub(crate) struct FloppySlot {
    path: Option<String>,
    pub(crate) image: Vec<u8>,
    restored: bool,
}

impl FloppySlot {
    /// The frontend owns the content buffer for the duration of the callback.
    pub(crate) unsafe fn read(info: &retro_game_info, path: Option<String>) -> Option<Self> {
        let image = if !info.data.is_null() && info.size > 0 {
            if info.size > MAX_IMAGE {
                return None;
            }
            unsafe { std::slice::from_raw_parts(info.data.cast::<u8>(), info.size) }.to_vec()
        } else {
            use std::io::Read;
            let file = std::fs::File::open(path.as_deref()?).ok()?;
            let mut bytes = Vec::new();
            file.take(MAX_IMAGE as u64 + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            if bytes.len() > MAX_IMAGE {
                return None;
            }
            bytes
        };
        Some(Self {
            path,
            image,
            restored: false,
        })
    }
}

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

pub(crate) fn write_protected(core: &LibretroCore) -> bool {
    core.options.floppy_protect.unwrap_or_else(|| {
        core.session
            .floppy()
            .is_some_and(|d| d.unit() == DriveUnit::B)
    })
}

pub(crate) fn is_ejected(core: &LibretroCore) -> bool {
    if let Some(status) = core.session.fds_status() {
        core.disk_ejected || (status.current_side < 0 && status.pending_side < 0)
    } else {
        core.disk_ejected
    }
}

pub(crate) fn cache_floppy(core: &mut LibretroCore) {
    if let Some(drive) = core.session.floppy().filter(|d| d.dirty()) {
        if let Some(slot) = core
            .selected_disk
            .and_then(|i| core.floppies.get_mut(i as usize))
        {
            drive.image().clone_into(&mut slot.image);
        }
    }
}

pub(crate) fn sync_after_load_state(core: &mut LibretroCore) {
    if let Some(drive) = core.session.floppy() {
        core.disk_ejected = !drive.inserted();
        let image = drive.image();
        core.selected_disk = if image.is_empty() {
            None
        } else if let Some(index) = core.selected_disk.filter(|&i| {
            core.floppies
                .get(i as usize)
                .is_some_and(|s| s.image == image)
        }) {
            Some(index)
        } else if let Some(index) = core.floppies.iter().position(|s| s.image == image) {
            Some(index as u32)
        } else {
            // An older revision or another frontend's disk must not replace a
            // user's playlist entry. Reuse one temporary slot during rewind.
            let index = core
                .floppies
                .iter()
                .position(|s| s.restored)
                .unwrap_or_else(|| {
                    core.floppies.push(FloppySlot {
                        restored: true,
                        ..FloppySlot::default()
                    });
                    core.floppies.len() - 1
                });
            image.clone_into(&mut core.floppies[index].image);
            Some(index as u32)
        };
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
        if ejected == core.disk_ejected {
            return true;
        }
        if ejected {
            cache_floppy(core);
        }
        if core.selected_disk.is_some() && core.session.insert_floppy(!ejected).is_err() {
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
            if core.session.floppy().is_some() {
                if !core.disk_ejected {
                    return false;
                }
                let selected = core
                    .floppies
                    .get(index as usize)
                    .filter(|s| !s.image.is_empty());
                if let Some(slot) = selected {
                    if core.selected_disk != Some(index)
                        && (core
                            .session
                            .mount_floppy(&slot.image, write_protected(core))
                            .is_err()
                            || core.session.insert_floppy(false).is_err())
                    {
                        return false;
                    }
                    core.selected_disk = Some(index);
                } else {
                    if core.session.unmount_floppy().is_err() {
                        return false;
                    }
                    core.selected_disk = None;
                }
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
            if core.session.floppy().is_some() {
                return core.floppies.len() as u32;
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
        with_core(false, |core| {
            if !core.loaded || !core.disk_ejected || core.session.floppy().is_none() {
                return false;
            }
            let i = index as usize;
            if info.is_null() {
                if i >= core.floppies.len() {
                    return false;
                }
                if core.selected_disk == Some(index) {
                    if core.session.unmount_floppy().is_err() {
                        return false;
                    }
                    core.selected_disk = None;
                } else if let Some(selected) = &mut core.selected_disk {
                    if *selected > index {
                        *selected -= 1;
                    }
                }
                core.floppies.remove(i);
                return true;
            }
            if i >= core.floppies.len() && !(i == 0 && core.floppies.is_empty()) {
                return false;
            }
            let info = unsafe { &*info };
            let path = if info.path.is_null() {
                None
            } else {
                Some(
                    unsafe { std::ffi::CStr::from_ptr(info.path) }
                        .to_string_lossy()
                        .into_owned(),
                )
            };
            let Some(slot) = (unsafe { FloppySlot::read(info, path) }) else {
                return false;
            };
            if core
                .session
                .mount_floppy(&slot.image, write_protected(core))
                .is_err()
            {
                return false;
            }
            if core.floppies.is_empty() {
                core.floppies.push(slot);
            } else {
                core.floppies[i] = slot;
            }
            core.selected_disk = Some(index);
            core.session.insert_floppy(false).is_ok()
        })
    })
}

unsafe extern "C" fn add_image_index() -> bool {
    retro_guard!(false, {
        with_core(false, |core| {
            if !core.loaded || !core.disk_ejected || core.session.floppy().is_none() {
                return false;
            }
            core.floppies.push(FloppySlot::default());
            true
        })
    })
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
            let rom_path = if core.session.floppy().is_some() {
                core.floppies
                    .get(index as usize)
                    .and_then(|slot| slot.path.as_deref())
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
                .map(|_| core.floppies.len())
                .or_else(|| core.session.fds_status().map(|s| s.side_count))
                .unwrap_or(0);
            if path.is_null() || index as usize >= count {
                return false;
            }
            let label = if let Some(drive) = floppy {
                let name = match drive.unit() {
                    DriveUnit::A if core.session.rom_quirk() == Some(RomQuirk::Batong) => {
                        "Batong BT-686 A:"
                    }
                    DriveUnit::A if core.session.cart_info().is_some_and(|c| c.mapper_number == 761) => {
                        "Bung MFC A:"
                    }
                    DriveUnit::A => "Yuxing A:",
                    DriveUnit::B => "SB-2000 B:",
                };
                let slot = &core.floppies[index as usize];
                let mut label = format!("{name} [{}]", index + 1);
                if let Some(file) = slot
                    .path
                    .as_deref()
                    .and_then(|p| std::path::Path::new(p).file_name())
                {
                    label.push(' ');
                    label.push_str(&file.to_string_lossy());
                } else if slot.restored {
                    label.push_str(" (state)");
                }
                CString::new(label).unwrap_or_default()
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

pub fn register(environment: retro_environment_t, enabled: bool) {
    if let Some(environment) = environment {
        unsafe {
            environment(
                RETRO_ENVIRONMENT_SET_DISK_CONTROL_EXT_INTERFACE,
                if enabled {
                    std::ptr::addr_of!(DISK_INTERFACE).cast_mut().cast::<c_void>()
                } else {
                    std::ptr::null_mut()
                },
            );
        }
    }
}
