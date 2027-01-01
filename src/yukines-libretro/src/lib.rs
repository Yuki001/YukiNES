#![deny(unsafe_op_in_unsafe_fn)]
#![allow(clippy::missing_safety_doc)]
// libretro's C entry points receive frontend-owned pointers. They are
// null-checked and every body runs inside `retro_guard!`, so a broken frontend
// gets a false/zero return instead of an unwind; non-null invalid pointers stay
// the caller contract defined by libretro.h.
#![allow(clippy::not_unsafe_ptr_arg_deref)]
//! Standalone libretro connector. The global mutex reflects libretro's
//! single-instance API without using `static mut`.

mod core;
mod disk;
mod input;
mod memory;
mod options;
mod options_data;
mod state;
pub mod sys;

use std::cell::Cell;
use std::ffi::{c_char, c_void, CStr};
use std::sync::{Mutex, MutexGuard};

use yukines_bridge::config::BatteryMode;
use yukines_bridge::HostSession;
use yukines_core::rom::{Cheat, GameGenie, ProActionRocky};

use crate::core::{format_nsf_osd, LibretroCore};
use crate::sys::*;

static CORE: Mutex<Option<LibretroCore>> = Mutex::new(None);

thread_local! {
    static CORE_HELD_DEPTH: Cell<usize> = const { Cell::new(0) };
}

struct CoreHeldGuard;

impl CoreHeldGuard {
    fn enter() -> Self {
        CORE_HELD_DEPTH.with(|depth| depth.set(depth.get() + 1));
        Self
    }
}

impl Drop for CoreHeldGuard {
    fn drop(&mut self) {
        CORE_HELD_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

fn core_is_held_on_current_thread() -> bool {
    CORE_HELD_DEPTH.with(|depth| depth.get() > 0)
}

#[macro_export]
macro_rules! retro_guard {
    ($default:expr, $body:block) => {{
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| $body)) {
            Ok(value) => value,
            Err(_) => $default,
        }
    }};
}

pub(crate) fn lock_core() -> MutexGuard<'static, Option<LibretroCore>> {
    CORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn with_core<T>(default: T, operation: impl FnOnce(&mut LibretroCore) -> T) -> T {
    let (result, pending_events) = {
        let mut guard = lock_core();
        let _held = CoreHeldGuard::enter();
        if guard.is_none() {
            *guard = Some(LibretroCore::default());
        }
        match guard.as_mut() {
            Some(core) => {
                let value = operation(core);
                let pending = core.take_pending_events();
                (value, pending)
            }
            None => (default, None),
        }
    };
    if !core_is_held_on_current_thread() {
        if let Some(events) = pending_events {
            events.dispatch();
        }
        options::drain_pending_display();
    }
    result
}

#[no_mangle]
pub extern "C" fn retro_api_version() -> u32 {
    retro_guard!(0, { RETRO_API_VERSION })
}

#[no_mangle]
pub extern "C" fn retro_get_system_info(info: *mut retro_system_info) {
    retro_guard!((), {
        if info.is_null() {
            return;
        }
        unsafe {
            *info = retro_system_info {
                library_name: c"YukiNES".as_ptr(),
                library_version: concat!(env!("CARGO_PKG_VERSION"), "\0")
                    .as_ptr()
                    .cast::<c_char>(),
                valid_extensions: c"nes|fds|qd|unf|unif|nsf|nsfe|studybox|bin|img|ima|dsk".as_ptr(),
                need_fullpath: false,
                block_extract: false,
            };
        }
    });
}

#[no_mangle]
pub extern "C" fn retro_set_environment(callback: retro_environment_t) {
    retro_guard!((), {
        let mut log_cb = retro_log_callback::default();
        let mut msg_ver: u32 = 0;
        if let Some(environment) = callback {
            unsafe {
                if !environment(
                    RETRO_ENVIRONMENT_GET_LOG_INTERFACE,
                    (&mut log_cb as *mut retro_log_callback).cast::<c_void>(),
                ) {
                    log_cb.log = None;
                }
                if !environment(
                    RETRO_ENVIRONMENT_GET_MESSAGE_INTERFACE_VERSION,
                    (&mut msg_ver as *mut u32).cast::<c_void>(),
                ) {
                    msg_ver = 0;
                }
            }
        }
        with_core((), |core| {
            core.callbacks.environment = callback;
            core.callbacks.log = log_cb.log;
            core.callbacks.message_interface_version = msg_ver;
        });
        options::set_display_environment(callback);
        if let Some(environment) = callback {
            let mut no_game = false;
            unsafe {
                environment(
                    RETRO_ENVIRONMENT_SET_SUPPORT_NO_GAME,
                    (&mut no_game as *mut bool).cast::<c_void>(),
                );
            }
            let mut achievements = true;
            unsafe {
                environment(
                    RETRO_ENVIRONMENT_SET_SUPPORT_ACHIEVEMENTS,
                    (&mut achievements as *mut bool).cast::<c_void>(),
                );
            }
        }
        register_controllers(callback);
        options::register(callback);
        register_option_display_callback(callback);
        // Publish an initial no-content visibility snapshot honoring saved stereo state.
        options::sync_option_display(true, true, false);
        disk::register(callback, true);
    });
}

unsafe extern "C" fn update_core_options_display() -> bool {
    retro_guard!(false, {
        if core_is_held_on_current_thread() {
            options::defer_display_refresh();
            return false;
        }
        options::sync_option_display(false, true, true)
    })
}

fn register_option_display_callback(environment: retro_environment_t) {
    if let Some(environment) = environment {
        let mut cb = retro_core_options_update_display_callback {
            callback: Some(update_core_options_display),
        };
        unsafe {
            environment(
                RETRO_ENVIRONMENT_SET_CORE_OPTIONS_UPDATE_DISPLAY_CALLBACK,
                (&mut cb as *mut retro_core_options_update_display_callback).cast::<c_void>(),
            );
        }
    }
}

#[repr(transparent)]
struct SyncControllerDescriptions<const N: usize>([retro_controller_description; N]);
unsafe impl<const N: usize> Sync for SyncControllerDescriptions<N> {}

#[repr(transparent)]
struct SyncControllerInfo<const N: usize>([retro_controller_info; N]);
unsafe impl<const N: usize> Sync for SyncControllerInfo<N> {}

static PORTS_12: SyncControllerDescriptions<5> = SyncControllerDescriptions([
    retro_controller_description {
        desc: c"Auto".as_ptr(),
        id: RETRO_DEVICE_NONE,
    },
    retro_controller_description {
        desc: c"NES Joypad".as_ptr(),
        id: RETRO_DEVICE_JOYPAD,
    },
    retro_controller_description {
        desc: c"SNES Joypad".as_ptr(),
        id: RETRO_DEVICE_SNES_JOYPAD,
    },
    retro_controller_description {
        desc: c"Zapper (Lightgun)".as_ptr(),
        id: RETRO_DEVICE_LIGHTGUN,
    },
    retro_controller_description {
        desc: c"Arkanoid Vaus (Pointer)".as_ptr(),
        id: RETRO_DEVICE_POINTER,
    },
]);

static PORTS_34: SyncControllerDescriptions<1> = SyncControllerDescriptions([
    retro_controller_description {
        desc: c"NES Joypad".as_ptr(),
        id: RETRO_DEVICE_JOYPAD,
    },
]);

static CONTROLLER_INFO: SyncControllerInfo<5> = SyncControllerInfo([
    retro_controller_info {
        types: PORTS_12.0.as_ptr(),
        num_types: PORTS_12.0.len() as u32,
    },
    retro_controller_info {
        types: PORTS_12.0.as_ptr(),
        num_types: PORTS_12.0.len() as u32,
    },
    retro_controller_info {
        types: PORTS_34.0.as_ptr(),
        num_types: PORTS_34.0.len() as u32,
    },
    retro_controller_info {
        types: PORTS_34.0.as_ptr(),
        num_types: PORTS_34.0.len() as u32,
    },
    retro_controller_info {
        types: std::ptr::null(),
        num_types: 0,
    },
]);

fn register_controllers(environment: retro_environment_t) {
    if let Some(environment) = environment {
        unsafe {
            environment(
                RETRO_ENVIRONMENT_SET_CONTROLLER_INFO,
                CONTROLLER_INFO.0.as_ptr().cast_mut().cast::<c_void>(),
            );
        }
    }
}

#[no_mangle]
pub extern "C" fn retro_init() {
    retro_guard!((), {
        with_core((), |_| {});
    });
}

#[no_mangle]
pub extern "C" fn retro_deinit() {
    retro_guard!((), {
        *lock_core() = None;
        options::reset_display_state();
    });
}

#[no_mangle]
pub extern "C" fn retro_set_video_refresh(callback: retro_video_refresh_t) {
    retro_guard!((), {
        with_core((), |core| core.callbacks.video = callback)
    });
}

#[no_mangle]
pub extern "C" fn retro_set_audio_sample(callback: retro_audio_sample_t) {
    retro_guard!((), {
        with_core((), |core| core.callbacks.audio = callback)
    });
}

#[no_mangle]
pub extern "C" fn retro_set_audio_sample_batch(callback: retro_audio_sample_batch_t) {
    retro_guard!((), {
        with_core((), |core| core.callbacks.audio_batch = callback)
    });
}

#[no_mangle]
pub extern "C" fn retro_set_input_poll(callback: retro_input_poll_t) {
    retro_guard!((), {
        with_core((), |core| core.callbacks.input_poll = callback)
    });
}

#[no_mangle]
pub extern "C" fn retro_set_input_state(callback: retro_input_state_t) {
    retro_guard!((), {
        with_core((), |core| core.callbacks.input_state = callback)
    });
}

#[no_mangle]
pub extern "C" fn retro_set_controller_port_device(port: u32, device: u32) {
    retro_guard!((), {
        with_core((), |core| {
            if let Some(slot) = core.ports.get_mut(port as usize) {
                *slot = device;
                core.apply_options();
                if core.loaded {
                    core.session.reconnect_devices();
                    core.queue_input_descriptors();
                }
            }
        });
    });
}

#[no_mangle]
pub extern "C" fn retro_load_game(info: *const retro_game_info) -> bool {
    retro_guard!(false, {
        if info.is_null() {
            return false;
        }
        let info = unsafe { &*info };
        let loaded = with_core(false, |core| {
            core.loaded = false;
            core.floppies.clear();
            core.serialize_size = 0;
            core.serialize_scratch = Vec::new();
            core.video_scratch = Vec::new();
            core.applied_expansion = None;
            core.session = HostSession::new();
            let mut live = core.session.live_config().clone();
            live.sample_rate = core::DEFAULT_SAMPLE_RATE;
            let _ = core.session.set_live_config(live);
            core.session.set_battery_mode(BatteryMode::HostManaged);
            core.options = options::CoreOptions::read(core.callbacks.environment);

            let mut system_directory = std::ptr::null::<c_char>();
            if let Some(environment) = core.callbacks.environment {
                unsafe {
                    environment(
                        RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY,
                        (&mut system_directory as *mut *const c_char).cast::<c_void>(),
                    );
                    let format = RETRO_ENVIRONMENT_SET_PIXEL_FORMAT;
                    let mut pixel_format = RETRO_PIXEL_FORMAT_XRGB8888;
                    if !environment(format, (&mut pixel_format as *mut u32).cast::<c_void>()) {
                        return false;
                    }
                }
            }
            let system_dir = if system_directory.is_null() {
                String::new()
            } else {
                unsafe { CStr::from_ptr(system_directory) }
                    .to_string_lossy()
                    .into_owned()
            };
            if !system_dir.is_empty() {
                let bios = std::path::Path::new(&system_dir).join("VT369-00.BIN");
                if let Ok(bytes) = yukines_bridge::tools::read_vt369_bios(&bios) {
                    let _ = core.session.set_vt369_bios(Some(&bytes));
                }
            }
            let mut boot = core.session.boot_config().clone();
            boot.bios.system_dir = system_dir;
            core.session.set_boot_config(boot);
            core.apply_options();

            let path = if info.path.is_null() {
                String::new()
            } else {
                unsafe { CStr::from_ptr(info.path) }
                    .to_string_lossy()
                    .into_owned()
            };
            let floppy = std::path::Path::new(&path).extension().is_some_and(|ext| {
                ["img", "ima", "dsk"]
                    .iter()
                    .any(|s| ext.eq_ignore_ascii_case(s))
            });
            let loaded = if floppy {
                let dir = &core.session.boot_config().bios.system_dir;
                if dir.is_empty() {
                    core.queue_error(
                        "Floppy boot requires a system directory with SB2000.BIN or YUXING.BIN.",
                    );
                    return false;
                }
                let dir = std::path::Path::new(dir);
                let yuxing = match core.options.floppy_boot.as_str() {
                    "yuxing" => true,
                    "sb2000" => false,
                    _ => !dir.join("SB2000.BIN").is_file(),
                };
                let name = if yuxing { "YUXING.BIN" } else { "SB2000.BIN" };
                let Ok(bios) = std::fs::read(dir.join(name)) else {
                    core.queue_error(format!("Missing {name} in system directory."));
                    return false;
                };
                if !yuxing && bios.len() != 512 * 1024 {
                    core.queue_error(format!(
                        "{name} must be 524288 bytes (got {} bytes).",
                        bios.len()
                    ));
                    return false;
                }
                let Some(slot) = (unsafe { disk::FloppySlot::read(info, Some(path)) }) else {
                    core.queue_error("Unable to read floppy disk image.");
                    return false;
                };
                if let Err(err) = core.session.load_bytes(&bios, name) {
                    core.queue_error(err.to_string());
                    return false;
                }
                let expected = if yuxing { 169 } else { 602 };
                if core.session.cart_info().is_none_or(|c| c.mapper_number != expected)
                    || core.session.mount_floppy(&slot.image, disk::write_protected(core)).is_err()
                {
                    core.session.unload();
                    core.queue_error(format!("Invalid {name} firmware or floppy image."));
                    return false;
                }
                core.floppies.push(slot);
                Ok(())
            } else if !info.data.is_null() && info.size > 0 {
                let data = unsafe { std::slice::from_raw_parts(info.data.cast::<u8>(), info.size) };
                core.session.load_bytes(data, &path)
            } else if !path.is_empty() {
                core.session.load_file(&path)
            } else {
                core.queue_error("No game data or path provided.");
                return false;
            };
            if let Err(err) = loaded {
                core.queue_error(err.to_string());
                return false;
            }
            core.loaded = true;
            core.initialize_after_load();
            core.publish_display_context(true);
            core.queue_input_descriptors();
            if let Some(nsf) = core.session.nsf_info() {
                core.queue_info(format_nsf_osd(&nsf));
            }
            true
        });
        if loaded {
            // Only disk content has an initial image path to verify. Leave the
            // interface available before loading so a host can select a side.
            let (env, drive) = with_core((None, false), |core| {
                (
                    core.callbacks.environment,
                    core.session.fds_status().is_some() || core.session.floppy().is_some(),
                )
            });
            disk::register(env, drive);
            memory::publish();
        }
        loaded
    })
}

#[no_mangle]
pub extern "C" fn retro_load_game_special(
    _game_type: u32,
    _info: *const retro_game_info,
    _num_info: usize,
) -> bool {
    false
}

#[no_mangle]
pub extern "C" fn retro_unload_game() {
    retro_guard!((), {
        let env = with_core(None, |core| {
            core.session.unload();
            core.banked_ram.clear();
            core.floppies.clear();
            core.loaded = false;
            core.serialize_size = 0;
            core.serialize_scratch = Vec::new();
            core.video_scratch = Vec::new();
            core.applied_expansion = None;
            core.sram_shadow.clear();
            core.sram_snapshot = Vec::new();
            core.publish_display_context(true);
            core.callbacks.environment
        });
        disk::register(env, true);
    });
}

#[no_mangle]
pub extern "C" fn retro_reset() {
    retro_guard!((), {
        with_core((), |core| {
            if core.loaded {
                let _ = core.session.soft_reset();
                core.filter_state = [0.0; 2];
                core.nsf_shortcuts = 0;
                core.refresh_banked_ram();
            }
        });
    });
}

#[no_mangle]
pub extern "C" fn retro_run() {
    retro_guard!((), {
        let env_opt = with_core(None, |core| {
            core.loaded.then_some(core.callbacks.environment).flatten()
        });
        let mut av_enable: i32 = 0x3;
        if let Some(environment) = env_opt {
            unsafe {
                let mut raw: i32 = 0x3;
                if environment(
                    RETRO_ENVIRONMENT_GET_AUDIO_VIDEO_ENABLE,
                    (&mut raw as *mut i32).cast::<c_void>(),
                ) {
                    av_enable = raw;
                }
            }
        }
        let video_enabled = (av_enable & 1) != 0;
        let audio_enabled = (av_enable & 2) != 0;
        let hard_disable_audio = (av_enable & 8) != 0;

        with_core((), |core| {
            if !core.loaded {
                return;
            }

            let mut options_updated = false;
            if let Some(environment) = core.callbacks.environment {
                unsafe {
                    environment(
                        RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE,
                        (&mut options_updated as *mut bool).cast::<c_void>(),
                    );
                }
            }
            let dirty_from_display = options::take_dirty_from_display();
            if options_updated || dirty_from_display {
                core.options = options::CoreOptions::read(core.callbacks.environment);
                core.apply_options_with_video(video_enabled);
                core.publish_display_context(false);
            }

            core.sync_sram_from_frontend();
            let frame_input = input::poll(core);
            if core.session.apply_input(&frame_input).is_err()
                || core.session.step_frame_with_video(video_enabled).is_err()
            {
                return;
            }
            core.update_sram_shadow();
            core.refresh_banked_ram();

            if video_enabled {
                let mut geometry = core.geometry();
                if geometry != core.reported_geometry {
                    core.reported_geometry = geometry;
                    if let Some(environment) = core.callbacks.environment {
                        unsafe {
                            environment(
                                RETRO_ENVIRONMENT_SET_GEOMETRY,
                                (&mut geometry as *mut retro_game_geometry).cast::<c_void>(),
                            );
                        }
                    }
                }
                if let Some(video) = core.callbacks.video {
                    if let Ok(frame) = core.session.frame_view() {
                        let (left, _right, top, _bottom) =
                            core.overscan_edges(frame.width, frame.height);
                        let stride = frame.pitch_pixels as usize;
                        let width = geometry.base_width as usize;
                        let height = geometry.base_height as usize;
                        let offset = top as usize * stride + left as usize;
                        let required_span = height.saturating_mul(stride);
                        // A single contiguous crop leaves the inner monitor borders
                        // intact. Pack both visible spans when horizontal margins apply.
                        let split = core.session.is_vs_dual() && width < frame.width as usize;
                        let (pointer, pitch_bytes) =
                            if !split && offset.saturating_add(required_span) <= frame.pixels.len()
                            {
                                (
                                    frame.pixels[offset..].as_ptr(),
                                    stride * std::mem::size_of::<u32>(),
                                )
                            } else {
                                core.video_scratch.clear();
                                core.video_scratch.reserve(width * height);
                                let screens = if split { 2 } else { 1 };
                                let span = width / screens;
                                for row in 0..height {
                                    let start =
                                        (top as usize + row) * stride + left as usize / screens;
                                    for side in 0..screens {
                                        let base = start + side * (frame.width as usize / screens);
                                        core.video_scratch.extend_from_slice(
                                            &frame.pixels[base..base + span],
                                        );
                                    }
                                }
                                (
                                    core.video_scratch.as_ptr(),
                                    width * std::mem::size_of::<u32>(),
                                )
                            };
                        unsafe {
                            video(
                                pointer.cast::<c_void>(),
                                geometry.base_width,
                                geometry.base_height,
                                pitch_bytes,
                            );
                        }
                    }
                }
            }
            core.output_audio(audio_enabled, hard_disable_audio);
        });
    });
}

#[no_mangle]
pub extern "C" fn retro_get_system_av_info(info: *mut retro_system_av_info) {
    retro_guard!((), {
        if info.is_null() {
            return;
        }
        with_core((), |core| {
            let timing = if core.loaded {
                retro_system_timing {
                    fps: core.session.target_fps(),
                    sample_rate: f64::from(core.session.sample_rate()),
                }
            } else {
                retro_system_timing {
                    fps: 39_375_000.0 / 655_171.0,
                    sample_rate: f64::from(core::DEFAULT_SAMPLE_RATE),
                }
            };
            unsafe {
                *info = retro_system_av_info {
                    geometry: core.geometry(),
                    timing,
                };
            }
        });
    });
}

#[no_mangle]
pub extern "C" fn retro_serialize_size() -> usize {
    retro_guard!(0, { with_core(0, |core| core.serialize_size) })
}

#[no_mangle]
pub extern "C" fn retro_serialize(data: *mut c_void, size: usize) -> bool {
    retro_guard!(false, {
        if data.is_null() || size > isize::MAX as usize {
            return false;
        }
        with_core(false, |core| {
            if !core.loaded || core.serialize_size == 0 || size < core.serialize_size {
                return false;
            }
            unsafe { core.write_state(data.cast::<u8>(), size) }
        })
    })
}

#[no_mangle]
pub extern "C" fn retro_unserialize(data: *const c_void, size: usize) -> bool {
    retro_guard!(false, {
        if data.is_null() || size > isize::MAX as usize {
            return false;
        }
        with_core(false, |core| {
            if !core.loaded || core.serialize_size == 0 {
                return false;
            }
            let state = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) };
            disk::cache_floppy(core);
            let prev_snes = core.session.snes_ports();
            let ok = core.read_state(state);
            if ok {
                // A frontend may persist SAVE_RAM immediately after a state
                // load, before the next frame gets a chance to refresh it.
                core.update_sram_shadow();
                core.refresh_banked_ram();
                disk::sync_after_load_state(core);
                if !core.session.expansion_matches_config() || !core.session.ports_match_config() {
                    core.session.reconnect_devices();
                }
                core.applied_expansion = Some(core.session.boot_config().expansion_device);
                if core.session.snes_ports() != prev_snes {
                    core.queue_input_descriptors();
                }
            }
            ok
        })
    })
}

#[no_mangle]
pub extern "C" fn retro_get_memory_data(id: u32) -> *mut c_void {
    retro_guard!(std::ptr::null_mut(), {
        with_core(std::ptr::null_mut(), |core| {
            if !core.loaded {
                return std::ptr::null_mut();
            }
            match id {
                RETRO_MEMORY_SYSTEM_RAM => core
                    .session
                    .system_ram_slice_mut()
                    .as_mut_ptr()
                    .cast::<c_void>(),
                RETRO_MEMORY_SAVE_RAM => {
                    if !core.sram_shadow.is_empty() {
                        core.sram_shadow.as_mut_ptr().cast::<c_void>()
                    } else {
                        core.session
                            .direct_save_ram_mut()
                            .map(|ram| ram.as_mut_ptr().cast::<c_void>())
                            .unwrap_or(std::ptr::null_mut())
                    }
                }
                _ => std::ptr::null_mut(),
            }
        })
    })
}

#[no_mangle]
pub extern "C" fn retro_get_memory_size(id: u32) -> usize {
    retro_guard!(0, { with_core(0, |core| core.memory_size(id)) })
}

#[no_mangle]
pub extern "C" fn retro_get_region() -> u32 {
    retro_guard!(0, { with_core(0, |core| core.region()) })
}

#[no_mangle]
pub extern "C" fn retro_cheat_reset() {
    retro_guard!((), {
        with_core((), |core| {
            core.cheats.clear();
            core.session.set_cheats(Vec::new());
        });
    });
}

#[no_mangle]
pub extern "C" fn retro_cheat_set(index: u32, enabled: bool, code: *const c_char) {
    retro_guard!((), {
        if code.is_null() {
            with_core((), |core| {
                core.cheats.remove(&index);
                core.sync_cheats();
            });
            return;
        }
        let Ok(code) = unsafe { CStr::from_ptr(code) }.to_str() else {
            with_core((), |core| {
                core.cheats.remove(&index);
                core.sync_cheats();
            });
            return;
        };
        let parsed = parse_cheat_expression(code, enabled);
        with_core((), |core| {
            if parsed.is_empty() {
                core.cheats.remove(&index);
            } else {
                core.cheats.insert(index, parsed);
            }
            core.sync_cheats();
        });
    });
}

fn parse_cheat_expression(code: &str, enabled: bool) -> Vec<Cheat> {
    let mut entries = Vec::new();
    for token in code.split(|c: char| c == '+' || c.is_whitespace()) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        let decoded = decode_game_genie_strict(token)
            .or_else(|| decode_pro_action_rocky_strict(token))
            .or_else(|| parse_raw_cheat(token));
        if let Some(mut cheat) = decoded {
            cheat.enabled = enabled;
            entries.push(cheat);
        }
    }
    entries
}

fn decode_game_genie_strict(token: &str) -> Option<Cheat> {
    let cleaned: String = token
        .trim()
        .chars()
        .filter(|&c| c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if cleaned.len() != 6 && cleaned.len() != 8 {
        return None;
    }
    if !cleaned
        .chars()
        .all(|c| "APZLGITYEOXUKSVN".contains(c))
    {
        return None;
    }
    GameGenie::decode(&cleaned)
}

fn decode_pro_action_rocky_strict(token: &str) -> Option<Cheat> {
    let trimmed = token.trim();
    if trimmed.len() != 8 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    ProActionRocky::decode(trimmed)
}

fn parse_raw_cheat(token: &str) -> Option<Cheat> {
    let parts: Vec<&str> = token.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    let parse_hex_u16 = |s: &str| {
        let s = s
            .trim()
            .strip_prefix('$')
            .or_else(|| s.trim().strip_prefix("0x"))
            .or_else(|| s.trim().strip_prefix("0X"))
            .unwrap_or(s.trim());
        u16::from_str_radix(s, 16).ok()
    };
    let parse_hex_u8 = |s: &str| {
        let s = s
            .trim()
            .strip_prefix('$')
            .or_else(|| s.trim().strip_prefix("0x"))
            .or_else(|| s.trim().strip_prefix("0X"))
            .unwrap_or(s.trim());
        u8::from_str_radix(s, 16).ok()
    };
    let raw_address = parse_hex_u16(parts[0])?;
    // Normalize mirrored CPU RAM ($0000-$1FFF -> $0000-$07FF); allow ROM ($8000-$FFFF).
    // Reject $2000-$7FFF (PPU/APU registers and WRAM addresses that CheatPatcher cannot
    // distinguish from zero-page RAM without colliding).
    let address = if raw_address < 0x2000 {
        raw_address & 0x07FF
    } else if raw_address >= 0x8000 {
        raw_address
    } else {
        return None;
    };
    let value = parse_hex_u8(parts[1])?;
    let (has_compare, compare) = if parts.len() == 3 {
        (true, parse_hex_u8(parts[2])?)
    } else {
        (false, 0)
    };
    Some(Cheat {
        enabled: true,
        description: String::new(),
        address,
        value,
        has_compare,
        compare,
    })
}
